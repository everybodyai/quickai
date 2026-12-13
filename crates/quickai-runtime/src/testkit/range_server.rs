//! A hub of files that gives them in ranges, the way Hugging Face and the stores it sends files on to do, for the tests of
//! downloads in pieces (C238): every request on a thread of its own (so connections run at once, and the most at once is
//! counted), `Range: bytes=a-b` and `bytes=a-`, an ETag, a speed for each connection or for all of them together, a
//! signed address that runs out, and the faults a real network has: a connection that drops, a busy server (429), a
//! failing one (500), and one that does not give ranges at all.

use std::collections::BTreeMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A file the hub has.
#[derive(Clone)]
pub struct Served {
    pub data: Arc<Vec<u8>>,
    pub etag: Option<String>,
    /// Whether a `Range` is answered (206); `false` is a server that sends the whole file whatever it is asked.
    pub ranges: bool,
    /// Kilobytes a second for each connection (a route that is slow per connection: more connections, more speed).
    pub per_connection_kbps: Option<u64>,
    /// The file's own address answers with a signed address of `/cdn/` valid for this long, as Hugging Face does.
    pub signed_for: Option<Duration>,
}

impl Served {
    pub fn new(data: Vec<u8>) -> Served {
        Served {
            data: Arc::new(data),
            etag: Some("\"v1\"".to_string()),
            ranges: true,
            per_connection_kbps: None,
            signed_for: None,
        }
    }
}

/// What the hub does to the next requests for a range.
#[derive(Default)]
pub struct Faults {
    /// Each of the next ranged answers is cut after this many bytes (in order).
    pub cut_after: Vec<usize>,
    /// The next this many ranged requests are answered 429, with `Retry-After: 1`.
    pub busy: usize,
    /// The next this many ranged requests are answered 500.
    pub fail: usize,
    /// From now on, every ranged answer has this ETag (the file changed).
    pub new_etag: Option<String>,
}

/// One request, as the hub saw it.
#[derive(Clone, Debug)]
pub struct Seen {
    pub path: String,
    pub range: Option<String>,
    pub status: u16,
    pub login: bool,
}

pub struct RangeServer {
    base: String,
    files: Arc<Mutex<BTreeMap<String, Served>>>,
    pub faults: Arc<Mutex<Faults>>,
    seen: Arc<Mutex<Vec<Seen>>>,
    live: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    /// Kilobytes a second for all connections together (a thin line: more connections, no more speed).
    total_kbps: Arc<Mutex<Option<(u64, Instant)>>>,
    stop: Arc<AtomicBool>,
}

/// `20261213T050000Z` for a moment.
fn amz_date(at: SystemTime) -> String {
    let secs = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // the civil date of a day number (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// A body that is given out at a pace, cut where a fault says, and that counts a connection while it is read.
struct Paced {
    data: Arc<Vec<u8>>,
    at: usize,
    end: usize,
    cut_at: Option<usize>,
    per_connection: Option<u64>,
    total: Arc<Mutex<Option<(u64, Instant)>>>,
    live: Arc<AtomicUsize>,
    began: Instant,
    sent: usize,
}

impl Read for Paced {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.at >= self.end {
            return Ok(0);
        }
        if self.cut_at.is_some_and(|c| self.sent >= c) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "cut",
            ));
        }
        let mut n = (16 * 1024).min(out.len()).min(self.end - self.at);
        if let Some(c) = self.cut_at {
            n = n.min(c - self.sent).max(1);
        }
        if let Some(kbps) = self.per_connection {
            // this connection's own pace
            let due = Duration::from_secs_f64((self.sent + n) as f64 / (kbps as f64 * 1024.0));
            if let Some(wait) = due.checked_sub(self.began.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        let wait = {
            let mut total = self.total.lock().unwrap();
            match total.as_mut() {
                Some((kbps, next)) => {
                    // everyone's pace: each chunk takes its turn on the line
                    let now = Instant::now();
                    let start = (*next).max(now);
                    *next = start + Duration::from_secs_f64(n as f64 / (*kbps as f64 * 1024.0));
                    Some(*next - now)
                }
                None => None,
            }
        };
        if let Some(wait) = wait {
            std::thread::sleep(wait);
        }
        out[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        self.sent += n;
        Ok(n)
    }
}

impl Drop for Paced {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}

impl RangeServer {
    pub fn start() -> RangeServer {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let port = server.server_addr().to_ip().unwrap().port();
        let hub = RangeServer {
            base: format!("http://127.0.0.1:{port}"),
            files: Arc::default(),
            faults: Arc::default(),
            seen: Arc::default(),
            live: Arc::default(),
            peak: Arc::default(),
            total_kbps: Arc::default(),
            stop: Arc::new(AtomicBool::new(false)),
        };
        let (files, faults, seen, live, peak, total, stop, base) = (
            hub.files.clone(),
            hub.faults.clone(),
            hub.seen.clone(),
            hub.live.clone(),
            hub.peak.clone(),
            hub.total_kbps.clone(),
            hub.stop.clone(),
            hub.base.clone(),
        );
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let Ok(Some(request)) = server.recv_timeout(Duration::from_millis(20)) else {
                    continue;
                };
                let (files, faults, seen, live, peak, total, base) = (
                    files.clone(),
                    faults.clone(),
                    seen.clone(),
                    live.clone(),
                    peak.clone(),
                    total.clone(),
                    base.clone(),
                );
                std::thread::spawn(move || {
                    answer(request, &base, &files, &faults, &seen, &live, &peak, &total)
                });
            }
        });
        hub
    }

    pub fn add(&self, name: &str, served: Served) {
        self.files.lock().unwrap().insert(name.to_string(), served);
    }

    /// The file's own address.
    pub fn url(&self, name: &str) -> String {
        format!("{}/f/{name}", self.base)
    }

    /// Kilobytes a second for all connections together, from now on (`None`: as fast as it goes).
    pub fn limit_total(&self, kbps: Option<u64>) {
        *self.total_kbps.lock().unwrap() = kbps.map(|k| (k, Instant::now()));
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// The most connections that were reading at once.
    pub fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }
}

impl Drop for RangeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[allow(clippy::too_many_arguments)]
fn answer(
    request: tiny_http::Request,
    base: &str,
    files: &Mutex<BTreeMap<String, Served>>,
    faults: &Mutex<Faults>,
    seen: &Mutex<Vec<Seen>>,
    live: &Arc<AtomicUsize>,
    peak: &AtomicUsize,
    total: &Arc<Mutex<Option<(u64, Instant)>>>,
) {
    let url = request.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
    let range = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .map(|h| h.value.to_string());
    let login = request
        .headers()
        .iter()
        .any(|h| h.field.equiv("Authorization"));
    let note = |status: u16| {
        seen.lock().unwrap().push(Seen {
            path: path.to_string(),
            range: range.clone(),
            status,
            login,
        })
    };
    let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k, v).unwrap();
    let (name, signed) = match (path.strip_prefix("/f/"), path.strip_prefix("/cdn/")) {
        (Some(n), _) => (n, false),
        (_, Some(n)) => (n, true),
        _ => ("", false),
    };
    let Some(file) = files.lock().unwrap().get(name).cloned() else {
        note(404);
        let _ =
            request.respond(tiny_http::Response::from_string("not found").with_status_code(404));
        return;
    };
    // the hub's own address sends the request on to a signed one of its store
    if let (Some(ttl), false) = (file.signed_for, signed) {
        note(302);
        // the store is another host, as Hugging Face's is: `localhost` where the hub is `127.0.0.1`
        let store = base.replace("127.0.0.1", "localhost");
        let to = format!(
            "{store}/cdn/{name}?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Date={}&X-Amz-Expires={}&X-Amz-Signature=0",
            amz_date(SystemTime::now()),
            ttl.as_secs()
        );
        let _ = request.respond(
            tiny_http::Response::from_string("")
                .with_status_code(302)
                .with_header(header("Location", &to)),
        );
        return;
    }
    if signed {
        let q: BTreeMap<&str, &str> = query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .collect();
        let issued = q.get("X-Amz-Date").copied().unwrap_or("");
        let ttl = q
            .get("X-Amz-Expires")
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(0);
        let issued_at = crate::downloader::pieces::expires_at(&format!(
            "x?X-Amz-Date={issued}&X-Amz-Expires={ttl}"
        ));
        if issued_at.is_none_or(|t| SystemTime::now() > t) {
            note(403);
            let _ =
                request.respond(tiny_http::Response::from_string("expired").with_status_code(403));
            return;
        }
    }
    let len = file.data.len();
    let asked = range.as_deref().and_then(|r| {
        let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
        let a = a.trim().parse::<usize>().ok()?;
        let b = if b.trim().is_empty() {
            len.saturating_sub(1)
        } else {
            b.trim().parse::<usize>().ok()?
        };
        Some((a, b.min(len.saturating_sub(1))))
    });
    let mut etag = file.etag.clone();
    let mut cut_at = None;
    // the faults are for requests of data, not for the one byte a download first asks for
    if file.ranges && asked.is_some_and(|(a, b)| b > a) {
        let mut f = faults.lock().unwrap();
        if !f.cut_after.is_empty() {
            cut_at = Some(f.cut_after.remove(0));
        } else if f.busy > 0 {
            f.busy -= 1;
            drop(f);
            note(429);
            let _ = request.respond(
                tiny_http::Response::from_string("busy")
                    .with_status_code(429)
                    .with_header(header("Retry-After", "1")),
            );
            return;
        } else if f.fail > 0 {
            f.fail -= 1;
            drop(f);
            note(500);
            let _ =
                request.respond(tiny_http::Response::from_string("broken").with_status_code(500));
            return;
        }
        if let Some(new) = &f.new_etag {
            etag = Some(new.clone());
        }
    }
    let (status, from, to) = match asked {
        Some((a, b)) if file.ranges => {
            if a >= len || a > b {
                note(416);
                let _ = request.respond(tiny_http::Response::from_string("").with_status_code(416));
                return;
            }
            (206, a, b + 1)
        }
        _ => (200, 0, len),
    };
    note(status);
    let now = live.fetch_add(1, Ordering::SeqCst) + 1;
    peak.fetch_max(now, Ordering::SeqCst);
    let body = Paced {
        data: file.data.clone(),
        at: from,
        end: to,
        cut_at,
        per_connection: file.per_connection_kbps,
        total: total.clone(),
        live: live.clone(),
        began: Instant::now(),
        sent: 0,
    };
    let mut headers = vec![header("Accept-Ranges", "bytes")];
    if let Some(e) = etag {
        headers.push(header("ETag", &e));
    }
    if status == 206 {
        headers.push(header(
            "Content-Range",
            &format!("bytes {from}-{}/{len}", to - 1),
        ));
    }
    let answer = tiny_http::Response::new(
        tiny_http::StatusCode(status),
        headers,
        body,
        Some(to - from),
        None,
    );
    // a whole file says its length, as the stores of models do; a piece may be cut (`cut_after`), which only an answer
    // that does not say its length shows to the one who reads it
    let _ = request.respond(if status == 200 {
        answer.with_chunked_threshold(usize::MAX)
    } else {
        answer
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_written_as_the_stores_write_it() {
        assert_eq!(
            amz_date(UNIX_EPOCH + Duration::from_secs(1_797_138_000)),
            "20261213T050000Z"
        );
        assert_eq!(amz_date(UNIX_EPOCH), "19700101T000000Z");
        assert_eq!(
            amz_date(UNIX_EPOCH + Duration::from_secs(951_782_400)),
            "20000229T000000Z"
        );
    }
}
