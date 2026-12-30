//! What the background threads tell the UI: log lines, state changes and proxied traffic. They
//! travel over one channel, drained once per frame by `ServerManager::poll`. Kept apart from both
//! the server manager and the proxy so neither has to import the other.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use quickai_core::decode::CallPart;

static NEXT_TRAFFIC_ID: AtomicU64 = AtomicU64::new(1);

/// The id of the next exchange of the Live traffic tab: one count for the proxies and the MCP servers, whose exchanges
/// are in one list.
pub fn next_traffic_id() -> u64 {
    NEXT_TRAFFIC_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ServerState {
    Idle,
    Starting,
    Running,
    Stopping,
    Crashed,
}

impl ServerState {
    pub fn label(&self) -> &'static str {
        match self {
            ServerState::Idle => "Stopped",
            ServerState::Starting => "Starting",
            ServerState::Running => "Running",
            ServerState::Stopping => "Stopping",
            ServerState::Crashed => "Crashed",
        }
    }
}

pub enum Event {
    Log(String),
    StateChanged(ServerState),
    /// The model the engine has loaded changed (`None`: nothing is loaded).
    Model(Option<String>),
    /// The run is using an engine that was already running (`true`), which QuickAI did not start and
    /// whose environment is not its own.
    Attached(bool),
    Traffic(TrafficEvent),
}

/// One update about traffic passing through the proxy, for the GUI's Live traffic
/// window. `id` correlates a request with its (possibly streamed) response.
#[derive(Clone, Debug)]
pub enum TrafficEvent {
    /// `session` says which conversation this is part of: for a chat, the
    /// client's address (not its port) and how the conversation began (the
    /// instructions and the person's first words, which every turn of it
    /// carries), so its turns are one session whatever connection each
    /// comes on (QuickAI's own chat opens one a turn; a browser may use
    /// several); for anything else, its connection (`ip:port`). Two
    /// conversations that began with the same words from one computer are
    /// one session.
    Request {
        id: u64,
        session: String,
        method: String,
        path: String,
        prompt: Option<String>,
        /// Best-effort description of any non-text parts of that same
        /// message — an attached image, PDF, etc. — so a client that sends
        /// a document alongside its text still shows up as more than a
        /// blank prompt in the Live traffic window. Empty when the message had
        /// no such parts, or wasn't in a shape this recognises.
        attachments: Vec<String>,
        /// What there is besides the words of the last message.
        more: RequestMore,
    },
    /// The model asks for tools: the calls, or parts of them as they are written.
    ResponseCalls {
        id: u64,
        calls: Vec<CallPart>,
    },
    ResponseDelta {
        id: u64,
        text: String,
    },
    ResponseDone {
        id: u64,
        full_text: Option<String>,
        /// The reply as it came, for an API whose messages are shown as they are.
        whole: Option<String>,
    },
    ResponseError {
        id: u64,
        message: String,
    },
    /// A message between QuickAI and an MCP server (`mcp_watch`), which no proxy sees.
    McpAsked {
        id: u64,
        server: String,
        /// The server sent it, not QuickAI.
        from_server: bool,
        method: String,
        /// What it is, in words.
        words: String,
        /// The message as it was sent, on lines.
        whole: Option<String>,
        /// An answer is to come (a notification has none).
        answer_comes: bool,
        at: Instant,
    },
    /// Its answer, or why there is none.
    McpAnswered {
        id: u64,
        words: Result<String, String>,
        whole: Option<String>,
        at: Instant,
    },
}

/// What a request says besides the words of its last message.
#[derive(Clone, Debug, Default)]
pub struct RequestMore {
    /// The words are what a tool gave back, not what the person said.
    pub from_tool: bool,
    /// The tools the model is offered: their names, and the list as it was sent.
    pub tools: Option<(Vec<String>, String)>,
    /// The request as it was sent, for an API whose messages are shown as they are.
    pub whole: Option<String>,
}
