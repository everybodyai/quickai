//! QuickAI's service of files on this computer while an engine's program prepares a model (C238 S3c, approved
//! 2026-12-13: "the test service is better"). The program's download addresses (`HF_ENDPOINT`, `MODELSCOPE_ENDPOINT`)
//! point here, under a folder for each site (`/huggingface`, `/modelscope`):
//!
//! - a file of the configuration QuickAI has is given from where it is, whole or by ranges, at any revision asked for;
//! - any other file is fetched by QuickAI, whole through its own downloader into a folder of its own and then given, or
//!   only the range asked for, passed on as it comes; each is said in the log;
//! - a site is contacted only as the person chose: a request under a mirror's folder goes to that mirror only when its
//!   field chooses it, and to Hugging Face otherwise; the login to Hugging Face goes to huggingface.co alone.
//!
//! So nothing is downloaded behind QuickAI's back, and a file nobody foresaw does not stop the preparation.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use quickai_core::registry::engine::Mirror;

use crate::downloader::FetchWith;

/// Hugging Face, where a file nobody chose a mirror for comes from.
pub const HUGGING_FACE: &str = "https://huggingface.co";

/// A file QuickAI has, by the repository and the path it has there.
#[derive(Clone, Debug, PartialEq)]
pub struct HubFile {
    /// `owner/name`, as Hugging Face names it.
    pub repo: String,
    /// The path in the repository.
    pub path: String,
    pub local: PathBuf,
}

/// Where the files nobody foresaw come from, and where those fetched whole are kept.
#[derive(Clone, Debug)]
pub struct Upstream {
    /// Hugging Face's address (the tests' service in the tests).
    pub hugging_face: String,
    /// The engine's mirrors, and which one the person chose, if any.
    pub mirrors: Vec<Mirror>,
    pub chosen: Option<String>,
    /// The logins and the connections, as for every download of the run.
    pub with: FetchWith,
    /// The folder the files fetched whole are kept in, by repository, revision and path.
    pub cache: PathBuf,
}

/// The service, running until it is dropped.
pub struct Hub {
    port: u16,
    stop: Arc<AtomicBool>,
    server: Arc<tiny_http::Server>,
    said: Arc<Mutex<Vec<String>>>,
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.server.unblock();
    }
}

impl Hub {
    /// Starts the service on a free port of this computer's own address.
    pub fn start(files: Vec<HubFile>, upstream: Upstream) -> std::io::Result<Hub> {
        let server = tiny_http::Server::http("127.0.0.1:0")
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let port = server
            .server_addr()
            .to_ip()
            .map(|a| a.port())
            .ok_or_else(|| std::io::Error::other("no port"))?;
        let server = Arc::new(server);
        let stop = Arc::new(AtomicBool::new(false));
        let said: Arc<Mutex<Vec<String>>> = Arc::default();
        let shared = Arc::new((files, upstream));
        {
            let server = server.clone();
            let stop = stop.clone();
            let said = said.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    let request = match server.recv_timeout(Duration::from_millis(200)) {
                        Ok(Some(request)) => request,
                        Ok(None) => continue,
                        Err(_) => break,
                    };
                    let shared = shared.clone();
                    let said = said.clone();
                    std::thread::spawn(move || answer(request, &shared.0, &shared.1, &said));
                }
            });
        }
        Ok(Hub {
            port,
            stop,
            server,
            said,
        })
    }

    /// The address the program is given for `site`: `http://127.0.0.1:<port>/<site>`.
    pub fn address_for(&self, site: &str) -> String {
        format!("http://127.0.0.1:{}/{site}", self.port)
    }

    /// What the service did, a line a request, since the last call (for the log).
    pub fn take_said(&self) -> Vec<String> {
        std::mem::take(&mut *self.said.lock().unwrap())
    }
}

/// What a request is for: the site's folder, then a file of a repository at a revision, or a call of the site's.
#[derive(Debug, PartialEq)]
enum Asked {
    File {
        site: String,
        repo: String,
        revision: String,
        path: String,
    },
    /// A call of Hugging Face's own (`/api/...`), passed on as it is.
    Call { site: String, rest: String },
}

/// Reads `/<site>/[…/]<owner>/<name>/resolve/<revision>/<path>`: the form of a file's address at Hugging Face and at
/// its mirrors (ModelScope's has `models/` in front), under the folder of a site the service answers for; and
/// `/huggingface/api/…`, a call of Hugging Face's.
fn read_address(url: &str, mirrors: &[Mirror]) -> Option<Asked> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let path = path.strip_prefix('/')?;
    let (site, rest) = path.split_once('/')?;
    if site != "huggingface" && !mirrors.iter().any(|m| m.id == site) {
        return None;
    }
    let rest = percent_decode(rest);
    if site == "huggingface" && rest.starts_with("api/") {
        return Some(Asked::Call {
            site: site.to_string(),
            rest,
        });
    }
    let parts: Vec<&str> = rest.split('/').collect();
    let at = parts.iter().position(|p| *p == "resolve")?;
    if at < 2 || parts.len() < at + 3 {
        return None;
    }
    let file = parts[at + 2..].join("/");
    (!file.is_empty() && !parts[at - 2].is_empty() && !parts[at - 1].is_empty()).then(|| {
        Asked::File {
            site: site.to_string(),
            repo: format!("{}/{}", parts[at - 2], parts[at - 1]),
            revision: parts[at + 1].to_string(),
            path: file,
        }
    })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(n) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(n);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Where a file nobody foresaw comes from: the mirror of its folder when the person chose it and it has the repository,
/// else Hugging Face (a mirror's own revision name, `master`, is Hugging Face's `main`). With the site used and the
/// revision asked of it, which name the folder a file fetched whole is kept in.
fn upstream_url(
    upstream: &Upstream,
    site: &str,
    repo: &str,
    revision: &str,
    path: &str,
) -> (String, String, String) {
    if site != "huggingface" && upstream.chosen.as_deref() == Some(site) {
        if let Some(mirror) = upstream
            .mirrors
            .iter()
            .find(|m| m.id == site && m.repos.iter().any(|r| r == repo))
        {
            return (
                mirror.url_of(repo, path),
                site.to_string(),
                revision.to_string(),
            );
        }
    }
    let revision = if site == "huggingface" {
        revision
    } else {
        "main"
    };
    (
        format!(
            "{}/{repo}/resolve/{revision}/{path}",
            upstream.hugging_face.trim_end_matches('/')
        ),
        "huggingface".to_string(),
        revision.to_string(),
    )
}

/// `bytes=a-b`, `bytes=a-`, `bytes=-n` of a file of `size` bytes: the first and last byte.
fn range_of(header: &str, size: u64) -> Option<(u64, u64)> {
    let spec = header
        .trim()
        .strip_prefix("bytes=")?
        .split(',')
        .next()?
        .trim();
    let (a, b) = spec.split_once('-')?;
    let (first, last) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (size.saturating_sub(n), size.checked_sub(1)?)
        }
        (a, "") => (a.parse().ok()?, size.checked_sub(1)?),
        (a, b) => (
            a.parse().ok()?,
            b.parse::<u64>().ok()?.min(size.checked_sub(1)?),
        ),
    };
    (first <= last && last < size).then_some((first, last))
}

fn header(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("a plain header")
}

fn request_header(request: &tiny_http::Request, name: &str) -> Option<String> {
    request
        .headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_string())
}

/// Gives the file at `local`: its size on a HEAD, the range asked for (206), or the whole of it.
fn give_file(request: tiny_http::Request, local: &Path) {
    let size = match std::fs::metadata(local) {
        Ok(m) => m.len(),
        Err(_) => {
            let _ = request.respond(tiny_http::Response::empty(404));
            return;
        }
    };
    let head = *request.method() == tiny_http::Method::Head;
    let range = request_header(&request, "Range");
    let mut headers = vec![
        header("Accept-Ranges", "bytes"),
        header("Content-Type", "application/octet-stream"),
        header("X-Linked-Size", &size.to_string()),
    ];
    let (status, first, length) = match range.as_deref() {
        Some(r) => match range_of(r, size) {
            Some((a, b)) => {
                headers.push(header("Content-Range", &format!("bytes {a}-{b}/{size}")));
                (206, a, b - a + 1)
            }
            None => {
                headers.push(header("Content-Range", &format!("bytes */{size}")));
                let _ =
                    request.respond(tiny_http::Response::empty(416).with_header(headers.remove(0)));
                return;
            }
        },
        None => (200, 0, size),
    };
    if head {
        let mut response = tiny_http::Response::new(
            tiny_http::StatusCode(status),
            headers,
            std::io::empty(),
            Some(length as usize),
            None,
        );
        response.add_header(header("Content-Length", &length.to_string()));
        let _ = request.respond(response);
        return;
    }
    let mut file = match std::fs::File::open(local) {
        Ok(f) => f,
        Err(_) => {
            let _ = request.respond(tiny_http::Response::empty(500));
            return;
        }
    };
    if file.seek(SeekFrom::Start(first)).is_err() {
        let _ = request.respond(tiny_http::Response::empty(500));
        return;
    }
    let body = file.take(length);
    let _ = request.respond(tiny_http::Response::new(
        tiny_http::StatusCode(status),
        headers,
        body,
        Some(length as usize),
        None,
    ));
}

/// Passes a request on to `url` as it is (a range, a HEAD, a call), with the login when its host is the one it is for.
fn pass_on(request: tiny_http::Request, url: &str, with: &FetchWith) -> Result<(), String> {
    let head = *request.method() == tiny_http::Method::Head;
    let mut builder = if head {
        ureq::head(url)
            .header("User-Agent", concat!("quickai/", env!("CARGO_PKG_VERSION")))
            .config()
            .http_status_as_error(false)
            .build()
    } else {
        crate::downloader::get_with_limits(url)
            .config()
            .http_status_as_error(false)
            .build()
    };
    if let Some(range) = request_header(&request, "Range") {
        builder = builder.header("Range", range);
    }
    if let Some(token) = with.login_for(url) {
        builder = builder.header("Authorization", format!("Bearer {token}"));
    }
    let response = builder.call().map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let mut headers = Vec::new();
    for name in [
        "Content-Type",
        "Content-Range",
        "Accept-Ranges",
        "ETag",
        "X-Linked-Size",
        "X-Linked-Etag",
        "X-Repo-Commit",
    ] {
        if let Some(v) = response.headers().get(name).and_then(|v| v.to_str().ok()) {
            headers.push(header(name, v));
        }
    }
    let length = response
        .headers()
        .get("Content-Length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok());
    if head {
        let mut answer = tiny_http::Response::new(
            tiny_http::StatusCode(status),
            headers,
            std::io::empty(),
            length,
            None,
        );
        if let Some(n) = length {
            answer.add_header(header("Content-Length", &n.to_string()));
        }
        let _ = request.respond(answer);
        return Ok(());
    }
    let body = response.into_body().into_reader();
    let _ = request.respond(tiny_http::Response::new(
        tiny_http::StatusCode(status),
        headers,
        body,
        length,
        None,
    ));
    Ok(())
}

/// Fetches the whole of `url` through QuickAI's downloader into `to`, unless it is there already.
fn fetch_whole(url: &str, to: &Path, with: &FetchWith) -> Result<(), String> {
    if to.is_file() {
        return Ok(());
    }
    let dir = to.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let name = to
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let download = quickai_core::lookup::present::Download {
        files: vec![quickai_core::lookup::present::Piece {
            kind: None,
            label: "file".into(),
            url: url.to_string(),
            store_as: name,
            name: url.rsplit('/').next().unwrap_or("").to_string(),
            size: None,
            sha256: None,
            place: None,
        }],
        bundle: None,
        source: String::new(),
        mode: None,
    };
    let mut job =
        crate::downloader::spawn_files_with(download, dir.to_path_buf(), with.clone(), || {});
    loop {
        if let Some(outcome) = job.poll() {
            return outcome.map(|_| ());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn answer(
    request: tiny_http::Request,
    files: &[HubFile],
    upstream: &Upstream,
    said: &Mutex<Vec<String>>,
) {
    let say = |line: String| said.lock().unwrap().push(line);
    let url = request.url().to_string();
    match read_address(&url, &upstream.mirrors) {
        None => {
            say(format!(
                "Asked for {url}, which is no file of a site QuickAI fetches from."
            ));
            let _ = request.respond(tiny_http::Response::empty(404));
        }
        Some(Asked::Call { rest, .. }) => {
            let to = format!("{}/{rest}", upstream.hugging_face.trim_end_matches('/'));
            say(format!("Asked {to}."));
            if let Err(e) = pass_on(request, &to, &upstream.with) {
                say(format!("{to} did not answer: {e}"));
            }
        }
        Some(Asked::File {
            site,
            repo,
            revision,
            path,
        }) => {
            if let Some(file) = files.iter().find(|f| f.repo == repo && f.path == path) {
                say(format!("Gave {repo}/{path} from {}.", file.local.display()));
                give_file(request, &file.local);
                return;
            }
            let (from, used, revision) = upstream_url(upstream, &site, &repo, &revision, &path);
            let ranged = request_header(&request, "Range").is_some();
            let head = *request.method() == tiny_http::Method::Head;
            if ranged || head {
                say(format!(
                    "Fetched {} of {from} for it.",
                    if head { "the size" } else { "a range" }
                ));
                if let Err(e) = pass_on(request, &from, &upstream.with) {
                    say(format!("{from} did not answer: {e}"));
                }
                return;
            }
            let kept = upstream
                .cache
                .join(&used)
                .join(&repo)
                .join(&revision)
                .join(&path);
            say(format!(
                "Fetching {from}, which the configuration does not list, into {}.",
                kept.display()
            ));
            match fetch_whole(&from, &kept, &upstream.with) {
                Ok(()) => give_file(request, &kept),
                Err(e) => {
                    say(format!("{from} could not be fetched: {e}"));
                    let _ = request.respond(tiny_http::Response::empty(502));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::range_server::{RangeServer, Served};

    fn modelscope(url: &str) -> Mirror {
        Mirror {
            id: "modelscope".into(),
            name: "ModelScope".into(),
            url: url.into(),
            repos: vec!["unsloth/Qwen4-35B-A3B-GGUF".into()],
            field: "download_source".into(),
        }
    }

    #[test]
    fn an_address_is_read_as_a_file_of_a_repository_at_a_revision_whatever_the_site_puts_in_front()
    {
        let mirrors = [modelscope(
            "https://www.modelscope.cn/models/{repo}/resolve/master/{path}",
        )];
        assert_eq!(
            read_address("/huggingface/unsloth/Qwen4-35B-A3B-GGUF/resolve/85a5/UD-Q4_K_XL/a%2Bb.gguf?download=1", &mirrors),
            Some(Asked::File {
                site: "huggingface".into(),
                repo: "unsloth/Qwen4-35B-A3B-GGUF".into(),
                revision: "85a5".into(),
                path: "UD-Q4_K_XL/a+b.gguf".into(),
            })
        );
        assert_eq!(
            read_address(
                "/modelscope/models/Qwen/Qwen4-35B-A3B/resolve/master/config.json",
                &mirrors
            ),
            Some(Asked::File {
                site: "modelscope".into(),
                repo: "Qwen/Qwen4-35B-A3B".into(),
                revision: "master".into(),
                path: "config.json".into(),
            })
        );
        assert_eq!(
            read_address(
                "/huggingface/api/models/Qwen/Qwen4-35B-A3B/revision/main",
                &mirrors
            ),
            Some(Asked::Call {
                site: "huggingface".into(),
                rest: "api/models/Qwen/Qwen4-35B-A3B/revision/main".into()
            })
        );
        // a site the service does not answer for, and what is no file
        assert_eq!(
            read_address("/elsewhere/a/b/resolve/main/c", &mirrors),
            None
        );
        assert_eq!(read_address("/huggingface/a/resolve/main", &mirrors), None);
    }

    #[test]
    fn a_range_is_read_as_its_first_and_last_byte() {
        assert_eq!(range_of("bytes=0-3", 10), Some((0, 3)));
        assert_eq!(range_of("bytes=4-", 10), Some((4, 9)));
        assert_eq!(range_of("bytes=-2", 10), Some((8, 9)));
        assert_eq!(range_of("bytes=5-100", 10), Some((5, 9)));
        assert_eq!(range_of("bytes=10-", 10), None);
        assert_eq!(range_of("lines=0-3", 10), None);
    }

    /// The service gives the files QuickAI has from where they are, fetches any other through QuickAI, and goes to a
    /// mirror only when the person chose it: otherwise a request at the mirror's address is fetched from Hugging Face.
    #[test]
    fn files_it_has_are_given_from_where_they_are_and_others_are_fetched_from_the_site_chosen() {
        let dir = crate::testkit::scratch("hub-serves");
        let upstream_hf = RangeServer::start();
        let upstream_ms = RangeServer::start();
        let local = dir.join("models").join("mmproj-BF16.gguf");
        std::fs::create_dir_all(local.parent().unwrap()).unwrap();
        std::fs::write(&local, b"0123456789").unwrap();
        upstream_hf.add(
            "Qwen/Qwen4-35B-A3B/resolve/main/tokenizer.json",
            Served::new(b"{\"tokenizer\":1}".to_vec()),
        );
        upstream_hf.add(
            "unsloth/Qwen4-35B-A3B-GGUF/resolve/main/config.json",
            Served::new(b"{\"from\":\"hf\"}".to_vec()),
        );
        upstream_ms.add(
            "models/unsloth/Qwen4-35B-A3B-GGUF/resolve/master/config.json",
            Served::new(b"{\"from\":\"ms\"}".to_vec()),
        );
        let mirror = modelscope(&format!(
            "{}/models/{{repo}}/resolve/master/{{path}}",
            upstream_ms.url("").trim_end_matches('/')
        ));
        let start = |chosen: Option<&str>| {
            Hub::start(
                vec![HubFile {
                    repo: "unsloth/Qwen4-35B-A3B-GGUF".into(),
                    path: "mmproj-BF16.gguf".into(),
                    local: local.clone(),
                }],
                Upstream {
                    hugging_face: upstream_hf.url("").trim_end_matches('/').to_string(),
                    mirrors: vec![mirror.clone()],
                    chosen: chosen.map(str::to_string),
                    with: FetchWith::default(),
                    cache: dir.join("fetched"),
                },
            )
            .unwrap()
        };
        let get = |url: &str, range: Option<&str>| -> (u16, Vec<u8>) {
            let mut request = ureq::get(url).config().http_status_as_error(false).build();
            if let Some(r) = range {
                request = request.header("Range", r);
            }
            let mut response = request.call().unwrap();
            let status = response.status().as_u16();
            (status, response.body_mut().read_to_vec().unwrap())
        };

        let hub = start(None);
        let hf = hub.address_for("huggingface");
        let ms = hub.address_for("modelscope");
        // a file it has: whole, by a range, at any revision; Hugging Face is not asked
        assert_eq!(
            get(
                &format!("{hf}/unsloth/Qwen4-35B-A3B-GGUF/resolve/85a5/mmproj-BF16.gguf"),
                None
            ),
            (200, b"0123456789".to_vec())
        );
        assert_eq!(
            get(
                &format!("{hf}/unsloth/Qwen4-35B-A3B-GGUF/resolve/main/mmproj-BF16.gguf"),
                Some("bytes=2-4")
            ),
            (206, b"234".to_vec())
        );
        // one it does not have: fetched whole through QuickAI's downloader, kept, given
        assert_eq!(
            get(
                &format!("{hf}/Qwen/Qwen4-35B-A3B/resolve/main/tokenizer.json"),
                None
            ),
            (200, b"{\"tokenizer\":1}".to_vec())
        );
        assert!(dir
            .join("fetched/huggingface/Qwen/Qwen4-35B-A3B/main/tokenizer.json")
            .is_file());
        // asked for at ModelScope's address while ModelScope is not chosen: from Hugging Face, ModelScope never asked
        assert_eq!(
            get(
                &format!("{ms}/models/unsloth/Qwen4-35B-A3B-GGUF/resolve/master/config.json"),
                None
            ),
            (200, b"{\"from\":\"hf\"}".to_vec())
        );
        assert!(upstream_ms.seen().is_empty(), "{:?}", upstream_ms.seen());
        let seen: Vec<String> = upstream_hf.seen().iter().map(|s| s.path.clone()).collect();
        assert!(
            !seen.iter().any(|p| p.contains("mmproj")),
            "a file QuickAI has is never fetched: {seen:?}"
        );
        assert!(
            !hub.take_said().is_empty(),
            "what it did is said for the log"
        );
        drop(hub);

        // chosen: the mirror's repositories come from it
        let hub = start(Some("modelscope"));
        let ms = hub.address_for("modelscope");
        assert_eq!(
            get(
                &format!("{ms}/models/unsloth/Qwen4-35B-A3B-GGUF/resolve/master/config.json"),
                None
            )
            .1,
            b"{\"from\":\"ms\"}".to_vec()
        );
        assert_eq!(upstream_ms.seen().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
