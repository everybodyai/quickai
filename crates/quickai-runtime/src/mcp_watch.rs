//! What QuickAI and an MCP server say to each other, for the Live traffic tab (C245). These messages never pass the
//! proxy, which sits in front of the engine: they go over the server's input and output, or to its address. The client
//! (`mcp_client`) hands each one here as it is sent and as it comes, and nothing it does depends on it.

use std::sync::Arc;
use std::time::Instant;

use serde_json::Value as Json;

use crate::events::{next_traffic_id, TrafficEvent};

/// Who is told of the messages, and whether they want to know now: while they do not, nothing is made of a message.
#[derive(Clone)]
pub struct Watch {
    pub wants: Arc<dyn Fn() -> bool + Send + Sync>,
    pub tell: Arc<dyn Fn(TrafficEvent) + Send + Sync>,
}

/// The most of one message that is kept to be shown, in characters.
const MOST_SHOWN: usize = 64 * 1024;
/// A text without a space that is longer than this, and in base64's letters, is a file and not words.
const MOST_PACKED: usize = 1000;
/// How much of what a tool gave back is said outside the whole message.
const MOST_WORDS: usize = 4000;

/// The messages of one server, told to `watch` under its name; with no watch, nothing is made of them.
pub struct Seer {
    server: String,
    watch: Option<Watch>,
}

impl Seer {
    pub fn new(server: &str, watch: Option<Watch>) -> Seer {
        Seer {
            server: server.to_string(),
            watch,
        }
    }

    fn watching(&self) -> Option<&Watch> {
        self.watch.as_ref().filter(|w| (w.wants)())
    }

    /// A message was sent (`from_server`: came): the id its answer is told with. `message` is `Null` for something that
    /// is not a message (the start of the server's program).
    pub fn asked(
        &self,
        from_server: bool,
        method: &str,
        message: &Json,
        answer_comes: bool,
    ) -> u64 {
        let Some(watch) = self.watching() else {
            return 0;
        };
        let id = next_traffic_id();
        (watch.tell)(TrafficEvent::McpAsked {
            id,
            server: self.server.clone(),
            from_server,
            method: method.to_string(),
            words: words_asked(
                from_server,
                method,
                message.get("params").unwrap_or(&Json::Null),
            ),
            whole: (!message.is_null()).then(|| whole(message)),
            answer_comes,
            at: Instant::now(),
        });
        id
    }

    /// The answer to it.
    pub fn answered(&self, id: u64, method: &str, message: &Json) {
        if let Some(watch) = self.watching() {
            (watch.tell)(TrafficEvent::McpAnswered {
                id,
                words: match message.get("error") {
                    Some(error) => Err(error
                        .get("message")
                        .and_then(Json::as_str)
                        .map_or_else(|| error.to_string(), str::to_string)),
                    None => Ok(words_answered(
                        method,
                        message.get("result").unwrap_or(&Json::Null),
                    )),
                },
                whole: Some(whole(message)),
                at: Instant::now(),
            });
        }
    }

    /// No answer came, and why.
    pub fn failed(&self, id: u64, why: &str) {
        if let Some(watch) = self.watching() {
            (watch.tell)(TrafficEvent::McpAnswered {
                id,
                words: Err(why.to_string()),
                whole: None,
                at: Instant::now(),
            });
        }
    }
}

/// A message as it is shown: on lines, a file inside it (a picture in base64) as its size, and cut where it is very long.
pub fn whole(message: &Json) -> String {
    let mut message = message.clone();
    leave_out_files(&mut message);
    let text = serde_json::to_string_pretty(&message).unwrap_or_default();
    cut(&text, MOST_SHOWN)
}

fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        None => text.to_string(),
        Some((at, _)) => format!(
            "{}\n\u{2026} ({} more characters, not shown)",
            &text[..at],
            text[at..].chars().count()
        ),
    }
}

fn leave_out_files(value: &mut Json) {
    match value {
        Json::String(text) => {
            let packed = |c: char| c.is_ascii_alphanumeric() || "+/=_-".contains(c);
            let data_url = text.starts_with("data:") && text.contains(";base64,");
            if text.len() > MOST_PACKED && (data_url || text.chars().all(packed)) {
                let bytes = text.len() as u64 * 3 / 4;
                *text = format!(
                    "(a file of {}, not shown)",
                    crate::hardware::format_bytes(bytes)
                );
            }
        }
        Json::Array(items) => items.iter_mut().for_each(leave_out_files),
        Json::Object(map) => map.values_mut().for_each(leave_out_files),
        _ => {}
    }
}

fn text_at<'a>(value: &'a Json, pointer: &str) -> &'a str {
    value
        .pointer(pointer)
        .and_then(Json::as_str)
        .unwrap_or_default()
}

/// What a request or a notification is, in words.
fn words_asked(from_server: bool, method: &str, params: &Json) -> String {
    match (from_server, method) {
        (false, "start") => "Starts the server.".to_string(),
        (false, "initialize") => "Says hello, and asks what the server can do.".to_string(),
        (false, "notifications/initialized") => "Says that it is ready.".to_string(),
        (false, "tools/list") => "Asks which tools the server has.".to_string(),
        (false, "tools/call") => format!("Runs the tool {}.", text_at(params, "/name")),
        (false, "resources/read") => format!("Asks for the file {}.", text_at(params, "/uri")),
        (true, "ping") => "Asks whether QuickAI is there.".to_string(),
        (true, "roots/list") => "Asks which folders it may work in.".to_string(),
        (true, "sampling/createMessage") => "Asks QuickAI's model for a text.".to_string(),
        (true, "elicitation/create") => "Asks the person something.".to_string(),
        (true, "notifications/tools/list_changed") => {
            "Says that its tools have changed.".to_string()
        }
        (true, "notifications/message") => match params.get("data") {
            Some(Json::String(said)) => cut(said, MOST_WORDS),
            Some(said) => cut(&said.to_string(), MOST_WORDS),
            None => "A line for the log.".to_string(),
        },
        (true, "notifications/progress") => match text_at(params, "/message") {
            "" => "Says how far it is.".to_string(),
            said => cut(said, MOST_WORDS),
        },
        _ => String::new(),
    }
}

/// What an answer says, in words.
fn words_answered(method: &str, result: &Json) -> String {
    match method {
        "initialize" => {
            let name = text_at(result, "/serverInfo/name");
            let version = text_at(result, "/serverInfo/version");
            let who = [name, version]
                .into_iter()
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let able: Vec<&str> = result
                .get("capabilities")
                .and_then(Json::as_object)
                .map(|c| c.keys().map(String::as_str).collect())
                .unwrap_or_default();
            let offers = if able.is_empty() {
                "It names nothing it can do.".to_string()
            } else {
                format!("It offers: {}.", able.join(", "))
            };
            if who.is_empty() {
                offers
            } else {
                format!("{who}. {offers}")
            }
        }
        "tools/list" => {
            let names: Vec<&str> = result
                .get("tools")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .map(|t| text_at(t, "/name"))
                .collect();
            match names.len() {
                0 => "No tools.".to_string(),
                1 => format!("1 tool: {}", names[0]),
                n => format!("{n} tools: {}", names.join(", ")),
            }
        }
        "tools/call" => {
            let parts: Vec<String> = result
                .get("content")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .map(|part| match text_at(part, "/type") {
                    "text" => text_at(part, "/text").to_string(),
                    other => format!("({other})"),
                })
                .collect();
            let said = cut(&parts.join("\n"), MOST_WORDS);
            let failed = result.get("isError").and_then(Json::as_bool) == Some(true);
            match (failed, said.is_empty()) {
                (true, true) => "The tool says that it failed.".to_string(),
                (true, false) => format!("The tool says that it failed: {said}"),
                (false, true) => "It gave no text.".to_string(),
                (false, false) => said,
            }
        }
        "resources/read" => "The file.".to_string(),
        "ping" => "It is.".to_string(),
        "roots/list" => "None are named.".to_string(),
        _ => "Answered.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_message_is_shown_whole_but_for_the_files_in_it_and_what_is_very_long() {
        let picture = "iVBOR".repeat(1000);
        let shown = whole(&json!({
            "content": [{"type": "image", "data": picture}, {"url": format!("data:image/png;base64,{picture}")}],
            "words": "many words ".repeat(300),
        }));
        assert!(!shown.contains("iVBORiVBOR"), "{shown}");
        assert_eq!(
            shown.matches("(a file of 3.7 KB, not shown)").count(),
            2,
            "{shown}"
        );
        assert!(
            shown.contains(&"many words ".repeat(300)),
            "words are not a file"
        );
        let long = whole(&json!("é ".repeat(MOST_SHOWN)));
        assert!(long.ends_with("more characters, not shown)"));
        assert!(long.chars().count() < MOST_SHOWN + 60);
    }

    #[test]
    fn the_answers_say_what_a_server_can_do_and_what_a_tool_gave() {
        assert_eq!(
            words_answered(
                "initialize",
                &json!({
                "capabilities": {"tools": {}, "resources": {}}, "serverInfo": {"name": "files", "version": "1.2"}})
            ),
            "files 1.2. It offers: resources, tools."
        );
        assert_eq!(
            words_answered("initialize", &json!({})),
            "It names nothing it can do."
        );
        assert_eq!(
            words_answered(
                "tools/list",
                &json!({"tools": [{"name": "read"}, {"name": "write"}]})
            ),
            "2 tools: read, write"
        );
        assert_eq!(
            words_answered(
                "tools/call",
                &json!({"content": [{"type": "text", "text": "HI"}, {"type": "image"}]})
            ),
            "HI\n(image)"
        );
        assert_eq!(
            words_answered(
                "tools/call",
                &json!({"isError": true, "content": [{"type": "text", "text": "no such file"}]})
            ),
            "The tool says that it failed: no such file"
        );
    }
}
