//! A big file in pieces, over as many connections as make it faster (C238 S3a).
//!
//! What this borrows from Strata's own downloader (`terminal/setup.py`, `parallel_download` and around it, v0.2.30, MIT
//! License, © 2026 Niko1221 and the Strata contributors; the notice is in `THIRD_PARTY_LICENSES.md`): the file is
//! counted in pieces of 32 MiB and asked for in runs of up to 32 neighbouring pieces (1 GiB), each written at its place
//! in the `.part` file; `<name>.part.chunks` lists the finished pieces, in Strata's own format
//! (`{"v":1,"total":N,"chunk":C,"done":[[a,b],...]}`), and is written only after the data it names is on the disk, so a
//! stop of any kind costs at most the pieces in flight; `<name>.part.src` says where the bytes came from, so that two
//! sources are never mixed in one file; every answer to a range is checked (206, the very range, its length, the same
//! ETag as the first); a request that drops goes on from the byte it reached; a signed address that a hub sends a file
//! on to is asked for once and again only before it runs out (or when it is refused); a busy server (429, 503) is
//! waited for as long as it asks.
//!
//! What is QuickAI's own: how many connections. It starts with one and adds another while the download still gets
//! faster, never more than the person's cap, and takes one away when the server says it is busy. A cap of 1, a file
//! under 256 MiB, or a server that does not answer ranges is the download as it always was: one stream
//! (`downloader::spawn_files_with`).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ureq::ResponseExt;

/// The connections one download may have at most when the person has not said: Strata's own number.
pub const DEFAULT_CONNECTIONS: usize = 16;
/// The most the setting allows.
pub const MAX_CONNECTIONS: usize = quickai_core::profile::environment::MOST_CONNECTIONS;
/// A file smaller than this comes in one stream: it is over before more connections would help.
pub const MIN_PARALLEL: u64 = 256 << 20;

/// The numbers of a download in pieces. The tests make them small; the defaults are Strata's, measured on Hugging
/// Face's servers, where a small request is slow to begin.
#[derive(Clone, Debug)]
pub struct Rules {
    /// A file smaller than this comes in one stream (`MIN_PARALLEL`).
    pub min_parallel: u64,
    /// Bytes of a piece: what the list records, and what a failed request loses at most.
    pub piece: u64,
    /// Pieces one request asks for at most.
    pub run: usize,
    /// Tries of one request before its pieces are given back (1, 2, 4, 8 seconds apart, `backoff` doubled).
    pub tries: u32,
    pub backoff: Duration,
    /// How long a connection whose request failed every try waits before it asks for pieces again.
    pub rest: Duration,
    /// The download stops (and keeps what came) when no byte has come for this long.
    pub give_up_after: Duration,
    /// How often the list of finished pieces is written.
    pub save_every: Duration,
    /// How long a number of connections is measured before another is added.
    pub window: Duration,
    /// How much faster the download must have become with the last connection for another to be added.
    pub grow_by: f64,
    /// After a plateau, how long before one more connection is tried again.
    pub probe_again: Duration,
    /// After the server said it was busy, how long no connection is added.
    pub busy_rest: Duration,
    /// A signed address is asked for again this long before it runs out.
    pub resolve_early: Duration,
    /// The slowest a request is allowed to be before its deadline ends it (it then goes on from where it was).
    pub floor_rate: u64,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            min_parallel: MIN_PARALLEL,
            piece: 32 << 20,
            run: 32,
            tries: 5,
            backoff: Duration::from_secs(1),
            rest: Duration::from_secs(10),
            give_up_after: Duration::from_secs(300),
            save_every: Duration::from_secs(5),
            window: Duration::from_secs(3),
            grow_by: 0.10,
            probe_again: Duration::from_secs(30),
            busy_rest: Duration::from_secs(60),
            resolve_early: Duration::from_secs(120),
            floor_rate: 64 << 10,
        }
    }
}

/// What is fetched: `size` bytes of the file at `url`, from its byte `offset` (0 for a whole file; a draft layer is
/// pieces of other files).
#[derive(Clone, Debug)]
pub struct Wanted {
    pub url: String,
    pub offset: u64,
    pub size: u64,
}

/// How a download in pieces ended.
#[derive(Debug, PartialEq)]
pub enum Ended {
    /// Every byte is in the `.part`, and the list says so.
    Done,
    /// The server does not answer a range: the caller fetches the file in one stream (what was in pieces is cut back
    /// to the run of finished pieces from the start, `single_ready`).
    NoRanges,
    /// It stopped and what came is kept: the next try goes on from there. The words say why.
    Stopped(String),
    /// The person stopped it: nothing is kept.
    Cancelled,
}

/// What a download in pieces says while it goes: bytes in so far, connections now, bytes a second over the last
/// moments, and a line when it waits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub have: u64,
    pub connections: usize,
    pub bytes_per_sec: f64,
    pub waiting: Option<String>,
}

pub(crate) fn chunks_path(part: &Path) -> PathBuf {
    let mut name = part.as_os_str().to_owned();
    name.push(".chunks");
    PathBuf::from(name)
}

pub(super) fn src_path(part: &Path) -> PathBuf {
    let mut name = part.as_os_str().to_owned();
    name.push(".src");
    PathBuf::from(name)
}

/// The pieces of a file of `size` bytes.
fn count_of(size: u64, piece: u64) -> usize {
    size.div_ceil(piece.max(1)) as usize
}

/// The finished pieces as half-open runs of their numbers, as Strata writes them.
fn runs_of(done: &[bool]) -> Vec<[usize; 2]> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < done.len() {
        if done[i] {
            let a = i;
            while i < done.len() && done[i] {
                i += 1;
            }
            runs.push([a, i]);
        } else {
            i += 1;
        }
    }
    runs
}

/// The pieces an earlier try finished. The list counts only for this file (its size and piece size) and only for
/// pieces whose bytes are inside the `.part`; a `.part` with no list is a stream from the start, so its whole pieces
/// are finished. A list that is not this file's takes the `.part` with it.
pub(super) fn load_done(part: &Path, size: u64, piece: u64) -> Vec<bool> {
    let n = count_of(size, piece);
    let have = std::fs::metadata(part)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len());
    let list = chunks_path(part);
    if list.is_file() {
        let read = std::fs::read_to_string(&list)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        if let (Some(v), Some(have)) = (read, have) {
            if v["v"] == 1
                && v["total"].as_u64() == Some(size)
                && v["chunk"].as_u64() == Some(piece)
            {
                let mut done = vec![false; n];
                for run in v["done"].as_array().into_iter().flatten() {
                    let (Some(a), Some(b)) = (run[0].as_u64(), run[1].as_u64()) else {
                        continue;
                    };
                    for (i, d) in done
                        .iter_mut()
                        .enumerate()
                        .take((b as usize).min(n))
                        .skip(a as usize)
                    {
                        *d = ((i as u64 + 1) * piece).min(size) <= have;
                    }
                }
                return done;
            }
        }
        let _ = std::fs::remove_file(&list);
        let _ = std::fs::remove_file(part);
        return vec![false; n];
    }
    match have {
        None => vec![false; n],
        Some(have) if have > size => {
            let _ = std::fs::remove_file(part);
            vec![false; n]
        }
        Some(have) => (0..n)
            .map(|i| ((i as u64 + 1) * piece).min(size) <= have)
            .collect(),
    }
}

/// Writes the list of finished pieces: the data first, then the list, then the list in place of the old one, so that
/// a list never names bytes the disk does not have. A list that cannot be written costs a few pieces after a stop.
fn save_done(file: &File, part: &Path, size: u64, piece: u64, done: &[bool]) {
    if file.sync_data().is_err() {
        return;
    }
    let list = chunks_path(part);
    let mut tmp = list.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let text = serde_json::json!({ "v": 1, "total": size, "chunk": piece, "done": runs_of(done) })
        .to_string();
    // written and made sure of through the handle it was written with: Windows does not flush a file opened to read
    let wrote = File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
        .and_then(|_| std::fs::rename(&tmp, &list));
    if wrote.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Before one stream goes on with a `.part` that was fetched in pieces: only the run of finished pieces from the
/// start of the file is kept (what came in pieces may have gaps behind it), and the list goes. The list says the size
/// and the pieces it was written for; one written for a file of another size than `size` keeps nothing.
pub(super) fn single_ready(part: &Path, size: Option<u64>) {
    let list = chunks_path(part);
    if !list.is_file() {
        return;
    }
    let said = std::fs::read_to_string(&list)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let total = said.as_ref().and_then(|v| v["total"].as_u64());
    let piece = said.as_ref().and_then(|v| v["chunk"].as_u64());
    let keep = match (total, piece) {
        (Some(total), Some(piece)) if piece > 0 && size.is_none_or(|s| s == total) => {
            let done = load_done(part, total, piece);
            let run = done.iter().take_while(|d| **d).count() as u64;
            (run * piece).min(total)
        }
        _ => 0,
    };
    match std::fs::OpenOptions::new().write(true).open(part) {
        Ok(f) if keep > 0 => {
            let _ = f.set_len(keep);
        }
        _ => {
            let _ = std::fs::remove_file(part);
        }
    }
    let _ = std::fs::remove_file(&list);
    let _ = std::fs::remove_file(src_path(part));
}

/// Takes away what a download leaves beside its file.
pub(super) fn forget(part: &Path) {
    let _ = std::fs::remove_file(chunks_path(part));
    let _ = std::fs::remove_file(src_path(part));
}

/// Says where the bytes of `part` come from; a `.part` from another address, or from another version of the file (its
/// ETag), is begun again with its list: two sources are not mixed inside one file.
fn claim(part: &Path, url: &str, etag: Option<&str>) {
    let src = src_path(part);
    let old = std::fs::read_to_string(&src)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    if let Some(old) = &old {
        let same_url = old["url"].as_str() == Some(url);
        let same_etag = match (old["etag"].as_str(), etag) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        if !(same_url && same_etag) {
            let _ = std::fs::remove_file(part);
            let _ = std::fs::remove_file(chunks_path(part));
        }
    }
    let _ = std::fs::write(
        &src,
        serde_json::json!({ "url": url, "etag": etag }).to_string(),
    );
}

/// Writes `buf` at byte `at` of `file`, whoever else writes elsewhere in it.
fn write_at(file: &File, buf: &[u8], at: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(buf, at)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let (mut buf, mut at) = (buf, at);
        while !buf.is_empty() {
            let n = file.seek_write(buf, at)?;
            if n == 0 {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            buf = &buf[n..];
            at += n as u64;
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (file, buf, at);
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

/// Days from 1970-01-01 to a date of the Gregorian calendar.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// When a signed address runs out, by its own words: `X-Amz-Date` and `X-Amz-Expires` (the stores Hugging Face sends
/// files on to), or `Expires`, seconds since 1970 (others). `None`: it does not say.
pub(crate) fn expires_at(url: &str) -> Option<SystemTime> {
    let query = url.split_once('?')?.1;
    let pairs: BTreeMap<&str, &str> = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .collect();
    if let (Some(date), Some(secs)) = (pairs.get("X-Amz-Date"), pairs.get("X-Amz-Expires")) {
        let d = date.as_bytes();
        if d.len() == 16 && d[8] == b'T' && d[15] == b'Z' {
            let num = |a: usize, b: usize| date.get(a..b).and_then(|t| t.parse::<i64>().ok());
            let (y, mo, da) = (num(0, 4)?, num(4, 6)?, num(6, 8)?);
            let (h, mi, s) = (num(9, 11)?, num(11, 13)?, num(13, 15)?);
            let at = days_from_civil(y, mo, da) * 86_400
                + h * 3600
                + mi * 60
                + s
                + secs.parse::<i64>().ok()?;
            return u64::try_from(at)
                .ok()
                .map(|t| UNIX_EPOCH + Duration::from_secs(t));
        }
    }
    pairs
        .get("Expires")
        .and_then(|t| t.parse::<u64>().ok())
        .map(|t| UNIX_EPOCH + Duration::from_secs(t))
}

/// The ETag of an answer, without the weak mark.
fn etag_of(response: &ureq::http::Response<ureq::Body>) -> Option<String> {
    response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().trim_start_matches("W/").to_string())
}

fn header<'a>(response: &'a ureq::http::Response<ureq::Body>, name: &str) -> Option<&'a str> {
    response.headers().get(name).and_then(|v| v.to_str().ok())
}

/// Whether an answer is the range `a`..=`b` and nothing else: 206, `Content-Range: bytes a-b/…`, and a length that
/// is the range's.
fn is_range(response: &ureq::http::Response<ureq::Body>, a: u64, b: u64) -> bool {
    let range_ok = header(response, "content-range").is_some_and(|v| {
        v.trim()
            .strip_prefix("bytes ")
            .and_then(|r| r.split_once('/'))
            .and_then(|(r, _)| r.split_once('-'))
            .is_some_and(|(x, y)| {
                x.trim().parse::<u64>().ok() == Some(a) && y.trim().parse::<u64>().ok() == Some(b)
            })
    });
    let length_ok = header(response, "content-length")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .is_none_or(|n| n == b - a + 1);
    response.status().as_u16() == 206 && range_ok && length_ok
}

/// Seconds a busy server asks to be left alone, at most a minute.
fn retry_after(response: &ureq::http::Response<ureq::Body>) -> Duration {
    header(response, "retry-after")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|s| Duration::from_secs(s.min(60)))
        .unwrap_or_default()
}

/// The address the pieces are read from: a hub answers the file's own address with a signed one of a store, valid
/// for a while; it is asked for once, and again a little before it runs out or when it is refused.
struct Source {
    url: String,
    login: Option<String>,
    early: Duration,
    now: Mutex<Resolved>,
}

#[derive(Clone)]
struct Resolved {
    url: String,
    until: Option<Instant>,
    etag: Option<String>,
    generation: u64,
}

/// What asking for the address said.
enum Probe {
    Ok,
    NoRanges,
    /// Not worth asking again (401, 403, 404...): the words say what.
    Refused(String),
    /// A hiccup (a timeout, a dropped connection, a busy server).
    Again(String),
}

impl Source {
    /// Asks for the first byte of what is wanted, following the hub to its store. `stale`: the address a request was
    /// refused at, so that two connections refused at once ask only once.
    fn resolve(&self, offset: u64, size: u64, stale: Option<u64>) -> Probe {
        if let Some(generation) = stale {
            if self.now.lock().unwrap().generation != generation {
                return Probe::Ok;
            }
        }
        let mut request =
            super::get_with_limits(&self.url).header("Range", format!("bytes={offset}-{offset}"));
        if let Some(token) = &self.login {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let response = request
            .config()
            .redirect_auth_headers(ureq::config::RedirectAuthHeaders::SameHost)
            .http_status_as_error(false)
            .build()
            .call();
        let response = match response {
            Ok(r) => r,
            Err(e) => return Probe::Again(e.to_string()),
        };
        let code = response.status().as_u16();
        match code {
            206 => {}
            200 => return Probe::NoRanges,
            429 | 500..=599 => return Probe::Again(format!("http status: {code}")),
            _ => {
                return Probe::Refused(
                    super::explain_status(code, &self.url, self.login.is_some())
                        .unwrap_or_else(|| format!("http status: {code}")),
                )
            }
        }
        // the range must be the first byte of a file that holds all that is wanted
        let whole = header(&response, "content-range")
            .and_then(|v| v.rsplit_once('/'))
            .and_then(|(_, t)| t.trim().parse::<u64>().ok());
        if !is_range(&response, offset, offset) || whole.is_some_and(|t| t < offset + size) {
            return Probe::NoRanges;
        }
        let final_url = response.get_uri().to_string();
        let etag = etag_of(&response);
        let _ = response.into_body().read_to_vec();
        // asked for again a little before it runs out: `early` before, or half way for an address that is short-lived
        let until = expires_at(&final_url).and_then(|at| {
            let left = at.duration_since(SystemTime::now()).unwrap_or_default();
            Instant::now().checked_add(left.saturating_sub(self.early).max(left / 2))
        });
        let mut now = self.now.lock().unwrap();
        now.generation += 1;
        now.url = final_url;
        now.until = until;
        if now.etag.is_none() {
            now.etag = etag;
        }
        Probe::Ok
    }

    fn get(&self) -> Resolved {
        self.now.lock().unwrap().clone()
    }
}

/// The shared state of one download: which piece is finished, whose it is, how far into it its connection is.
struct Board {
    done: Vec<bool>,
    owner: Vec<Option<usize>>,
    reach: Vec<u64>,
    active: usize,
    target: usize,
    next_id: usize,
    stop: bool,
    /// What ends it for good: the file changed, or the server stopped answering ranges.
    fatal: Option<Ended>,
    busy_since: Option<Instant>,
    last_byte: Instant,
    waiting: Option<String>,
    /// The file changed on the server while it came: what came is not kept.
    changed: bool,
    /// What the last request that failed said, for the line under the bar and the message of a stop.
    last_error: Option<String>,
}

impl Board {
    fn have(&self, size: u64, piece: u64) -> u64 {
        self.done
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let len = (size - i as u64 * piece).min(piece);
                if *d {
                    len
                } else {
                    self.reach[i].min(len)
                }
            })
            .sum()
    }

    fn all_done(&self) -> bool {
        self.done.iter().all(|d| *d)
    }

    fn unclaimed(&self) -> usize {
        (0..self.done.len())
            .filter(|i| !self.done[*i] && self.owner[*i].is_none())
            .count()
    }

    /// The next run of neighbouring pieces for connection `me`: up to `run` from the front, fewer near the end so
    /// that the last pieces are spread over every connection. When none is left, the back half of the longest run
    /// another connection has not begun (it stops at the edge of the first of them it reaches).
    fn take(&mut self, me: usize, run: usize) -> Vec<usize> {
        let n = self.done.len();
        let free = self.unclaimed();
        if free > 0 {
            let want = free.div_ceil(self.active.max(1)).clamp(1, run);
            let Some(first) = (0..n).find(|i| !self.done[*i] && self.owner[*i].is_none()) else {
                return Vec::new();
            };
            let mut took = Vec::new();
            let mut i = first;
            while i < n && took.len() < want && !self.done[i] && self.owner[i].is_none() {
                self.owner[i] = Some(me);
                took.push(i);
                i += 1;
            }
            return took;
        }
        // the back of a run another connection has not reached yet
        let mut best: Option<(usize, usize)> = None;
        let mut i = 0;
        while i < n {
            let (Some(other), false) = (self.owner[i], self.done[i]) else {
                i += 1;
                continue;
            };
            let a = i;
            while i < n && self.owner[i] == Some(other) && !self.done[i] && self.reach[i] == 0 {
                i += 1;
            }
            if i == a {
                i += 1;
                continue;
            }
            if best.is_none_or(|(x, y)| i - a > y - x) {
                best = Some((a, i));
            }
        }
        let Some((a, b)) = best else {
            return Vec::new();
        };
        if b - a < 2 {
            return Vec::new();
        }
        let took: Vec<usize> = ((a + (b - a) / 2)..b).collect();
        for i in &took {
            self.owner[*i] = Some(me);
        }
        took
    }

    fn give_back(&mut self, me: usize) {
        for i in 0..self.done.len() {
            if self.owner[i] == Some(me) && !self.done[i] {
                self.owner[i] = None;
                self.reach[i] = 0;
            }
        }
    }
}

/// One download in pieces, shared by its connections.
struct Job<'a> {
    wanted: &'a Wanted,
    part: &'a Path,
    rules: &'a Rules,
    file: File,
    source: Source,
    board: Mutex<Board>,
    cancel: &'a AtomicBool,
    /// Bytes a second of one connection lately, for the deadline of a request.
    per_connection: Mutex<f64>,
}

/// How one request ended.
enum Asked {
    /// Its pieces are finished, or the rest is another connection's now.
    Through,
    /// It moved on, then failed: asked again from where it got.
    Dropped(String),
    /// It brought nothing.
    Failed(String),
    Busy(Duration),
    Refused,
    Stop,
}

impl Job<'_> {
    fn piece_len(&self, i: usize) -> u64 {
        (self.wanted.size - i as u64 * self.rules.piece).min(self.rules.piece)
    }

    /// One request for the pieces `run`, from byte `from` of the first; writes what comes at its place and marks a
    /// piece finished when its last byte is written. Gives the byte it reached.
    fn ask(&self, me: usize, run: &[usize], from: &mut u64) -> Asked {
        let piece = self.rules.piece;
        let last = *run.last().expect("a run has pieces");
        let end = last as u64 * piece + self.piece_len(last) - 1;
        let start = *from;
        let mut resolved = self.source.get();
        if resolved.until.is_some_and(|u| Instant::now() >= u) {
            match self.source.resolve(
                self.wanted.offset,
                self.wanted.size,
                Some(resolved.generation),
            ) {
                Probe::Ok => resolved = self.source.get(),
                Probe::NoRanges => return self.end_with(Ended::NoRanges),
                Probe::Refused(why) => return self.end_with(Ended::Stopped(why)),
                Probe::Again(why) => return Asked::Failed(why),
            }
        }
        let bytes = end + 1 - start;
        let rate = (*self.per_connection.lock().unwrap() / 4.0).max(self.rules.floor_rate as f64);
        let deadline = Duration::from_secs(30) + Duration::from_secs_f64(bytes as f64 / rate);
        let mut request = super::get_with_limits(&resolved.url).header(
            "Range",
            format!(
                "bytes={}-{}",
                self.wanted.offset + start,
                self.wanted.offset + end
            ),
        );
        // a login only for the host it was given for: the store a hub sends a file on to is not given it
        if let Some(token) = &self.source.login {
            if same_host(&resolved.url, &self.source.url) {
                request = request.header("Authorization", format!("Bearer {token}"));
            }
        }
        let response = request
            .config()
            .http_status_as_error(false)
            .timeout_recv_body(Some(deadline))
            .build()
            .call();
        let response = match response {
            Ok(r) => r,
            Err(e) => return Asked::Failed(e.to_string()),
        };
        match response.status().as_u16() {
            206 => {}
            200 => return self.end_with(Ended::NoRanges),
            401 | 403 | 410 => {
                return match self.source.resolve(
                    self.wanted.offset,
                    self.wanted.size,
                    Some(resolved.generation),
                ) {
                    Probe::Ok => Asked::Refused,
                    Probe::NoRanges => self.end_with(Ended::NoRanges),
                    Probe::Refused(why) => self.end_with(Ended::Stopped(why)),
                    Probe::Again(why) => Asked::Failed(why),
                }
            }
            429 | 503 => return Asked::Busy(retry_after(&response)),
            code => return Asked::Failed(format!("http status: {code}")),
        }
        let (a, b) = (self.wanted.offset + start, self.wanted.offset + end);
        if !is_range(&response, a, b) {
            return self.end_with(Ended::NoRanges);
        }
        if let (Some(first), Some(now)) = (resolved.etag.as_deref(), etag_of(&response)) {
            if first != now {
                self.board.lock().unwrap().changed = true;
                return self.end_with(Ended::Stopped(
                    "the file changed on the server while it was fetched; get it again".to_string(),
                ));
            }
        }
        let mut reader = response.into_body().into_reader();
        let mut buf = vec![0u8; 256 * 1024];
        let began = Instant::now();
        loop {
            if self.cancel.load(Ordering::SeqCst) || self.board.lock().unwrap().stop {
                return Asked::Stop;
            }
            let i = (*from / piece) as usize;
            if *from > end {
                return Asked::Through;
            }
            // the start of a piece another connection has taken: this request ends here
            if (*from).is_multiple_of(piece) && self.board.lock().unwrap().owner[i] != Some(me) {
                return Asked::Through;
            }
            let room =
                ((i as u64 * piece + self.piece_len(i)) - *from).min(buf.len() as u64) as usize;
            let n = match reader.read(&mut buf[..room]) {
                Ok(0) => {
                    return if *from > start {
                        Asked::Dropped("the answer ended early".to_string())
                    } else {
                        Asked::Failed("the answer ended before its first byte".to_string())
                    }
                }
                Ok(n) => n,
                Err(e) => {
                    return if *from > start {
                        Asked::Dropped(e.to_string())
                    } else {
                        Asked::Failed(e.to_string())
                    }
                }
            };
            if let Err(e) = write_at(&self.file, &buf[..n], *from) {
                return self.end_with(Ended::Stopped(format!(
                    "could not write {}: {e}",
                    self.part.display()
                )));
            }
            *from += n as u64;
            let elapsed = began.elapsed().as_secs_f64();
            if elapsed > 1.0 {
                *self.per_connection.lock().unwrap() = (*from - start) as f64 / elapsed;
            }
            let mut board = self.board.lock().unwrap();
            board.last_byte = Instant::now();
            let into = *from - i as u64 * piece;
            if into >= self.piece_len(i) {
                board.done[i] = true;
                board.reach[i] = 0;
            } else {
                board.reach[i] = into;
            }
        }
    }

    fn end_with(&self, ended: Ended) -> Asked {
        let mut board = self.board.lock().unwrap();
        if board.fatal.is_none() {
            board.fatal = Some(ended);
        }
        board.stop = true;
        Asked::Stop
    }

    /// A connection: takes runs of pieces and fetches them until none is left, it is one too many, or it stops.
    fn connection(&self, me: usize) {
        loop {
            let run = {
                let mut board = self.board.lock().unwrap();
                if board.stop || self.cancel.load(Ordering::SeqCst) || board.active > board.target {
                    break;
                }
                board.take(me, self.rules.run)
            };
            if run.is_empty() {
                break;
            }
            let piece = self.rules.piece;
            let mut from = run[0] as u64 * piece;
            let mut tries = 0u32;
            let mut done_with_run = false;
            while !done_with_run {
                let reached = from;
                match self.ask(me, &run, &mut from) {
                    Asked::Through => done_with_run = true,
                    Asked::Stop => {
                        self.leave(me);
                        return;
                    }
                    Asked::Refused => {
                        tries += 1;
                        if tries >= self.rules.tries {
                            break;
                        }
                    }
                    Asked::Busy(wait) => {
                        {
                            let mut board = self.board.lock().unwrap();
                            board.busy_since = Some(Instant::now());
                            board.waiting =
                                Some("the server is busy; waiting as it asks".to_string());
                        }
                        tries += 1;
                        if tries >= self.rules.tries {
                            break;
                        }
                        self.wait(wait.max(self.rules.backoff * 2u32.saturating_pow(tries - 1)));
                    }
                    Asked::Dropped(why) | Asked::Failed(why) => {
                        self.board.lock().unwrap().last_error = Some(why);
                        tries = if from > reached { 1 } else { tries + 1 };
                        if tries >= self.rules.tries {
                            break;
                        }
                        self.wait(self.rules.backoff * 2u32.saturating_pow(tries - 1));
                    }
                }
            }
            let mut board = self.board.lock().unwrap();
            board.give_back(me);
            if !done_with_run {
                // every try of this request failed: its pieces are given back, and this connection rests
                let why = board
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "it did not answer".to_string());
                board.waiting = Some(format!(
                    "trying again in {} s ({why})",
                    self.rules.rest.as_secs().max(1)
                ));
                drop(board);
                self.wait(self.rules.rest);
            }
        }
        self.leave(me);
    }

    fn leave(&self, me: usize) {
        let mut board = self.board.lock().unwrap();
        board.give_back(me);
        board.active = board.active.saturating_sub(1);
    }

    /// Waits `how_long`, or less when the download stops.
    fn wait(&self, how_long: Duration) {
        let until = Instant::now() + how_long;
        while Instant::now() < until {
            if self.cancel.load(Ordering::SeqCst) || self.board.lock().unwrap().stop {
                return;
            }
            std::thread::sleep(Duration::from_millis(20).min(until - Instant::now()));
        }
    }
}

fn same_host(a: &str, b: &str) -> bool {
    let host = |u: &str| {
        quickai_core::profile::split_url_with(u, true).map(|(_, h, _)| h.to_ascii_lowercase())
    };
    host(a).is_some() && host(a) == host(b)
}

/// How long the file at `url` is whose answer has just begun, when that is worth several connections: `least` bytes or
/// more, and its server does not say that it gives no ranges. An answer that does not say its length is asked for it.
pub(super) fn long_enough(
    url: &str,
    response: &ureq::http::Response<ureq::Body>,
    least: u64,
) -> Option<u64> {
    if header(response, "accept-ranges").is_some_and(|v| v.trim().eq_ignore_ascii_case("none")) {
        return None;
    }
    response
        .body()
        .content_length()
        .or_else(|| size_of(url))
        .filter(|s| *s >= least)
}

/// The size of the file at `url`, when its server gives it in pieces: the whole that a one-byte range says it is part
/// of. `None` when the server gives no ranges, or does not answer.
pub fn size_of(url: &str) -> Option<u64> {
    let response = super::get_with_limits(url)
        .header("Range", "bytes=0-0")
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .ok()?;
    if !is_range(&response, 0, 0) {
        return None;
    }
    let whole = header(&response, "content-range")
        .and_then(|v| v.rsplit_once('/'))
        .and_then(|(_, t)| t.trim().parse::<u64>().ok());
    let _ = response.into_body().read_to_vec();
    whole
}

/// The line under the bar while a file comes in pieces: its name, then its connections and speed, or what it waits for.
pub(super) fn line(name: &str, said: &Said) -> String {
    match &said.waiting {
        Some(why) => format!("{name} · {why}"),
        None => format!(
            "{name} · {} {} · {}",
            said.connections,
            if said.connections == 1 {
                "connection"
            } else {
                "connections"
            },
            super::speed_words(said.bytes_per_sec)
        ),
    }
}

/// Fetches `wanted` into `part` in pieces, with at most `cap` connections. `login` goes only to the host of the
/// address it was given for. `say` is called on this thread, about ten times a second.
pub fn fetch(
    wanted: &Wanted,
    part: &Path,
    login: Option<String>,
    cap: usize,
    rules: &Rules,
    say: &dyn Fn(&Said),
    cancel: &AtomicBool,
) -> Ended {
    let cap = cap.clamp(1, MAX_CONNECTIONS);
    let source = Source {
        url: wanted.url.clone(),
        login,
        early: rules.resolve_early,
        now: Mutex::new(Resolved {
            url: wanted.url.clone(),
            until: None,
            etag: None,
            generation: 0,
        }),
    };
    // the first request: the address to read from, and whether the server answers ranges at all (a hiccup is asked
    // again twice, 1 and 3 seconds apart; a refusal is said at once)
    let mut probe = source.resolve(wanted.offset, wanted.size, None);
    for wait in [1u64, 3] {
        let Probe::Again(_) = probe else { break };
        if cancel.load(Ordering::SeqCst) {
            return Ended::Cancelled;
        }
        std::thread::sleep((rules.backoff * wait as u32).min(Duration::from_secs(wait)));
        probe = source.resolve(wanted.offset, wanted.size, None);
    }
    match probe {
        Probe::Ok => {}
        Probe::NoRanges => return Ended::NoRanges,
        Probe::Refused(why) => return Ended::Stopped(format!("request failed: {why}")),
        Probe::Again(why) => return Ended::Stopped(format!("request failed: {why}")),
    }
    claim(part, &wanted.url, source.get().etag.as_deref());
    let done = load_done(part, wanted.size, rules.piece);
    let file = match std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(part)
    {
        Ok(f) => f,
        Err(e) => return Ended::Stopped(format!("could not create {}: {e}", part.display())),
    };
    let n = done.len();
    let job = Job {
        wanted,
        part,
        rules,
        file,
        source,
        board: Mutex::new(Board {
            done,
            owner: vec![None; n],
            reach: vec![0; n],
            active: 0,
            target: 1,
            next_id: 0,
            stop: false,
            fatal: None,
            busy_since: None,
            last_byte: Instant::now(),
            waiting: None,
            changed: false,
            last_error: None,
        }),
        cancel,
        per_connection: Mutex::new(0.0),
    };
    let ended = std::thread::scope(|scope| {
        let mut last_save = Instant::now();
        let mut last_said = Instant::now() - Duration::from_secs(1);
        // the speed: bytes at the start of the window, and the speed of the window before
        let mut window_began = Instant::now();
        let mut have_at_window = job.board.lock().unwrap().have(wanted.size, rules.piece);
        let mut speed_before = 0.0f64;
        let mut growing = true;
        let mut probe_at: Option<Instant> = None;
        let mut recent: std::collections::VecDeque<(Instant, u64)> =
            std::collections::VecDeque::new();
        loop {
            // as many connections as the board asks for, while there are pieces for them
            loop {
                let id = {
                    let mut board = job.board.lock().unwrap();
                    let work = board.unclaimed() > 0 || board.active == 0;
                    if board.stop || board.all_done() || board.active >= board.target || !work {
                        break;
                    }
                    board.active += 1;
                    board.next_id += 1;
                    board.next_id
                };
                let job = &job;
                scope.spawn(move || job.connection(id));
            }
            std::thread::sleep(Duration::from_millis(25));
            let now = Instant::now();
            let (have, all_done, active, stop, idle_for, busy, waiting) = {
                let mut board = job.board.lock().unwrap();
                let waiting = board.waiting.take();
                (
                    board.have(wanted.size, rules.piece),
                    board.all_done(),
                    board.active,
                    board.stop,
                    board.last_byte.elapsed(),
                    board.busy_since,
                    waiting,
                )
            };
            recent.push_back((now, have));
            while recent.len() > 2 && now.duration_since(recent[0].0) > Duration::from_secs(2) {
                recent.pop_front();
            }
            let bytes_per_sec = recent
                .front()
                .filter(|(t, _)| now.duration_since(*t) > Duration::from_millis(200))
                .map(|(t, h)| {
                    (have.saturating_sub(*h)) as f64 / now.duration_since(*t).as_secs_f64()
                })
                .unwrap_or(0.0);
            if now.duration_since(last_said) >= Duration::from_millis(100) || all_done {
                say(&Said {
                    have,
                    connections: active,
                    bytes_per_sec,
                    waiting,
                });
                last_said = now;
            }
            if now.duration_since(last_save) >= rules.save_every {
                save_done(
                    &job.file,
                    part,
                    wanted.size,
                    rules.piece,
                    &job.board.lock().unwrap().done,
                );
                last_save = now;
            }
            if cancel.load(Ordering::SeqCst) {
                job.board.lock().unwrap().stop = true;
                break Ended::Cancelled;
            }
            if all_done {
                break Ended::Done;
            }
            if stop || (active == 0 && job.board.lock().unwrap().unclaimed() == 0 && !all_done) {
                if let Some(fatal) = job.board.lock().unwrap().fatal.take() {
                    break fatal;
                }
            }
            if idle_for >= rules.give_up_after {
                let mut board = job.board.lock().unwrap();
                board.stop = true;
                let last = board
                    .last_error
                    .clone()
                    .map(|e| format!("; the last answer: {e}"))
                    .unwrap_or_default();
                break Ended::Stopped(format!(
                    "no byte came for {} minutes{last}",
                    rules.give_up_after.as_secs().div_ceil(60)
                ));
            }
            // how many connections: one more while the last one made it faster, one fewer when the server is busy
            if now.duration_since(window_began) >= rules.window {
                let speed = have.saturating_sub(have_at_window) as f64
                    / now.duration_since(window_began).as_secs_f64();
                let mut board = job.board.lock().unwrap();
                let busy_lately = busy.is_some_and(|t| now.duration_since(t) < rules.busy_rest);
                if busy_lately && busy.is_some_and(|t| t >= window_began) {
                    board.target = board.target.saturating_sub(1).max(1);
                    growing = false;
                    probe_at = Some(now + rules.busy_rest);
                } else if growing {
                    let more_to_do = board.unclaimed() > 0;
                    if board.target < cap
                        && more_to_do
                        && (speed_before == 0.0 || speed >= speed_before * (1.0 + rules.grow_by))
                    {
                        board.target += 1;
                    } else if speed_before > 0.0 && speed < speed_before * (1.0 + rules.grow_by) {
                        growing = false;
                        probe_at = Some(now + rules.probe_again);
                    }
                } else if probe_at.is_some_and(|t| now >= t) && !busy_lately {
                    growing = true;
                    probe_at = None;
                }
                speed_before = speed;
                window_began = now;
                have_at_window = have;
            }
        }
    });
    // whatever happened, the list says what is on the disk (a cancel takes everything away below)
    save_done(
        &job.file,
        part,
        wanted.size,
        rules.piece,
        &job.board.lock().unwrap().done,
    );
    let changed = job.board.lock().unwrap().changed;
    match &ended {
        _ if changed => {
            let _ = std::fs::remove_file(part);
            forget(part);
        }
        Ended::Cancelled => {
            let _ = std::fs::remove_file(part);
            forget(part);
        }
        Ended::Done => {
            let _ = job.file.set_len(wanted.size);
            let _ = job.file.sync_all();
        }
        _ => {}
    }
    ended
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_address_says_when_it_runs_out_in_either_way_stores_write_it() {
        let at = expires_at("https://cas.example/x?X-Amz-Algorithm=AWS4&X-Amz-Date=20261213T050000Z&X-Amz-Expires=3600&sig=1")
            .unwrap();
        // 2026-12-13 06:00:00 UTC
        assert_eq!(
            at.duration_since(UNIX_EPOCH).unwrap().as_secs(),
            1_797_141_600
        );
        let at = expires_at("https://cdn.example/x?Expires=1797140462&Signature=abc").unwrap();
        assert_eq!(
            at.duration_since(UNIX_EPOCH).unwrap().as_secs(),
            1_797_140_462
        );
        assert_eq!(
            expires_at("https://huggingface.co/a/b/resolve/main/c.gguf"),
            None
        );
        assert_eq!(
            expires_at("https://x.example/?X-Amz-Date=garbage&X-Amz-Expires=5"),
            None
        );
    }

    #[test]
    fn the_list_of_finished_pieces_is_written_as_strata_writes_it_and_counts_only_for_its_own_file()
    {
        let dir = crate::testkit::scratch("pieces-list");
        let part = dir.join("m.gguf.part");
        let file = File::create(&part).unwrap();
        file.set_len(100).unwrap();
        let done = vec![true, true, false, true, false];
        save_done(&file, &part, 100, 20, &done);
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(chunks_path(&part)).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"v":1,"total":100,"chunk":20,"done":[[0,2],[3,4]]})
        );
        assert_eq!(load_done(&part, 100, 20), done);
        // a piece whose bytes are not all in the part is not finished, whatever the list says
        file.set_len(70).unwrap();
        assert_eq!(load_done(&part, 100, 20), [true, true, false, false, false]);
        // another file's list (another size) takes the part with it (closed first: Windows removes no open file, and
        // a download opens its part only after this)
        file.set_len(100).unwrap();
        drop(file);
        assert_eq!(load_done(&part, 120, 20), vec![false; 6]);
        assert!(!part.exists() && !chunks_path(&part).exists());
        // a part with no list is a stream from the start
        std::fs::write(&part, vec![0u8; 45]).unwrap();
        assert_eq!(load_done(&part, 100, 20), [true, true, false, false, false]);
        // one stream going on from a part in pieces keeps the run from the start and drops the list
        let file = std::fs::OpenOptions::new().write(true).open(&part).unwrap();
        file.set_len(100).unwrap();
        save_done(&file, &part, 100, 20, &[true, false, true, true, true]);
        single_ready(&part, Some(100));
        assert_eq!(std::fs::metadata(&part).unwrap().len(), 20);
        assert!(!chunks_path(&part).exists());
        // with no size said, the list's own is taken (a link's size is not known before it is asked for)
        file.set_len(100).unwrap();
        save_done(&file, &part, 100, 20, &[true, true, true, false, true]);
        single_ready(&part, None);
        assert_eq!(std::fs::metadata(&part).unwrap().len(), 60);
        // a list of another size keeps nothing
        file.set_len(100).unwrap();
        save_done(&file, &part, 100, 20, &[true; 5]);
        drop(file);
        single_ready(&part, Some(120));
        assert!(!part.exists() && !chunks_path(&part).exists());
    }

    #[test]
    fn the_last_pieces_are_shared_out_and_an_idle_connection_takes_the_back_half_of_a_run_not_begun(
    ) {
        let mut board = Board {
            done: vec![false; 10],
            owner: vec![None; 10],
            reach: vec![0; 10],
            active: 2,
            target: 2,
            next_id: 0,
            stop: false,
            fatal: None,
            busy_since: None,
            last_byte: Instant::now(),
            waiting: None,
            changed: false,
            last_error: None,
        };
        // ten pieces for two connections: the first takes half, the second half of what is left, so that the last ones
        // are shared out and not all in one run
        assert_eq!(board.take(1, 32), [0, 1, 2, 3, 4]);
        assert_eq!(board.take(2, 32), [5, 6, 7]);
        // connection 1 is into its first piece and finished the second; connection 2 has begun its first
        board.reach[0] = 7;
        board.done[1] = true;
        board.reach[5] = 3;
        // two more take what is left, one piece each
        board.active = 4;
        assert_eq!(board.take(3, 32), [8]);
        assert_eq!(board.take(4, 32), [9]);
        // a fifth finds nothing free: it takes the back half of the longest run nobody has begun (2, 3, 4 of the first)
        board.active = 5;
        assert_eq!(board.take(5, 32), [3, 4]);
        assert_eq!(board.owner[2], Some(1));
        assert_eq!(board.owner[7], Some(2));
        board.give_back(5);
        assert_eq!(board.owner[3], None);
    }
}
