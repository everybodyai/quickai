//! QuickAI's own MCP client (C204): it starts a server of the person's list, asks it for its tools and calls them, for
//! the chat of the window, whatever engine runs the model. A server that is a command is started as every program
//! QuickAI starts (a process group of its own, gone with QuickAI, no console window) and talked to in lines of JSON-RPC
//! over its input and output; one at an address is talked to over Streamable HTTP, as the bridge does (`mcp_bridge`).

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, Command};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError};
use quickai_core::mcp::{Reach, Server};
use serde_json::{json, Value as Json};

use crate::mcp_bridge::{exchange, Session};
use crate::mcp_watch::{Seer, Watch};
use crate::runtime::process::Daemon;

/// How long a server may take to answer that it is there: `npx` and `uvx` fetch a server the first time it is started.
pub const START_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a tool may work.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(300);
/// The version of the protocol QuickAI speaks; a server answers with the one it takes.
const PROTOCOL: &str = "2025-03-26";
/// The lines of what a server said on its error output that a failure quotes.
const ERROR_LINES: usize = 6;

/// A tool a server offers: its name, what it does, and the JSON Schema of its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Json,
}

pub use crate::tool_media::ToolOutput;
use crate::tool_media::{name_of, Gathered, MOST_LINKS};

/// A server QuickAI talks to.
pub struct Client {
    transport: Transport,
    next_id: u64,
    /// The server said it offers resources: a file one of its tools links to can be read (`resources/read`).
    reads: bool,
    /// Told of each message, for the Live traffic tab.
    seer: Seer,
}

enum Transport {
    Stdio {
        daemon: Daemon,
        input: ChildStdin,
        lines: Receiver<Json>,
        errors: Arc<Mutex<VecDeque<String>>>,
    },
    Http {
        agent: ureq::Agent,
        url: String,
        headers: BTreeMap<String, String>,
        session: Session,
    },
}

impl Client {
    /// Starts `server` and says hello: the server is ready for `tools` and `call`, or why not.
    pub fn start(server: &Server) -> Result<Client, String> {
        Client::start_watched(server, None)
    }

    /// The same, with `watch` told of every message between QuickAI and the server.
    pub fn start_watched(server: &Server, watch: Option<Watch>) -> Result<Client, String> {
        let seer = Seer::new(&server.name, watch);
        let transport = match &server.reach {
            Reach::Command { command, args, env } => {
                spawn(command, args, env).inspect_err(|why| {
                    // no message was sent: what is shown is that it did not start
                    let id = seer.asked(false, "start", &Json::Null, true);
                    seer.failed(id, why);
                })?
            }
            Reach::Url { url, headers } => Transport::Http {
                agent: ureq::Agent::config_builder()
                    .http_status_as_error(false)
                    .timeout_connect(Some(Duration::from_secs(30)))
                    .timeout_global(Some(CALL_TIMEOUT))
                    .build()
                    .into(),
                url: url.clone(),
                headers: headers.clone(),
                session: Session::default(),
            },
        };
        let mut client = Client {
            transport,
            next_id: 1,
            reads: false,
            seer,
        };
        let hello = client.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": { "name": "quickai", "version": env!("CARGO_PKG_VERSION") },
            }),
            START_TIMEOUT,
        )?;
        client.reads = hello
            .pointer("/capabilities/resources")
            .is_some_and(Json::is_object);
        if let Transport::Http { session, .. } = &mut client.transport {
            session.protocol = hello
                .get("protocolVersion")
                .and_then(Json::as_str)
                .map(str::to_string);
        }
        client.notify("notifications/initialized")?;
        Ok(client)
    }

    /// The tools the server offers now (all of their pages).
    pub fn tools(&mut self) -> Result<Vec<Tool>, String> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..50 {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let page = self.request("tools/list", params, START_TIMEOUT)?;
            if let Some(list) = page.get("tools").and_then(Json::as_array) {
                tools.extend(list.iter().filter_map(tool_of));
            }
            cursor = page
                .get("nextCursor")
                .and_then(Json::as_str)
                .filter(|c| !c.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(tools)
    }

    /// Calls the tool `name` with `arguments` (a JSON object): what it gave back, its text and its pictures and sounds;
    /// a file it links to is read from this server (C229), when the server offers its files to be read.
    pub fn call(&mut self, name: &str, arguments: &Json) -> Result<ToolOutput, String> {
        let arguments = if arguments.is_object() {
            arguments.clone()
        } else {
            json!({})
        };
        let result = self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
            CALL_TIMEOUT,
        )?;
        let reads = self.reads;
        let mut read = |uri: &str| {
            if !reads {
                return Err(NOT_READ.to_string());
            }
            self.request("resources/read", json!({ "uri": uri }), CALL_TIMEOUT)
        };
        Ok(output_with(&result, &mut read))
    }

    /// One request and its answer's `result`; an error the server sent is an error here.
    fn request(&mut self, method: &str, params: Json, timeout: Duration) -> Result<Json, String> {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let seen = self.seer.asked(false, method, &message, true);
        let seer = &self.seer;
        let answer = match &mut self.transport {
            Transport::Http {
                agent,
                url,
                headers,
                session,
            } => exchange(
                agent,
                url,
                headers,
                session,
                &message.to_string(),
                Some(&json!(id)),
            )
            .and_then(|said| {
                let mut answer = None;
                for one in said {
                    if one.get("id") == message.get("id") {
                        answer = answer.or(Some(one));
                    } else if let Some(method) = one.get("method").and_then(Json::as_str) {
                        seer.asked(true, method, &one, false);
                    }
                }
                answer.ok_or_else(|| "the server did not answer".to_string())
            }),
            Transport::Stdio {
                input,
                lines,
                errors,
                ..
            } => send_line(input, &message)
                .and_then(|()| wait_for(id, input, lines, errors, timeout, seer)),
        }
        .inspect_err(|why| seer.failed(seen, why))?;
        seer.answered(seen, method, &answer);
        match answer.get("error") {
            Some(error) => Err(error
                .get("message")
                .and_then(Json::as_str)
                .map_or_else(|| error.to_string(), str::to_string)),
            None => Ok(answer.get("result").cloned().unwrap_or(Json::Null)),
        }
    }

    /// A notification: nothing is answered.
    fn notify(&mut self, method: &str) -> Result<(), String> {
        let message = json!({ "jsonrpc": "2.0", "method": method });
        self.seer.asked(false, method, &message, false);
        match &mut self.transport {
            Transport::Http {
                agent,
                url,
                headers,
                session,
            } => exchange(agent, url, headers, session, &message.to_string(), None).map(|_| ()),
            Transport::Stdio { input, .. } => send_line(input, &message),
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Transport::Stdio { daemon, .. } = &mut self.transport {
            daemon.kill();
            let _ = daemon.wait();
        }
    }
}

/// Starts the server's command, with its variables, and the threads that read what it says.
fn spawn(
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
) -> Result<Transport, String> {
    let mut cmd = Command::new(program(command));
    cmd.args(args).envs(env);
    let mut daemon = Daemon::start_with_input(cmd, true)
        .map_err(|e| format!("{command} could not be started: {e}"))?;
    let input = daemon
        .take_input()
        .ok_or_else(|| format!("{command} has no input to talk to"))?;
    let (stdout, stderr) = daemon.take_output();
    let (tx, lines) = crossbeam_channel::unbounded();
    if let Some(stdout) = stdout {
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                // a server that writes something else on its output (a banner) is not a message
                if let Ok(message) = serde_json::from_str::<Json>(line.trim()) {
                    if tx.send(message).is_err() {
                        break;
                    }
                }
            }
        });
    }
    let errors = Arc::new(Mutex::new(VecDeque::new()));
    if let Some(stderr) = stderr {
        let kept = errors.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                let Ok(mut kept) = kept.lock() else { break };
                kept.push_back(line);
                while kept.len() > ERROR_LINES {
                    kept.pop_front();
                }
            }
        });
    }
    Ok(Transport::Stdio {
        daemon,
        input,
        lines,
        errors,
    })
}

/// The program to start for `command`: on Windows `npx` and its kind are batch files (`npx.cmd`), which a process is not
/// started from by name alone.
fn program(command: &str) -> String {
    if cfg!(windows) && !command.contains(['/', '\\', '.']) {
        if let Ok(path) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path) {
                for ending in ["exe", "cmd", "bat"] {
                    let found = dir.join(format!("{command}.{ending}"));
                    if found.is_file() {
                        return found.display().to_string();
                    }
                }
            }
        }
    }
    command.to_string()
}

fn send_line(input: &mut ChildStdin, message: &Json) -> Result<(), String> {
    let mut line = message.to_string();
    line.push('\n');
    input
        .write_all(line.as_bytes())
        .and_then(|()| input.flush())
        .map_err(|e| format!("the server stopped taking messages: {e}"))
}

/// Waits for the answer to the request `id`; a request the server makes meanwhile is answered (it is asked nothing
/// QuickAI offers), and a notification is passed over; `seer` is told of both. The answer may be an error of the server's.
fn wait_for(
    id: u64,
    input: &mut ChildStdin,
    lines: &Receiver<Json>,
    errors: &Arc<Mutex<VecDeque<String>>>,
    timeout: Duration,
    seer: &Seer,
) -> Result<Json, String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let message = match lines.recv_timeout(left) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => {
                return Err(format!(
                    "the server did not answer in {} s",
                    timeout.as_secs()
                ))
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(match last_words(errors) {
                    Some(said) => format!("the server stopped: {said}"),
                    None => "the server stopped".to_string(),
                })
            }
        };
        let method = message.get("method").and_then(Json::as_str);
        match (message.get("id"), method) {
            (Some(asked), Some(method)) => {
                // the server asks something: `ping` is answered, anything else is not offered
                let reply = if method == "ping" {
                    json!({ "jsonrpc": "2.0", "id": asked, "result": {} })
                } else if method == "roots/list" {
                    json!({ "jsonrpc": "2.0", "id": asked, "result": { "roots": [] } })
                } else {
                    json!({ "jsonrpc": "2.0", "id": asked, "error": { "code": -32601, "message": "not offered" } })
                };
                let seen = seer.asked(true, method, &message, true);
                seer.answered(seen, method, &reply);
                send_line(input, &reply)?;
            }
            (Some(answered), None) if answered.as_u64() == Some(id) => return Ok(message),
            (None, Some(method)) => {
                seer.asked(true, method, &message, false);
            }
            _ => {}
        }
    }
}

/// The last lines the server said on its error output, joined.
fn last_words(errors: &Arc<Mutex<VecDeque<String>>>) -> Option<String> {
    let kept = errors.lock().ok()?;
    let said: Vec<&str> = kept
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    (!said.is_empty()).then(|| said.join(" · "))
}

/// A tool of a `tools/list` page.
fn tool_of(entry: &Json) -> Option<Tool> {
    Some(Tool {
        name: entry.get("name")?.as_str()?.to_string(),
        description: entry
            .get("description")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string(),
        schema: entry
            .get("inputSchema")
            .cloned()
            .filter(Json::is_object)
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
    })
}

/// Why a file a tool links to is not read, when its server does not offer its files.
const NOT_READ: &str = "the server does not offer its files to be read";

/// What a `tools/call` gave back (`output_with`), with nothing a tool links to read.
pub fn output_of(result: &Json) -> ToolOutput {
    output_with(result, &mut |_| Err(NOT_READ.to_string()))
}

/// What a `tools/call` gave back (C229): its text parts; its pictures and sounds, each with a mark in the text where it
/// was; an embedded resource's text, or its bytes taken by their kind (a picture, a sound, a PDF file, text); a file it
/// links to, read with `read` (the server's `resources/read`) and taken the same way; and the structured content when
/// there is nothing else. What is not passed on is named in the text, with why.
pub fn output_with(
    result: &Json,
    read: &mut dyn FnMut(&str) -> Result<Json, String>,
) -> ToolOutput {
    let mut gathered = Gathered::default();
    let mut links = 0;
    for item in result
        .get("content")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let said = |key: &str| item.get(key).and_then(Json::as_str);
        match said("type") {
            Some("text") => {
                if let Some(text) = said("text") {
                    gathered.text(text);
                }
            }
            Some("image") => {
                gathered.picture(said("data").unwrap_or_default(), said("mimeType"), "")
            }
            Some("audio") => gathered.sound(said("data").unwrap_or_default(), said("mimeType"), ""),
            Some("resource") => {
                if let Some(resource) = item.get("resource") {
                    let name = resource
                        .get("uri")
                        .and_then(Json::as_str)
                        .map(name_of)
                        .unwrap_or_default();
                    take_resource(&mut gathered, resource, &name, false);
                }
            }
            Some("resource_link") => {
                let Some(uri) = said("uri") else { continue };
                let name = said("name")
                    .filter(|n| !n.trim().is_empty())
                    .map_or_else(|| name_of(uri), str::to_string);
                if links >= MOST_LINKS {
                    gathered.text(format!(
                        "[a link to {uri} ({name}), not read: QuickAI reads {MOST_LINKS} files that one tool call links to at most]"
                    ));
                    continue;
                }
                links += 1;
                match read(uri) {
                    Ok(answer) => {
                        let contents: Vec<&Json> = answer
                            .get("contents")
                            .and_then(Json::as_array)
                            .into_iter()
                            .flatten()
                            .collect();
                        if contents.is_empty() {
                            gathered.text(format!(
                                "[a link to {uri} ({name}): the server gave nothing for it]"
                            ));
                        }
                        for content in contents {
                            take_resource(&mut gathered, content, &name, true);
                        }
                    }
                    Err(why) => gathered.text(format!(
                        "[a link to {uri} ({name}), which could not be read: {why}]"
                    )),
                }
            }
            _ => {}
        }
    }
    if gathered.is_empty() {
        if let Some(structured) = result.get("structuredContent") {
            gathered.text(structured.to_string());
        }
    }
    ToolOutput {
        text: gathered.text_with_marks(),
        is_error: result
            .get("isError")
            .and_then(Json::as_bool)
            .unwrap_or(false),
        media: gathered.media,
    }
}

/// A resource (embedded, or read for a link): its text, or its bytes taken by their kind; one with neither is named by
/// its address.
fn take_resource(gathered: &mut Gathered, resource: &Json, name: &str, linked: bool) {
    let said = |key: &str| resource.get(key).and_then(Json::as_str);
    if let Some(text) = said("text") {
        if linked {
            gathered.file_text(name, text, true);
        } else {
            gathered.text(text);
        }
    } else if let Some(blob) = said("blob") {
        gathered.blob(blob, said("mimeType"), name, linked);
    } else if let Some(uri) = said("uri") {
        gathered.text(format!("[{uri}]"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::tool_media::{self, unmark, MediaKind};

    /// A picture of 2 by 2 pixels, as a PNG file.
    fn png() -> Vec<u8> {
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&[0u8; 24]);
        png
    }

    /// The text of what a tool gave, each picture or sound said as `<i>`.
    fn said(out: &ToolOutput) -> String {
        unmark(&out.text, |i| format!("<{i}>"))
    }

    /// What a tool gave besides words was named and dropped; text, failure and structured content are as they were.
    #[test]
    fn what_a_tool_gave_back_is_its_text_and_says_whether_it_failed() {
        let failed =
            json!({ "content": [{ "type": "text", "text": "no such file" }], "isError": true });
        assert!(output_of(&failed).is_error);
        let structured = json!({ "content": [], "structuredContent": { "n": 2 } });
        assert_eq!(output_of(&structured).text, "{\"n\":2}");
    }

    /// I66 (C229): what a tool gives is passed on by its kind: a picture (PNG, JPEG, WebP, GIF), in its content or as an
    /// embedded file, goes on with its bytes as they are; a sound that is WAV or MP3 likewise; an embedded file's text is
    /// the text it was; a picture or sound of another kind, a file of another kind, a picture past 12 MB and the
    /// eleventh picture of a call are named, with why, and not passed on.
    #[test]
    fn p3_i66_pictures_sounds_and_files_a_tool_gives_are_passed_on_by_their_kind() {
        let png = tool_media::base64(&png());
        let wav = tool_media::base64(b"RIFF\x24\x00\x00\x00WAVEfmt ");
        let result = json!({ "content": [
            { "type": "text", "text": "Screenshot, 2x2 pixels" },
            { "type": "image", "data": png, "mimeType": "image/png" },
            { "type": "resource", "resource": { "uri": "file:///notes.md", "mimeType": "text/markdown", "text": "# Notes" } },
            { "type": "resource", "resource": { "uri": "file:///photo.png", "mimeType": "image/png", "blob": png } },
            { "type": "image", "data": png, "mimeType": "image/svg+xml" },
            { "type": "audio", "data": wav, "mimeType": "audio/wav" },
            { "type": "audio", "data": wav, "mimeType": "audio/ogg" },
            { "type": "resource", "resource": { "uri": "file:///big.docx", "mimeType": "application/msword", "blob": "UEsDBA==" } },
            { "type": "image", "data": png },
        ]});
        let out = output_of(&result);
        assert_eq!(
            said(&out),
            "Screenshot, 2x2 pixels\n<0>\n# Notes\n<1>\n\
             [a picture of the kind image/svg+xml, not passed on: QuickAI passes PNG, JPEG, WebP and GIF pictures]\n<2>\n\
             [a sound of the kind audio/ogg, not passed on: QuickAI passes WAV and MP3 sounds]\n\
             [big.docx (application/msword), not passed on: QuickAI passes text, pictures (PNG, JPEG, WebP, GIF), PDF \
             files and sounds (WAV, MP3)]\n<3>"
        );
        assert_eq!(out.media.len(), 4);
        for i in [0, 1, 3] {
            assert_eq!(out.media[i].kind, MediaKind::Picture);
            assert_eq!(out.media[i].mime, "image/png");
            assert_eq!(out.media[i].base64, png, "the bytes as the tool gave them");
            assert!(!out.media[i].made);
        }
        assert_eq!(out.media[1].name, "photo.png");
        assert_eq!(
            (out.media[2].kind, out.media[2].sound_format()),
            (MediaKind::Sound, Some("wav"))
        );
        assert_eq!(out.media[2].base64, wav);

        // a picture past 12 MB, and more than ten pictures in one call
        let big = "A".repeat(13 * 1024 * 1024 / 3 * 4);
        let mut many = vec![json!({ "type": "image", "data": big, "mimeType": "image/jpeg" })];
        many.extend(
            (0..11).map(|_| json!({ "type": "image", "data": png, "mimeType": "image/jpg" })),
        );
        let out = output_of(&json!({ "content": many }));
        assert_eq!(out.media.len(), 10);
        assert!(out.media.iter().all(|m| m.mime == "image/jpeg"));
        let text = said(&out);
        assert!(
            text.starts_with(
                "[a picture of 13.0 MB, not passed on: a picture may be 12 MB at most]\n<0>"
            ),
            "{text}"
        );
        assert!(
            text.ends_with("<9>\n[a picture, not passed on: QuickAI passes 10 pictures and sounds of one tool call at most]"),
            "{text}"
        );
        // data that is not base64 is not a picture
        let out = output_of(
            &json!({ "content": [{ "type": "image", "data": "not base64!", "mimeType": "image/png" }] }),
        );
        assert_eq!(
            said(&out),
            "[a picture, not passed on: its data is not base64]"
        );
        assert!(out.media.is_empty());
    }

    /// I68 (C229): a file a tool links to is read from the server that gave the link (`resources/read`) and taken by its
    /// kind: text under its name, a picture as a picture. A link that cannot be read, or one past the fifth of a call, is
    /// named with why; a server that does not offer its files is not asked.
    #[test]
    fn p3_i68_a_file_a_tool_links_to_is_read_from_its_server_and_taken_by_its_kind() {
        let png = tool_media::base64(&png());
        let mut asked = Vec::new();
        let mut read = |uri: &str| {
            asked.push(uri.to_string());
            match uri {
                "file:///report.txt" => Ok(json!({ "contents": [
                    { "uri": uri, "mimeType": "text/plain", "text": "Q3 revenue: 42" } ] })),
                "file:///chart.png" => Ok(json!({ "contents": [
                    { "uri": uri, "mimeType": "image/png", "blob": png } ] })),
                _ => Err("no such resource".to_string()),
            }
        };
        let mut content = vec![
            json!({ "type": "text", "text": "Made two files." }),
            json!({ "type": "resource_link", "uri": "file:///report.txt", "name": "report.txt" }),
            json!({ "type": "resource_link", "uri": "file:///chart.png", "name": "chart.png" }),
            json!({ "type": "resource_link", "uri": "file:///gone.pdf" }),
        ];
        content.extend(
            (0..3).map(
                |i| json!({ "type": "resource_link", "uri": format!("file:///more-{i}.txt") }),
            ),
        );
        let out = output_with(&json!({ "content": content }), &mut read);
        assert_eq!(
            said(&out),
            "Made two files.\n[report.txt, a file the tool linked to. Its text follows.]\nQ3 revenue: 42\n<0>\n\
             [a link to file:///gone.pdf (gone.pdf), which could not be read: no such resource]\n\
             [a link to file:///more-0.txt (more-0.txt), which could not be read: no such resource]\n\
             [a link to file:///more-1.txt (more-1.txt), which could not be read: no such resource]\n\
             [a link to file:///more-2.txt (more-2.txt), not read: QuickAI reads 5 files that one tool call links to at \
             most]"
        );
        assert_eq!(asked.len(), 5, "{asked:?}");
        assert_eq!(out.media.len(), 1);
        assert_eq!(
            (out.media[0].name.as_str(), out.media[0].base64.as_str()),
            ("chart.png", png.as_str())
        );
        // a server that does not offer its files: the link is named, and why
        let out = output_of(
            &json!({ "content": [{ "type": "resource_link", "uri": "file:///big.docx", "name": "big.docx" }] }),
        );
        assert_eq!(
            out.text,
            "[a link to file:///big.docx (big.docx), which could not be read: the server does not offer its files to be read]"
        );
    }

    #[test]
    fn a_tool_without_a_schema_takes_an_empty_object() {
        let tool = tool_of(&json!({ "name": "now" })).unwrap();
        assert_eq!(tool.schema, json!({ "type": "object", "properties": {} }));
        assert!(tool_of(&json!({ "description": "no name" })).is_none());
    }

    /// I48 (C204): a server that is a command (here a little program in Python that speaks the protocol on its input and
    /// output) is started, asked for its tools and called.
    #[cfg(unix)]
    #[test]
    fn p3_i48_a_command_server_is_started_asked_for_its_tools_and_called() {
        let dir = std::env::temp_dir().join(format!("quickai-mcp-client-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("server.py");
        std::fs::write(
            &script,
            r#"import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    if m["method"] == "initialize":
        r = {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "t"}}
    elif m["method"] == "tools/list":
        r = {"tools": [{"name": "echo", "description": "Says it back", "inputSchema": {"type": "object"}}]}
    elif m["method"] == "tools/call":
        r = {"content": [{"type": "text", "text": "you said " + m["params"]["arguments"].get("words", "")}]}
    else:
        r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#,
        )
        .unwrap();
        let python = ["python3", "python"]
            .into_iter()
            .find(|p| Command::new(p).arg("--version").output().is_ok());
        let Some(python) = python else {
            return; // no Python on this computer: nothing to start the server with
        };
        let server = Server {
            name: "echo".into(),
            reach: Reach::Command {
                command: python.into(),
                args: vec![script.display().to_string()],
                env: BTreeMap::new(),
            },
            disabled: false,
        };
        let mut client = Client::start(&server).unwrap();
        let tools = client.tools().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "echo");
        assert_eq!(tools[0].description, "Says it back");
        let said = client.call("echo", &json!({ "words": "hello" })).unwrap();
        assert_eq!(said.text, "you said hello");
        drop(client);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_command_that_is_not_there_says_so() {
        let server = Server {
            name: "gone".into(),
            reach: Reach::Command {
                command: "quickai-no-such-program".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            disabled: false,
        };
        let why = Client::start(&server).err().unwrap();
        assert!(why.contains("could not be started"), "{why}");
    }

    /// A watch that writes down what it is told, one line a message, and whether it wants to be told.
    fn written(on: Arc<std::sync::atomic::AtomicBool>) -> (Watch, Arc<Mutex<Vec<String>>>) {
        use crate::events::TrafficEvent;
        let lines: Arc<Mutex<Vec<String>>> = Arc::default();
        let kept = lines.clone();
        let watch = Watch {
            wants: Arc::new(move || on.load(std::sync::atomic::Ordering::Relaxed)),
            tell: Arc::new(move |event| {
                let line = match event {
                    TrafficEvent::McpAsked {
                        server,
                        from_server,
                        method,
                        answer_comes,
                        whole,
                        ..
                    } => format!(
                        "{} {server} {method}{}{}",
                        if from_server { "<-" } else { "->" },
                        if answer_comes { "?" } else { "" },
                        if whole.is_some() { "" } else { " (no message)" },
                    ),
                    TrafficEvent::McpAnswered { words, .. } => match words {
                        Ok(words) => format!("   {words}"),
                        Err(why) => format!("   error: {why}"),
                    },
                    other => panic!("{other:?}"),
                };
                kept.lock().unwrap().push(line);
            }),
        };
        (watch, lines)
    }

    /// I99 (C245): every message between QuickAI and a server is told, in the order it was said: the hello with what the
    /// server can do, its tools, a tool that runs, and what the server asks or says on its own; nothing while it is not
    /// wanted; and a server that does not start says why.
    #[cfg(unix)]
    #[test]
    fn p3_i99_every_message_between_quickai_and_a_server_is_told() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let Some(python) = ["python3", "python"]
            .into_iter()
            .find(|p| Command::new(p).arg("--version").output().is_ok())
        else {
            return; // no Python on this computer: nothing to start the server with
        };
        let dir = crate::testkit::scratch("i99");
        let script = dir.join("server.py");
        std::fs::write(
            &script,
            r#"import json, sys
def say(m): print(json.dumps({"jsonrpc": "2.0", **m}), flush=True)
for line in sys.stdin:
    m = json.loads(line)
    if m.get("method") == "initialize":
        say({"id": m["id"], "result": {"capabilities": {"tools": {}, "logging": {}}, "serverInfo": {"name": "t", "version": "3"}}})
    elif m.get("method") == "tools/list":
        say({"id": "s1", "method": "roots/list"})
        assert json.loads(sys.stdin.readline())["result"] == {"roots": []}
        say({"id": m["id"], "result": {"tools": [{"name": "echo"}]}})
    elif m.get("method") == "tools/call" and m["params"]["name"] == "echo":
        say({"method": "notifications/message", "params": {"level": "info", "data": "working on it"}})
        say({"id": m["id"], "result": {"content": [{"type": "text", "text": "done"}]}})
    elif m.get("method") == "tools/call":
        say({"id": m["id"], "error": {"code": -32602, "message": "no such tool"}})
"#,
        )
        .unwrap();
        let server = |command: &str| Server {
            name: "files".into(),
            reach: Reach::Command {
                command: command.into(),
                args: vec![script.display().to_string()],
                env: BTreeMap::new(),
            },
            disabled: false,
        };
        let on = Arc::new(AtomicBool::new(true));
        let (watch, lines) = written(on.clone());
        let take = || std::mem::take(&mut *lines.lock().unwrap());
        let mut client = Client::start_watched(&server(python), Some(watch.clone())).unwrap();
        client.tools().unwrap();
        assert_eq!(
            take(),
            [
                "-> files initialize?",
                "   t 3. It offers: logging, tools.",
                "-> files notifications/initialized",
                "-> files tools/list?",
                "<- files roots/list?",
                "   None are named.",
                "   1 tool: echo",
            ]
        );
        client.call("echo", &json!({})).unwrap();
        assert_eq!(client.call("nope", &json!({})).unwrap_err(), "no such tool");
        assert_eq!(
            take(),
            [
                "-> files tools/call?",
                "<- files notifications/message",
                "   done",
                "-> files tools/call?",
                "   error: no such tool",
            ]
        );
        on.store(false, Ordering::Relaxed);
        client.call("echo", &json!({})).unwrap();
        assert!(take().is_empty(), "told while it was not wanted");

        on.store(true, Ordering::Relaxed);
        let why = Client::start_watched(&server("/nowhere/server"), Some(watch))
            .err()
            .unwrap();
        assert_eq!(
            take(),
            [
                "-> files start? (no message)".to_string(),
                format!("   error: {why}")
            ]
        );
    }

    /// The same for a server at an address, whose answer comes in a stream after what it says on its own.
    #[test]
    fn p3_i99b_the_messages_of_a_server_at_an_address_are_told_too_and_its_key_is_not() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp?key=s3cret", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let answer = |kind: &str, body: &str| {
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                )
            };
            for answer in [
                answer("application/json", r#"{"jsonrpc":"2.0","id":1,"result":{"capabilities":{"tools":{}}}}"#),
                "HTTP/1.1 202 Accepted\r\nconnection: close\r\ncontent-length: 0\r\n\r\n".to_string(),
                answer(
                    "text/event-stream",
                    "data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{\"message\":\"half\"}}\n\n\
                     data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[]}}\n\n",
                ),
            ] {
                let Ok((stream, _)) = listener.accept() else { return };
                let mut reader = BufReader::new(stream);
                let (mut length, mut line) = (0, String::new());
                while reader.read_line(&mut line).is_ok_and(|n| n > 0) && line != "\r\n" {
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap_or(0);
                    }
                    line.clear();
                }
                let _ = reader.read_exact(&mut vec![0; length]);
                let _ = reader.get_mut().write_all(answer.as_bytes());
            }
        });
        let (mut watch, lines) = written(Arc::new(std::sync::atomic::AtomicBool::new(true)));
        let shown: Arc<Mutex<String>> = Arc::default();
        let (tell, all) = (watch.tell.clone(), shown.clone());
        watch.tell = Arc::new(move |event| {
            all.lock().unwrap().push_str(&format!("{event:?}"));
            tell(event);
        });
        let server = Server {
            name: "wiki".into(),
            reach: Reach::Url {
                url,
                headers: BTreeMap::from([(
                    "authorization".to_string(),
                    "Bearer s3cret".to_string(),
                )]),
            },
            disabled: false,
        };
        Client::start_watched(&server, Some(watch))
            .unwrap()
            .tools()
            .unwrap();
        assert_eq!(
            *lines.lock().unwrap(),
            [
                "-> wiki initialize?",
                "   It offers: tools.",
                "-> wiki notifications/initialized",
                "-> wiki tools/list?",
                "<- wiki notifications/progress",
                "   No tools.",
            ]
        );
        assert!(!shown.lock().unwrap().contains("s3cret"), "a key is shown");
    }
}
