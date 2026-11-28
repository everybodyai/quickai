//! A stand-in for an engine behind the gateway that says what reached it (C230): how many bytes of each request's body
//! came, their SHA-256, whether the body came to its end, and when the byte at a chosen offset came. It reads a body by
//! its `Content-Length`, or in chunks, and answers each request with a chat reply streamed as the OpenAI API streams
//! one, whose words say those things (`received N bytes, sha256 H`), so that a client sees what reached the engine.
//! A body that stops coming before its end is answered after `QUIET`, with what came: a test fails, and does not
//! hang.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

/// How long a request may send nothing before it is answered with what came.
const QUIET: Duration = Duration::from_secs(8);

/// What reached the engine of one request.
#[derive(Clone, Debug)]
pub struct Received {
    /// The request line and the headers, as they came (lower case).
    pub head: String,
    /// The bytes of the body, and their SHA-256 in hexadecimal.
    pub bytes: u64,
    pub sha256: String,
    /// The body came to its end: its length, or the last chunk.
    pub whole: bool,
    /// When the byte at the offset the upstream watches came, if it did.
    pub mark_at: Option<Instant>,
}

impl Received {
    /// The value of the header `name` (lower case), when the request had it.
    pub fn header(&self, name: &str) -> Option<&str> {
        header_of(&self.head, name)
    }
}

fn header_of<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == name).then(|| value.trim())
    })
}

/// The SHA-256 of `bytes`, in hexadecimal.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The words of the reply to a request whose body was `bytes` long with the digest `sha256`.
pub fn reply_words(bytes: u64, sha256: &str) -> String {
    format!("received {bytes} bytes, sha256 {sha256}")
}

pub struct CountingUpstream {
    port: u16,
    received: Arc<Mutex<Vec<Received>>>,
}

impl CountingUpstream {
    /// Listens on a free port; `mark` is the offset of the byte whose arrival is timed.
    pub fn start(mark: u64) -> CountingUpstream {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().unwrap().port();
        let received: Arc<Mutex<Vec<Received>>> = Arc::default();
        let kept = received.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let kept = kept.clone();
                std::thread::spawn(move || serve(stream, mark, &kept));
            }
        });
        CountingUpstream { port, received }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// What reached it so far, a request each.
    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }

    /// What reached it once `n` requests have been answered, or after `within`.
    pub fn wait_for(&self, n: usize, within: Duration) -> Vec<Received> {
        let deadline = Instant::now() + within;
        loop {
            let got = self.received();
            if got.len() >= n || Instant::now() >= deadline {
                return got;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Counts the bytes of a body as they come.
struct Counter {
    bytes: u64,
    hasher: Sha256,
    mark: u64,
    mark_at: Option<Instant>,
}

impl Counter {
    fn take(&mut self, piece: &[u8]) {
        let before = self.bytes;
        self.bytes += piece.len() as u64;
        if self.mark_at.is_none() && before <= self.mark && self.mark < self.bytes {
            self.mark_at = Some(Instant::now());
        }
        self.hasher.update(piece);
    }
}

/// Reads the request of a connection (the answer says the connection closes) and answers it.
fn serve(stream: TcpStream, mark: u64, kept: &Arc<Mutex<Vec<Received>>>) {
    let _ = stream.set_read_timeout(Some(QUIET));
    let Ok(mut out) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        head.push_str(&line.to_ascii_lowercase());
    }
    let mut counter = Counter {
        bytes: 0,
        hasher: Sha256::new(),
        mark,
        mark_at: None,
    };
    let chunked = header_of(&head, "transfer-encoding").is_some_and(|v| v.contains("chunked"));
    let whole = if chunked {
        read_chunked(&mut reader, &mut counter).is_some()
    } else {
        let length: u64 = header_of(&head, "content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        read_length(&mut reader, length, &mut counter)
    };
    let got = Received {
        head,
        bytes: counter.bytes,
        sha256: hex(&counter.hasher.finalize()),
        whole,
        mark_at: counter.mark_at,
    };
    let words = reply_words(got.bytes, &got.sha256);
    kept.lock().unwrap().push(got);
    let delta = serde_json::json!({"choices": [{"index": 0, "delta": {"role": "assistant", "content": words}, "finish_reason": null}]});
    let end = serde_json::json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
    let body = format!("data: {delta}\n\ndata: {end}\n\ndata: [DONE]\n\n");
    let answer = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = out.write_all(answer.as_bytes());
    let _ = out.flush();
}

/// Reads a body of `length` bytes; whether all of it came.
fn read_length(reader: &mut impl Read, length: u64, counter: &mut Counter) -> bool {
    let mut buf = vec![0u8; 64 * 1024];
    let mut left = length;
    while left > 0 {
        let n = buf.len().min(left as usize);
        match reader.read(&mut buf[..n]) {
            Ok(0) | Err(_) => return false,
            Ok(read) => {
                counter.take(&buf[..read]);
                left -= read as u64;
            }
        }
    }
    true
}

/// Reads a chunked body; `None` when it stopped before its last chunk.
fn read_chunked(reader: &mut impl BufRead, counter: &mut Counter) -> Option<()> {
    loop {
        let mut size_line = String::new();
        if reader.read_line(&mut size_line).ok()? == 0 {
            return None;
        }
        let size = u64::from_str_radix(size_line.trim().split(';').next()?.trim(), 16).ok()?;
        if size == 0 {
            // the trailers, up to the blank line
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).ok()? == 0 || line == "\r\n" || line == "\n" {
                    return Some(());
                }
            }
        }
        if !read_length(reader, size, counter) {
            return None;
        }
        let mut end = [0u8; 2];
        reader.read_exact(&mut end).ok()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stand-in counts a body sent by its length and one sent in chunks, and says so in its reply.
    #[test]
    fn it_counts_a_body_by_its_length_and_in_chunks() {
        let upstream = CountingUpstream::start(5);
        let body = b"hello, world".to_vec();
        let reply = ureq::post(format!("http://127.0.0.1:{}/x", upstream.port()))
            .send(&body[..])
            .unwrap()
            .into_body()
            .read_to_string()
            .unwrap();
        assert!(
            reply.contains(&reply_words(12, &sha256_hex(&body))),
            "{reply}"
        );
        let chunked = ureq::post(format!("http://127.0.0.1:{}/x", upstream.port()))
            .send(ureq::SendBody::from_owned_reader(std::io::Cursor::new(
                body.clone(),
            )))
            .unwrap()
            .into_body()
            .read_to_string()
            .unwrap();
        assert!(chunked.contains(&reply_words(12, &sha256_hex(&body))));
        let got = upstream.wait_for(2, Duration::from_secs(5));
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|g| g.whole && g.mark_at.is_some()));
        assert_eq!(got[0].header("content-length"), Some("12"));
        assert_eq!(got[1].header("transfer-encoding"), Some("chunked"));
    }
}
