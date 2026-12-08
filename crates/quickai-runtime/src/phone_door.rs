//! The door phones come in by (C236): while the person lets phones on the network connect (the Phone tab of Connect an
//! app), QuickAI listens on the local network, on a port of its own, and passes what a phone with the key asks to the
//! models it runs: the engine on this computer, and the run on each computer it set up (through that run's tunnel).
//! The engines themselves go on listening on this computer's loopback only, as they always have.
//!
//! What a phone asks:
//! - `GET /quickai/phone`: that this is QuickAI, its release and the computer's name;
//! - `GET /v1/models`: every model of every engine it reaches, each with the computer it runs on;
//! - anything else (`POST /v1/chat/completions` above all) goes to the engine of the model the body names, with that
//!   model's own name; a request that names none, to the first engine.
//!
//! Every request must carry the key (`Authorization: Bearer <key>`, or `X-Api-Key`); without it the answer is 401 and
//! nothing is passed on. The key is the door's own, not an engine's: a new key shuts every phone out. The door speaks
//! plain HTTP, as the engines do: the key keeps other devices of the network out, it does not hide what is said.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::net::{IpAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};

/// The port the door listens on unless the person's settings keep another (it is kept once chosen, so that a phone
/// that scanned the code finds it again).
pub const DEFAULT_PORT: u16 = 47321;

/// The header a phone names itself by (QuickAI for Android sends the phone's name), for the list of phones lately.
pub const PHONE_HEADER: &str = "X-QuickAI-Phone";

/// An engine the door passes requests to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoorTarget {
    /// The computer it runs on, as the window names it (`Office PC`, `Workstation`).
    pub computer: String,
    /// Whether it runs on another computer, reached through this one.
    pub through: bool,
    /// Its port on this computer's loopback (the engine's own, or its tunnel's).
    pub port: u16,
    /// The engine, by its id (`llamacpp`, `ollama`): the phone speaks to it as to that engine.
    pub engine: String,
}

/// A model a phone may choose: its name for the phone, and where it is.
#[derive(Clone, Debug, PartialEq)]
struct Offered {
    /// What the phone calls it: the engine's own name, or that name with the computer's when two engines have a model
    /// of the same name.
    id: String,
    /// The engine's own name for it.
    model: String,
    target: DoorTarget,
}

struct Shared {
    key: String,
    name: String,
    version: String,
    targets: Mutex<Vec<DoorTarget>>,
    /// The phones that came in, by the name they gave, and when they last did.
    phones: Mutex<BTreeMap<String, SystemTime>>,
    /// The models as last asked, and when: a chat is routed without asking every engine again each time.
    offered: Mutex<Option<(Instant, Vec<Offered>)>>,
    agent: ureq::Agent,
}

/// The door, open. Dropping it does not close it: `close` does.
pub struct Door {
    server: Arc<tiny_http::Server>,
    shared: Arc<Shared>,
    port: u16,
}

impl Door {
    /// Listens on every address of this computer at `port`, with `key`; `name` is the computer's, as phones show it.
    pub fn open(port: u16, key: &str, name: &str, version: &str) -> io::Result<Door> {
        let server = tiny_http::Server::http(("0.0.0.0", port))
            .map_err(|e| io::Error::new(io::ErrorKind::AddrInUse, e.to_string()))?;
        let port = server
            .server_addr()
            .to_ip()
            .map_or(port, |addr| addr.port());
        let server = Arc::new(server);
        let shared = Arc::new(Shared {
            key: key.to_string(),
            name: name.to_string(),
            version: version.to_string(),
            targets: Mutex::new(Vec::new()),
            phones: Mutex::new(BTreeMap::new()),
            offered: Mutex::new(None),
            agent: ureq::Agent::new_with_config(
                ureq::Agent::config_builder()
                    .http_status_as_error(false)
                    .max_redirects(0)
                    .max_redirects_will_error(false)
                    .build(),
            ),
        });
        let (accept, state) = (Arc::clone(&server), Arc::clone(&shared));
        std::thread::Builder::new()
            .name("phone door".into())
            .spawn(move || {
                while let Ok(request) = accept.recv() {
                    let state = Arc::clone(&state);
                    std::thread::spawn(move || handle(request, &state));
                }
            })?;
        Ok(Door {
            server,
            shared,
            port,
        })
    }

    /// The port it listens on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The engines it passes requests to now (the window says it as they start and stop).
    pub fn set_targets(&self, targets: Vec<DoorTarget>) {
        let mut now = lock(&self.shared.targets);
        if *now != targets {
            *now = targets;
            *lock(&self.shared.offered) = None;
        }
    }

    /// The phones that came in, the latest first.
    pub fn phones(&self) -> Vec<(String, SystemTime)> {
        let mut phones: Vec<_> = lock(&self.shared.phones)
            .iter()
            .map(|(name, at)| (name.clone(), *at))
            .collect();
        phones.sort_by_key(|p| std::cmp::Reverse(p.1));
        phones
    }

    /// Stops listening: the port is free once the requests going on end.
    pub fn close(&self) {
        self.server.unblock();
    }
}

/// How many phones are remembered (the latest ones).
const MAX_PHONES: usize = 32;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A new key: 128 random bits, as 26 letters and digits (lower case, no 0/1/l/o to misread).
pub fn new_key() -> String {
    const ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = [0u8; 26];
    if getrandom::fill(&mut bytes).is_err() {
        // no source of randomness: the time and the process, hashed, rather than no key at all
        use sha2::{Digest, Sha256};
        let seed = format!("{:?}{}", SystemTime::now(), std::process::id());
        bytes.copy_from_slice(&Sha256::digest(seed.as_bytes())[..26]);
    }
    bytes
        .iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect()
}

/// This computer's address on the local network, as a phone reaches it: the one its traffic to the internet would
/// leave by (no packet is sent; a computer with no route out has none).
pub fn lan_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("192.0.2.1", 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// This computer's name, as phones show it (`Office-PC`): its host name.
pub fn computer_name() -> String {
    gethostname::gethostname()
        .to_string_lossy()
        .trim()
        .trim_end_matches(".local")
        .to_string()
}

/// What the QR code says: a `quickai://` link a phone opens, with the address, the key and the computer's name.
pub fn link(address: &str, key: &str, name: &str) -> String {
    format!(
        "quickai://connect?u={}&k={}&n={}",
        escape(&format!("http://{address}")),
        escape(key),
        escape(name)
    )
}

/// A value as it goes in a link: letters, digits and `-._~` as they are, every other byte as `%XX`.
fn escape(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn header<'a>(request: &'a tiny_http::Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

/// The request carries the door's key.
fn allowed(request: &tiny_http::Request, key: &str) -> bool {
    let given = header(request, "Authorization")
        .and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
        .or_else(|| header(request, "X-Api-Key"))
        .unwrap_or("")
        .trim();
    // the same time whatever the key given, as far as its length allows
    !key.is_empty()
        && given.len() == key.len()
        && given
            .bytes()
            .zip(key.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

fn answer_json(request: tiny_http::Request, status: u16, body: &Value) {
    let header = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
        .expect("a header");
    let _ = request.respond(
        tiny_http::Response::from_string(body.to_string())
            .with_status_code(status)
            .with_header(header),
    );
}

fn error(request: tiny_http::Request, status: u16, message: &str) {
    answer_json(
        request,
        status,
        &json!({ "error": { "message": message, "type": "quickai_phone_door" } }),
    );
}

fn handle(mut request: tiny_http::Request, state: &Shared) {
    if !allowed(&request, &state.key) {
        return error(
            request,
            401,
            "This is QuickAI's door for phones: scan the code QuickAI shows (Connect an app, Phone) to get its key.",
        );
    }
    let phone = header(&request, PHONE_HEADER)
        .map(|n| n.trim().chars().take(60).collect::<String>())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "A phone".to_string());
    {
        // the latest few only: a name is whatever the device says, so the list has an end
        let mut phones = lock(&state.phones);
        phones.insert(phone, SystemTime::now());
        while phones.len() > MAX_PHONES {
            let Some(oldest) = phones
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(n, _)| n.clone())
            else {
                break;
            };
            phones.remove(&oldest);
        }
    }

    let path = request.url().to_string();
    let method = request.method().as_str().to_string();
    let route = path.split('?').next().unwrap_or("").trim_end_matches('/');
    if method == "GET" && route == "/quickai/phone" {
        let body = json!({ "quickai": state.version, "name": state.name });
        return answer_json(request, 200, &body);
    }
    if method == "GET" && route == "/v1/models" {
        let offered = offered(state, true);
        let data: Vec<Value> = offered
            .iter()
            .map(|o| {
                json!({
                    "id": o.id,
                    "object": "model",
                    "owned_by": o.target.computer,
                    "quickai": {
                        "computer": o.target.computer,
                        "through": o.target.through.then(|| state.name.clone()),
                        "engine": o.target.engine,
                    },
                })
            })
            .collect();
        return answer_json(request, 200, &json!({ "object": "list", "data": data }));
    }

    // a phone lists the models and chats, and the door passes on nothing else: an engine has more on its port (Ollama
    // deletes and pulls models there, llama-server changes its slots) than a key on the network is to reach
    if !(method == "POST" && route == "/v1/chat/completions") {
        return error(
            request,
            404,
            "QuickAI's door for phones serves the list of models (GET /v1/models) and the chat (POST /v1/chat/completions) only.",
        );
    }
    // the body names the model: it goes to that model's engine, by the engine's own name for it
    let mut body = Vec::new();
    let _ = request
        .as_reader()
        .take(64 * 1024 * 1024)
        .read_to_end(&mut body);
    let mut parsed: Option<Value> = serde_json::from_slice(&body).ok();
    let asked = parsed
        .as_ref()
        .and_then(|v| v.get("model"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let target = match &asked {
        Some(name) => {
            let found =
                find(&offered(state, false), name).or_else(|| find(&offered(state, true), name));
            match found {
                Some(o) => {
                    if o.model != *name {
                        if let Some(v) = parsed.as_mut() {
                            v["model"] = Value::String(o.model.clone());
                            body = serde_json::to_vec(v).unwrap_or(body);
                        }
                    }
                    Some(o.target)
                }
                None => {
                    return error(
                        request,
                        404,
                        &format!(
                            "{name} is not running on {} or a computer it reaches now.",
                            state.name
                        ),
                    )
                }
            }
        }
        None => lock(&state.targets).first().cloned(),
    };
    let Some(target) = target else {
        return error(
            request,
            503,
            &format!(
                "No model runs on {} now: start one in QuickAI there.",
                state.name
            ),
        );
    };
    pass_on(request, state, &target, &method, &path, body);
}

fn find(offered: &[Offered], name: &str) -> Option<Offered> {
    offered.iter().find(|o| o.id == name).cloned()
}

/// Every model the engines offer, as phones are to know them: asked again when `fresh`, or when the last time is
/// older than a few seconds.
fn offered(state: &Shared, fresh: bool) -> Vec<Offered> {
    if !fresh {
        if let Some((at, list)) = lock(&state.offered).as_ref() {
            if at.elapsed() < Duration::from_secs(10) {
                return list.clone();
            }
        }
    }
    let targets = lock(&state.targets).clone();
    let mut found: Vec<(String, DoorTarget)> = Vec::new();
    for target in &targets {
        for model in models_of(state, target) {
            found.push((model, target.clone()));
        }
    }
    let list: Vec<Offered> = found
        .iter()
        .map(|(model, target)| {
            let name = shown(model);
            let twice = found.iter().filter(|(m, _)| shown(m) == name).count() > 1;
            Offered {
                id: if twice {
                    format!("{name} @ {}", target.computer)
                } else {
                    name
                },
                model: model.clone(),
                target: target.clone(),
            }
        })
        .collect();
    *lock(&state.offered) = Some((Instant::now(), list.clone()));
    list
}

/// A model as a phone is shown it: llama-server names its model by the file's whole path, which says nothing a phone
/// needs (and where the file lies on the computer), so a path is shown as its file's name, without `.gguf`.
fn shown(model: &str) -> String {
    let file = model.rsplit(['/', '\\']).next().unwrap_or(model);
    file.strip_suffix(".gguf").unwrap_or(file).to_string()
}

/// The models an engine lists (`/v1/models`); an engine that does not answer in time lists none.
fn models_of(state: &Shared, target: &DoorTarget) -> Vec<String> {
    let response = state
        .agent
        .get(format!("http://127.0.0.1:{}/v1/models", target.port))
        .config()
        .timeout_global(Some(Duration::from_secs(4)))
        .build()
        .call();
    let Ok(mut response) = response else {
        return Vec::new();
    };
    if !response.status().is_success() {
        return Vec::new();
    }
    let listed: Value = response.body_mut().read_json().unwrap_or(Value::Null);
    listed["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m["id"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The request, to `target`'s engine, and its answer back as it comes (a chat streams).
fn pass_on(
    request: tiny_http::Request,
    state: &Shared,
    target: &DoorTarget,
    method: &str,
    path: &str,
    body: Vec<u8>,
) {
    let mut builder = ureq::http::Request::builder()
        .method(method)
        .uri(format!("http://127.0.0.1:{}{path}", target.port));
    for h in request.headers() {
        let name = h.field.as_str().as_str();
        // the door's key is not the engine's; the length is the body's as it goes on
        if [
            "host",
            "connection",
            "authorization",
            "x-api-key",
            "content-length",
            PHONE_HEADER,
        ]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
        {
            continue;
        }
        builder = builder.header(name, h.value.as_str());
    }
    let answered = builder.body(body).map(|r| state.agent.run(r));
    let response = match answered {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => {
            return error(
                request,
                502,
                &format!("The model on {} did not answer: {e}", target.computer),
            )
        }
        Err(_) => return error(request, 400, "The request could not be read."),
    };
    let status = response.status().as_u16();
    let streams = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.contains("text/event-stream"));
    let length = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok());
    let mut headers = Vec::new();
    for (name, value) in response.headers() {
        let n = name.as_str();
        if n.eq_ignore_ascii_case("transfer-encoding") || n.eq_ignore_ascii_case("connection") {
            continue;
        }
        if let Ok(v) = value.to_str() {
            if let Ok(h) = tiny_http::Header::from_bytes(n.as_bytes(), v.as_bytes()) {
                headers.push(h);
            }
        }
    }
    let reader = response.into_body().into_reader();
    match length.filter(|_| !streams) {
        Some(length) => {
            let _ = request.respond(tiny_http::Response::new(
                tiny_http::StatusCode(status),
                headers,
                reader,
                Some(length),
                None,
            ));
        }
        None => crate::proxy::relay_as_it_arrives(request, status, &headers, reader),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// An engine that lists `models` and answers a chat with the model it was asked for.
    fn engine(models: &'static [&'static str]) -> u16 {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                let answer = if request.url() == "/v1/models" {
                    let data: Vec<Value> = models.iter().map(|m| json!({ "id": m })).collect();
                    json!({ "data": data })
                } else {
                    let asked: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let key = request.headers().iter().any(|h| {
                        h.field
                            .as_str()
                            .as_str()
                            .eq_ignore_ascii_case("authorization")
                    });
                    json!({ "model": asked["model"], "key_passed": key })
                };
                let _ = request.respond(tiny_http::Response::from_string(answer.to_string()));
            }
        });
        port
    }

    fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn ask(
        port: u16,
        method: &str,
        path: &str,
        key: Option<&str>,
        body: Option<Value>,
    ) -> (u16, Value) {
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build(),
        );
        let url = format!("http://127.0.0.1:{port}{path}");
        let with = |r: ureq::RequestBuilder<ureq::typestate::WithoutBody>| match key {
            Some(k) => r
                .header("Authorization", format!("Bearer {k}"))
                .header(PHONE_HEADER, "Test phone"),
            None => r,
        };
        let mut response = match method {
            "GET" => with(agent.get(&url)).call().unwrap(),
            _ => {
                let r = agent.post(&url);
                let r = match key {
                    Some(k) => r
                        .header("Authorization", format!("Bearer {k}"))
                        .header(PHONE_HEADER, "Test phone"),
                    None => r,
                };
                r.send_json(body.unwrap_or(Value::Null)).unwrap()
            }
        };
        let status = response.status().as_u16();
        (
            status,
            response.body_mut().read_json().unwrap_or(Value::Null),
        )
    }

    #[test]
    fn a_phone_without_the_key_is_turned_away_and_nothing_is_passed_on() {
        let door = Door::open(free_port(), "secret", "Office PC", "0.2.15").unwrap();
        door.set_targets(vec![DoorTarget {
            computer: "Office PC".into(),
            through: false,
            port: engine(&["gemma"]),
            engine: "llamacpp".into(),
        }]);
        let (status, _) = ask(door.port(), "GET", "/v1/models", None, None);
        assert_eq!(status, 401);
        let (status, _) = ask(door.port(), "GET", "/v1/models", Some("wrong!"), None);
        assert_eq!(status, 401);
        assert!(door.phones().is_empty());
        door.close();
    }

    #[test]
    fn the_models_of_each_computer_are_listed_and_a_chat_goes_to_the_one_it_names() {
        let door = Door::open(free_port(), "secret", "Office PC", "0.2.15").unwrap();
        door.set_targets(vec![
            DoorTarget {
                computer: "Office PC".into(),
                through: false,
                port: engine(&["gemma", "qwen"]),
                engine: "llamacpp".into(),
            },
            DoorTarget {
                computer: "Workstation".into(),
                through: true,
                port: engine(&["qwen", "gpt-oss"]),
                engine: "ollama".into(),
            },
        ]);
        let (status, hello) = ask(door.port(), "GET", "/quickai/phone", Some("secret"), None);
        assert_eq!((status, hello["name"].as_str()), (200, Some("Office PC")));
        let (_, listed) = ask(door.port(), "GET", "/v1/models", Some("secret"), None);
        let ids: Vec<&str> = listed["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            ["gemma", "qwen @ Office PC", "qwen @ Workstation", "gpt-oss"]
        );
        assert_eq!(listed["data"][3]["quickai"]["through"], "Office PC");
        assert_eq!(listed["data"][3]["quickai"]["engine"], "ollama");
        // the model the phone names goes to its engine, by the engine's own name, and the door's key stays here
        let (status, said) = ask(
            door.port(),
            "POST",
            "/v1/chat/completions",
            Some("secret"),
            Some(json!({ "model": "qwen @ Workstation" })),
        );
        assert_eq!(status, 200);
        assert_eq!(said["model"], "qwen");
        assert_eq!(said["key_passed"], false);
        let (status, _) = ask(
            door.port(),
            "POST",
            "/v1/chat/completions",
            Some("secret"),
            Some(json!({ "model": "llama" })),
        );
        assert_eq!(status, 404);
        assert_eq!(door.phones()[0].0, "Test phone");
        door.close();
    }

    #[test]
    fn the_link_carries_the_address_the_key_and_the_name() {
        assert_eq!(
            link("192.168.1.20:47321", "abc", "Office PC"),
            "quickai://connect?u=http%3A%2F%2F192.168.1.20%3A47321&k=abc&n=Office%20PC"
        );
        let key = new_key();
        assert_eq!(key.len(), 26);
        assert_ne!(key, new_key());
    }

    #[test]
    fn a_model_named_by_its_path_is_shown_by_its_file_name_and_still_reached() {
        let door = Door::open(free_port(), "secret", "Office PC", "0.2.15").unwrap();
        door.set_targets(vec![DoorTarget {
            computer: "Office PC".into(),
            through: false,
            port: engine(&["/home/someone/.quickai/models/LFM2.5-1.2B-Instruct-Q4_K_M.gguf"]),
            engine: "llamacpp".into(),
        }]);
        let (_, listed) = ask(door.port(), "GET", "/v1/models", Some("secret"), None);
        assert_eq!(listed["data"][0]["id"], "LFM2.5-1.2B-Instruct-Q4_K_M");
        let (status, said) = ask(
            door.port(),
            "POST",
            "/v1/chat/completions",
            Some("secret"),
            Some(json!({ "model": "LFM2.5-1.2B-Instruct-Q4_K_M" })),
        );
        assert_eq!(status, 200);
        assert_eq!(
            said["model"],
            "/home/someone/.quickai/models/LFM2.5-1.2B-Instruct-Q4_K_M.gguf"
        );
        assert_eq!(shown(r"C:\Users\someone\m.gguf"), "m");
        door.close();
    }

    #[test]
    fn nothing_but_the_list_and_the_chat_is_passed_on() {
        let door = Door::open(free_port(), "secret", "Office PC", "0.2.15").unwrap();
        door.set_targets(vec![DoorTarget {
            computer: "Office PC".into(),
            through: false,
            port: engine(&["gemma"]),
            engine: "ollama".into(),
        }]);
        // what an engine has besides the chat stays out of a phone's reach, with the key too
        for (method, path) in [
            ("POST", "/api/delete"),
            ("POST", "/api/pull"),
            ("POST", "/v1/completions"),
            ("GET", "/props"),
            ("POST", "/slots/0?action=erase"),
            ("GET", "/v1/chat/completions"),
        ] {
            let (status, said) = ask(
                door.port(),
                method,
                path,
                Some("secret"),
                Some(json!({ "model": "gemma" })),
            );
            assert_eq!(status, 404, "{method} {path}");
            assert_eq!(
                said["error"]["type"], "quickai_phone_door",
                "{method} {path}"
            );
        }
        let (status, _) = ask(
            door.port(),
            "POST",
            "/v1/chat/completions",
            Some("secret"),
            Some(json!({ "model": "gemma" })),
        );
        assert_eq!(status, 200);
        door.close();
    }
}
