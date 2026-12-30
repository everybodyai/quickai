//! The tools of QuickAI's own chat (C204; MCP had worked with
//! llama.cpp only, in its chat page): the person's MCP servers run by QuickAI itself on this computer
//! (`quickai_runtime::mcp_client`), so that the chat offers their tools with every engine that chats (llama.cpp, Ollama)
//! and with a model on another computer. Each server has a thread of its own: it is started when the chat or the page of
//! the MCP servers first needs it, says its tools, and calls them. A tool runs when the person allows it, once or always,
//! and never by itself until they said always; what it gave back goes to the model, which answers with it.
//!
//! The list is the one llama.cpp's field keeps (`settings::MCP_SERVERS_KEY`), so llama.cpp's own chat page has the same
//! servers; what the person said of each tool is kept in the settings (`settings::TOOL_PERMISSIONS_KEY`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use quickai_core::mcp::{self, Server};
use quickai_runtime::events::TrafficEvent;
use quickai_runtime::mcp_client::{Client, Tool, ToolOutput};
use quickai_runtime::mcp_watch::Watch;
use serde_json::{json, Value as Json};

use super::chat::{CallState, Fate, ToolCall, Turn};
use super::icons::{self, Icon};
use super::theme::{self, Role};
use super::App;
use quickai_runtime::tool_media::MediaKind;

/// The limits of replies in a row that may use tools the person can choose (Settings › MCP servers), besides none.
const TOOL_ROUND_CHOICES: [u32; 4] = [10, 20, 50, 100];
/// The limits of replies in a row whose tool calls all failed the person can choose (C225); there is no "no limit".
const TOOL_FAILURE_CHOICES: [u32; 5] = [1, 2, 3, 5, 10];
/// How many of the newest tool calls may have their pictures and sounds sent, as the person can choose (C229).
const TOOL_MEDIA_CHOICES: [usize; 4] = [1, 2, 3, 5];
/// The longest description of a tool the model is given.
const MOST_DESCRIPTION: usize = 1024;

/// What a server is doing.
#[derive(Clone, Debug)]
pub enum ServerStatus {
    Starting,
    Ready(Vec<Tool>),
    Failed(String),
}

/// What the person said of a tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// QuickAI asks each time the model wants it.
    Ask,
    /// It runs without asking.
    Always,
    /// The model is not offered it.
    Off,
}

impl Permission {
    fn word(self) -> Option<&'static str> {
        match self {
            Permission::Ask => None,
            Permission::Always => Some("always"),
            Permission::Off => Some("off"),
        }
    }
}

enum Command {
    Call {
        ticket: u64,
        tool: String,
        arguments: Json,
    },
}

enum Event {
    Status {
        server: String,
        status: ServerStatus,
    },
    Result {
        ticket: u64,
        result: Result<ToolOutput, String>,
    },
    /// What was said between QuickAI and a server, for the Live traffic tab.
    Said { server: String, said: TrafficEvent },
}

/// What a server said when it started (what it can do, which tools it has), kept while it runs: it says it once, often
/// before the Live traffic tab is looked at, and the tab is emptied at each Start of the engine.
#[derive(Default)]
struct Hello {
    said: Vec<TrafficEvent>,
    /// How many of them the tab has.
    shown: usize,
}

/// A server's thread, as the window holds it: dropping it ends the thread, and the server's program with it.
struct Worker {
    server: Server,
    commands: Sender<Command>,
}

/// The servers QuickAI runs, what each is doing, and the calls on their way.
#[derive(Default)]
pub struct Tools {
    workers: BTreeMap<String, Worker>,
    channel: Option<(Sender<Event>, Receiver<Event>)>,
    pub status: BTreeMap<String, ServerStatus>,
    hello: BTreeMap<String, Hello>,
    /// The Live traffic tab is on: what is said once a server has started is told too.
    live: Arc<AtomicBool>,
    next_ticket: u64,
    /// Started (by the chat or the page of the servers): from then on a change of the list is followed.
    pub started: bool,
}

impl Tools {
    /// Runs the servers of `servers` that are on and not running yet (or changed), and ends those no longer there.
    fn sync(&mut self, servers: &[Server], ctx: &egui::Context) {
        let events = self
            .channel
            .get_or_insert_with(crossbeam_channel::unbounded)
            .0
            .clone();
        let wanted: BTreeMap<String, Server> = servers
            .iter()
            .filter(|s| !s.disabled)
            .map(|s| (s.name.clone(), s.clone()))
            .collect();
        self.workers
            .retain(|name, worker| wanted.get(name) == Some(&worker.server));
        let running: Vec<String> = self.workers.keys().cloned().collect();
        self.status.retain(|name, _| running.contains(name));
        self.hello.retain(|name, _| running.contains(name));
        for (name, server) in wanted {
            if self.workers.contains_key(&name) {
                continue;
            }
            let wake: Arc<dyn Fn() + Send + Sync> = {
                let ctx = ctx.clone();
                Arc::new(move || ctx.request_repaint())
            };
            self.status.insert(name.clone(), ServerStatus::Starting);
            self.hello.insert(name.clone(), Hello::default());
            let worker = spawn_worker(server, events.clone(), wake, self.live.clone());
            self.workers.insert(name, worker);
        }
        self.started = true;
    }

    /// Asks `server` to run `tool`: the ticket its result comes back with, or `None` when the server is not running.
    fn call(&mut self, server: &str, tool: &str, arguments: Json) -> Option<u64> {
        let worker = self.workers.get(server)?;
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        worker
            .commands
            .send(Command::Call {
                ticket,
                tool: tool.to_string(),
                arguments,
            })
            .ok()?;
        Some(ticket)
    }

    /// What the servers said since the last frame: their state is kept, the results of the calls come back, and, with
    /// the Live traffic tab on (`live`), what it is to show, in the order it was said.
    #[allow(clippy::type_complexity)]
    fn poll(&mut self, live: bool) -> (Vec<(u64, Result<ToolOutput, String>)>, Vec<TrafficEvent>) {
        self.live.store(live, Ordering::Relaxed);
        let Some((_, events)) = &self.channel else {
            return (Vec::new(), Vec::new());
        };
        let mut results = Vec::new();
        let mut said_since = Vec::new();
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Status { server, status } => {
                    // a server taken out of the list meanwhile is not put back
                    if self.workers.contains_key(&server) {
                        self.status.insert(server, status);
                    }
                }
                Event::Result { ticket, result } => results.push((ticket, result)),
                Event::Said { server, said } => {
                    let starting = matches!(self.status.get(&server), Some(ServerStatus::Starting));
                    match self.hello.get_mut(&server) {
                        Some(hello) if starting => hello.said.push(said),
                        _ => said_since.push(said),
                    }
                }
            }
        }
        if !live {
            return (results, Vec::new());
        }
        let mut show = Vec::new();
        for hello in self.hello.values_mut() {
            show.extend(hello.said[hello.shown..].iter().cloned());
            hello.shown = hello.said.len();
        }
        show.append(&mut said_since);
        (results, show)
    }

    /// The Live traffic tab was emptied for a new run: what the servers that go on running said when they started is
    /// shown in it again.
    pub(super) fn say_hello_again(&mut self) {
        for hello in self.hello.values_mut() {
            hello.shown = 0;
        }
    }

    /// Whether a server is still starting.
    fn any_starting(&self) -> bool {
        self.status
            .values()
            .any(|s| matches!(s, ServerStatus::Starting))
    }
}

/// The thread of `server`: it starts it, says its tools (or why it has none), and runs the calls it is given until the
/// window lets go of it.
fn spawn_worker(
    server: Server,
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    live: Arc<AtomicBool>,
) -> Worker {
    let (commands, received) = crossbeam_channel::unbounded::<Command>();
    let given = server.clone();
    std::thread::spawn(move || {
        let tell = |event: Event| {
            let _ = events.send(event);
            wake();
        };
        let name = given.name.clone();
        // what is said while it starts is always told (the window keeps it), and the rest while the Live tab is on
        let starting = Arc::new(AtomicBool::new(true));
        let watch = Watch {
            wants: {
                let starting = starting.clone();
                Arc::new(move || starting.load(Ordering::Relaxed) || live.load(Ordering::Relaxed))
            },
            tell: {
                let (events, wake, server) = (events.clone(), wake.clone(), name.clone());
                Arc::new(move |said| {
                    let server = server.clone();
                    let _ = events.send(Event::Said { server, said });
                    wake();
                })
            },
        };
        let started = Client::start_watched(&given, Some(watch)).and_then(|mut client| {
            let tools = client.tools()?;
            Ok((client, tools))
        });
        starting.store(false, Ordering::Relaxed);
        let (mut client, why) = match started {
            Ok((client, tools)) => {
                tell(Event::Status {
                    server: name.clone(),
                    status: ServerStatus::Ready(tools),
                });
                (Some(client), String::new())
            }
            Err(why) => {
                tell(Event::Status {
                    server: name.clone(),
                    status: ServerStatus::Failed(why.clone()),
                });
                (None, why)
            }
        };
        for command in received {
            match command {
                Command::Call {
                    ticket,
                    tool,
                    arguments,
                } => {
                    let result = match client.as_mut() {
                        Some(client) => client.call(&tool, &arguments),
                        None => Err(format!("{name} did not start: {why}")),
                    };
                    tell(Event::Result { ticket, result });
                }
            }
        }
        // the window let go of the server: dropping the client ends its program
        drop(client.take());
    });
    Worker { server, commands }
}

/// The name a model knows a tool by: the server's and the tool's, in the letters a function's name may have.
fn tool_name(server: &str, tool: &str) -> String {
    let joined = format!("{}_{tool}", mcp::tool_prefix(server));
    joined
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect()
}

/// `text` cut to `most` characters, with an ellipsis when it was longer.
fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let mut kept: String = text.chars().take(most).collect();
    kept.push('…');
    kept
}

/// The count in the corner of the Tools button: the servers that are on, and whether one of them did not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Badge {
    pub count: usize,
    pub failed: bool,
}

/// Draws `badge` over the bottom right of `button`, a small round of the accent (of a warning when a server did not
/// start) with the number in it, ringed in the box's colour so that it stands off the wrench under it.
fn paint_badge(ui: &egui::Ui, button: egui::Rect, badge: &Badge) {
    let p = theme::palette();
    let (fill, ink) = if badge.failed {
        (p.warn, p.page)
    } else {
        (p.accent, p.on_accent)
    };
    let text = if badge.count > 9 {
        "9+".to_string()
    } else {
        badge.count.to_string()
    };
    let font = egui::FontId::new(9.5, theme::semibold(ui));
    let galley = ui.painter().layout_no_wrap(text, font, ink);
    let high = 13.0;
    let size = egui::vec2((galley.size().x + 6.0).max(high), high);
    let rect = egui::Rect::from_center_size(
        egui::pos2(
            button.right() - size.x / 2.0,
            button.bottom() - size.y / 2.0,
        ),
        size,
    );
    let painter = ui.painter();
    painter.rect(
        rect,
        high / 2.0,
        fill,
        egui::Stroke::new(1.5, p.well),
        egui::StrokeKind::Outside,
    );
    painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
}

impl App {
    /// The person's MCP servers, as text, whatever the engine: what llama.cpp's field keeps.
    pub(super) fn mcp_text(&self) -> String {
        if self.engine == crate::settings::DEFAULT_ENGINE {
            self.values
                .text("mcp_servers")
                .unwrap_or_default()
                .to_string()
        } else {
            self.stored.mcp_servers_text()
        }
    }

    /// The servers of the list (none when its text cannot be read).
    pub(super) fn mcp_list(&self) -> Vec<Server> {
        mcp::parse(&self.mcp_text()).unwrap_or_default()
    }

    /// Keeps a new list, and runs what it says when the servers run already.
    pub(super) fn set_mcp_text(&mut self, text: String, ctx: &egui::Context) {
        if self.engine == crate::settings::DEFAULT_ENGINE {
            self.values.set("mcp_servers", text);
            self.save_settings();
        } else {
            let mut stored = self.settings_now();
            stored.set_mcp_servers_text(&text);
            self.write_settings(&stored);
            self.stored = stored;
        }
        if self.tools.started {
            self.start_tools(ctx);
        }
    }

    /// Switches one server of the list on or off.
    pub(super) fn set_server_on(&mut self, name: &str, on: bool, ctx: &egui::Context) {
        let mut servers = self.mcp_list();
        if let Some(server) = servers.iter_mut().find(|s| s.name == name) {
            server.disabled = !on;
        }
        self.set_mcp_text(mcp::to_text(&servers), ctx);
    }

    /// Runs the servers of the list that are on.
    pub(super) fn start_tools(&mut self, ctx: &egui::Context) {
        let servers = self.mcp_list();
        self.tools.sync(&servers, ctx);
    }

    /// What the person said of a tool.
    pub(super) fn tool_permission(&self, server: &str, tool: &str) -> Permission {
        match self
            .stored
            .tool_permissions()
            .get(&format!("{server}.{tool}"))
            .map(String::as_str)
        {
            Some("always") => Permission::Always,
            Some("off") => Permission::Off,
            _ => Permission::Ask,
        }
    }

    /// Whether a tool left at Ask runs without asking (Ask before a tool runs, off).
    pub(super) fn tools_allow_all(&self) -> bool {
        self.stored.tools_allow_all()
    }

    /// Keeps whether a tool left at Ask runs without asking.
    pub(super) fn set_tools_allow_all(&mut self, allow: bool) {
        let mut stored = self.settings_now();
        stored.set_tools_allow_all(allow);
        self.write_settings(&stored);
        self.stored = stored;
    }

    /// Keeps how many replies in a row may use tools after one message (`None`: no limit).
    pub(super) fn set_tool_rounds(&mut self, rounds: Option<u32>) {
        let mut stored = self.settings_now();
        stored.set_tool_rounds(rounds);
        self.write_settings(&stored);
        self.stored = stored;
    }

    /// Keeps how many replies in a row may end with each of their tool calls failed before the chat stops (C225).
    pub(super) fn set_tool_failures(&mut self, failures: u32) {
        let mut stored = self.settings_now();
        stored.set_tool_failures(failures);
        self.write_settings(&stored);
        self.stored = stored;
    }

    /// How many of the newest tool calls have their pictures and sounds sent to the model (C229), kept in the settings.
    pub(super) fn set_tool_media_kept(&mut self, kept: usize) {
        let mut stored = self.settings_now();
        stored.set_tool_media_kept(kept);
        self.write_settings(&stored);
        self.stored = stored;
    }

    /// What the chat says when the last tools gave pictures or sounds the model does not take (C229): they were not sent,
    /// and what would take them.
    pub(super) fn untaken_media_notice(&self) -> Option<String> {
        let last = self.chat.turns.last().filter(|t| !t.from_person)?;
        let policy = self.tool_media_policy();
        let given = |kind: MediaKind| {
            last.calls
                .iter()
                .filter(|c| !c.left_out)
                .flat_map(|c| c.media.iter())
                .any(|m| m.kind == kind)
        };
        let pictures = given(MediaKind::Picture) && !policy.pictures;
        let sounds = given(MediaKind::Sound) && !policy.sounds;
        match (pictures, sounds) {
            (true, true) => Some(
                "A tool gave pictures and sounds, which were not sent: this model neither reads pictures nor hears \
                 sounds."
                    .to_string(),
            ),
            (true, false) => Some(
                "A tool gave a picture, which was not sent: this model does not read pictures. A model that reads them \
                 says vision in the list, or starts with its projector."
                    .to_string(),
            ),
            (false, true) => Some(
                "A tool gave a sound, which was not sent: this model does not hear sounds.".to_string(),
            ),
            (false, false) => None,
        }
    }

    /// Keeps what the person said of a tool.
    pub(super) fn set_tool_permission(&mut self, server: &str, tool: &str, permission: Permission) {
        let mut stored = self.settings_now();
        let mut all = stored.tool_permissions();
        let key = format!("{server}.{tool}");
        match permission.word() {
            Some(word) => {
                all.insert(key, word.to_string());
            }
            None => {
                all.remove(&key);
            }
        }
        stored.set_tool_permissions(&all);
        self.write_settings(&stored);
        self.stored = stored;
    }

    /// The tools the chat offers the model now, as the request gives them (`None` when there are none), and the name the
    /// model knows each by, to its server and tool.
    pub(super) fn offered_tools(&self) -> (Option<Json>, BTreeMap<String, (String, String)>) {
        let mut names = BTreeMap::new();
        let mut offered = Vec::new();
        for (server, status) in &self.tools.status {
            let ServerStatus::Ready(tools) = status else {
                continue;
            };
            for tool in tools {
                if self.tool_permission(server, &tool.name) == Permission::Off {
                    continue;
                }
                let mut name = tool_name(server, &tool.name);
                while names.contains_key(&name) {
                    name.push('_');
                }
                offered.push(json!({
                    "type": "function",
                    "function": {
                        "name": name,
                        "description": cut(&tool.description, MOST_DESCRIPTION),
                        "parameters": tool.schema,
                    },
                }));
                names.insert(name, (server.clone(), tool.name.clone()));
            }
        }
        ((!offered.is_empty()).then_some(Json::Array(offered)), names)
    }

    /// Whether the chat should wait for servers that are still starting before it asks for a reply.
    pub(super) fn tools_starting(&self) -> bool {
        self.tools.any_starting()
    }

    /// Each frame: the servers start once the chat can be used (or the page of the servers was opened), the results of
    /// the calls go to the chat, and the model is asked to go on once each call of its last reply is settled.
    pub(super) fn poll_tools(&mut self, ctx: &egui::Context) {
        if !self.tools.started
            && self.can_chat()
            && self.chat_running()
            && self.mcp_list().iter().any(|s| !s.disabled)
        {
            self.start_tools(ctx);
        }
        let (results, said) = self.tools.poll(self.enable_traffic_proxy);
        for event in said {
            self.apply_traffic_event(event);
        }
        for (ticket, result) in results {
            let found = self
                .chat
                .turns
                .iter_mut()
                .flat_map(|t| t.calls.iter_mut())
                .find(|c| c.ticket == Some(ticket));
            if let Some(call) = found {
                call.state = match result {
                    // a tool that says it failed may show why in a picture: what it gave goes on as when it did not
                    Ok(output) => {
                        call.media = output.media;
                        if output.is_error {
                            CallState::Failed(output.text)
                        } else {
                            CallState::Done(output.text)
                        }
                    }
                    Err(why) => CallState::Failed(why),
                };
            }
        }
        self.go_on_after_tools(ctx);
        // a message that waits for the servers to start is sent once they did (or could not)
        if self.chat.waiting_for_tools && !self.tools.any_starting() {
            self.chat.waiting_for_tools = false;
            self.ask_for_reply(ctx);
        }
    }

    /// The calls of the reply that just ended: those the person allowed always run now, the others wait for them. Only
    /// new calls (all asking) are settled: a request that failed leaves the reply before it last, whose calls were
    /// settled already, and asking again for them would go on without end (C225). The calls of a reply that was cut off
    /// (`cut`) are not whole: none runs, and the chat stops there; a call whose arguments are not a JSON object does
    /// not run either, and the model is told why.
    pub(super) fn settle_new_calls(&mut self, cut: bool) {
        let Some(at) = self.chat.turns.len().checked_sub(1) else {
            return;
        };
        let turn = &self.chat.turns[at];
        if turn.from_person || !turn.calls.iter().any(|c| c.state == CallState::Asking) {
            return;
        }
        let count = turn.calls.len();
        if cut {
            for call in &mut self.chat.turns[at].calls {
                call.state = CallState::Failed(super::chat::CALL_CUT_OFF.to_string());
            }
            return;
        }
        self.chat.tool_rounds += 1;
        self.chat.tools_waiting = true;
        for i in 0..count {
            let (server, tool, state, arguments) = {
                let call = &self.chat.turns[at].calls[i];
                (
                    call.server.clone(),
                    call.tool.clone(),
                    call.state.clone(),
                    super::chat::call_arguments(&call.arguments),
                )
            };
            if state != CallState::Asking {
                continue;
            }
            if arguments.is_none() {
                self.chat.turns[at].calls[i].state =
                    CallState::Failed(super::chat::CALL_NOT_JSON.to_string());
                continue;
            }
            if server.is_empty() {
                self.chat.turns[at].calls[i].state =
                    CallState::Failed("the model asked for a tool it was not offered".to_string());
                continue;
            }
            match self.tool_permission(&server, &tool) {
                Permission::Always => self.run_call(at, i),
                Permission::Off => {
                    self.chat.turns[at].calls[i].state = CallState::Denied;
                }
                // Ask before a tool runs, off: a tool left at Ask runs as Always does
                Permission::Ask if self.tools_allow_all() => self.run_call(at, i),
                Permission::Ask => {}
            }
        }
    }

    /// The person allowed a call (`always`: and every call of that tool from now on).
    pub(super) fn allow_call(&mut self, turn: usize, call: usize, always: bool) {
        let Some(asked) = self
            .chat
            .turns
            .get(turn)
            .and_then(|t| t.calls.get(call))
            .cloned()
        else {
            return;
        };
        if asked.state != CallState::Asking {
            return;
        }
        if always {
            self.set_tool_permission(&asked.server, &asked.tool, Permission::Always);
        }
        self.run_call(turn, call);
    }

    /// The person allowed every tool from now on (a tool set to Off still is not offered): this call runs, and the
    /// others of its reply that wait.
    pub(super) fn allow_all_tools(&mut self, turn: usize) {
        self.set_tools_allow_all(true);
        let waiting: Vec<usize> = self
            .chat
            .turns
            .get(turn)
            .map(|t| {
                t.calls
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.state == CallState::Asking)
                    .map(|(i, _)| i)
                    .collect()
            })
            .unwrap_or_default();
        for call in waiting {
            self.run_call(turn, call);
        }
    }

    /// The person did not allow a call: the model is told so.
    pub(super) fn deny_call(&mut self, turn: usize, call: usize) {
        if let Some(asked) = self
            .chat
            .turns
            .get_mut(turn)
            .and_then(|t| t.calls.get_mut(call))
        {
            if asked.state == CallState::Asking {
                asked.state = CallState::Denied;
            }
        }
    }

    /// Runs a call on its server.
    fn run_call(&mut self, turn: usize, call: usize) {
        let Some(asked) = self
            .chat
            .turns
            .get(turn)
            .and_then(|t| t.calls.get(call))
            .cloned()
        else {
            return;
        };
        let arguments: Json =
            super::chat::call_arguments(&asked.arguments).unwrap_or_else(|| json!({}));
        let ticket = self.tools.call(&asked.server, &asked.tool, arguments);
        let state = match ticket {
            Some(_) => CallState::Running,
            None => CallState::Failed(format!("{} is not running", asked.server)),
        };
        if let Some(c) = self
            .chat
            .turns
            .get_mut(turn)
            .and_then(|t| t.calls.get_mut(call))
        {
            c.ticket = ticket;
            c.state = state;
        }
    }

    /// The model is asked to go on once each call of its last reply is settled (ran, failed or was not allowed).
    fn go_on_after_tools(&mut self, ctx: &egui::Context) {
        if !self.chat.tools_waiting || self.chat.replying() {
            return;
        }
        let settled = self
            .chat
            .turns
            .last()
            .is_some_and(|t| !t.from_person && t.calls.iter().all(ToolCall::settled));
        if !settled {
            return;
        }
        self.chat.tools_waiting = false;
        // a model that keeps asking for tools that fail is stopped, whatever the limit of replies with tools (C225)
        let most = self.stored.tool_failures();
        if let Some(tools) = failed_in_a_row(&self.chat.turns, most) {
            self.chat.error = Some(failures_words(most, &tools));
            return;
        }
        if let Some(most) = self.stored.tool_rounds() {
            if self.chat.tool_rounds >= most {
                self.chat.error = Some(format!(
                    "The model asked for tools {most} times in a row; the chat stopped there. Send a message to go on, \
                     or allow more under Tool calls in a row in MCP servers."
                ));
                return;
            }
        }
        self.ask_for_reply(ctx);
    }

    // ---- what is drawn ------------------------------------------------------------------------------------

    /// The tools of the chat's box: a wrench beside the clip, with how many servers are on in its corner (in the
    /// colour of a warning when one of them did not start), and a menu that switches each on or off.
    pub(super) fn show_tools_button(&mut self, ui: &mut egui::Ui) {
        let servers = self.mcp_list();
        let badge = self.tools_badge(&servers);
        let button = icons::icon_button(ui, Icon::Wrench, egui::vec2(28.0, 28.0), true, false);
        if let Some(badge) = &badge {
            paint_badge(ui, button.rect, badge);
        }
        let button = button.on_hover_text(self.tools_hover(&servers));
        let allow_all = self.tools_allow_all();
        let mut switch: Option<(String, bool)> = None;
        let mut manage = false;
        egui::Popup::menu(&button)
            .align(egui::RectAlign::TOP_START)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .width(300.0)
            .show(|ui| {
                ui.set_width(300.0);
                ui.label(theme::muted("Tools the model can use in this chat").small());
                if servers.is_empty() {
                    ui.label(theme::muted("No MCP servers yet."));
                }
                for server in &servers {
                    let mut ticked = !server.disabled;
                    let how = if allow_all {
                        "runs without asking"
                    } else {
                        "asks before it runs"
                    };
                    let said = match self.tools.status.get(&server.name) {
                        _ if server.disabled => "off".to_string(),
                        Some(ServerStatus::Ready(tools)) => match tools.len() {
                            1 => format!("1 tool · {how}"),
                            n => format!("{n} tools · {how}"),
                        },
                        Some(ServerStatus::Starting) => "starting…".to_string(),
                        Some(ServerStatus::Failed(why)) => {
                            format!("did not start: {}", cut(why, 60))
                        }
                        None => "starts with the chat".to_string(),
                    };
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut ticked, server.name.as_str()).changed() {
                            switch = Some((server.name.clone(), ticked));
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(26.0);
                        ui.label(theme::muted(said).small());
                    });
                }
                ui.separator();
                if icons::menu_item_keyed(ui, Some(Icon::Wrench), "Manage MCP servers…", "")
                    .clicked()
                {
                    manage = true;
                    ui.close();
                }
            });
        if let Some((name, on)) = switch {
            self.set_server_on(&name, on, ui.ctx());
        }
        if manage {
            self.open_mcp_servers();
        }
    }

    /// Tools in the panel: its head with how many servers are on and the
    /// sliders that open the MCP servers page; the head opens a switch for each server, with what it has or what went
    /// wrong (closed at first, so that the tools show only when asked for).
    pub(super) fn show_tools_rows(&mut self, ui: &mut egui::Ui, hover: &str) {
        let p = theme::palette();
        let servers = self.mcp_list();
        let on = servers.iter().filter(|s| !s.disabled).count();
        let open_id = egui::Id::new("panel_tools_open");
        let open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
        let mut manage = false;
        let mut toggle = false;
        super::inspector::section_head(ui, Icon::Wrench, "Tools", Some(hover), |ui| {
            manage = icons::icon_button(ui, Icon::Sliders, egui::vec2(26.0, 26.0), true, false)
                .on_hover_text("Manage MCP servers…")
                .clicked();
            if servers.is_empty() {
                ui.label(theme::muted("none yet").small());
                return;
            }
            // how many are on, and the way to the switches
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(16.0, 24.0), egui::Sense::click());
            let words = ui
                .add(
                    egui::Label::new(
                        egui::RichText::new(format!("{on} of {} on", servers.len()))
                            .small()
                            .color(if open { p.text } else { p.muted }),
                    )
                    .sense(egui::Sense::click()),
                )
                .on_hover_text(if open {
                    "Hide the switches."
                } else {
                    "Show a switch for each server."
                });
            let hovered = response.hovered() || words.hovered();
            chevron(
                ui.painter(),
                rect.center(),
                open,
                if hovered { p.text } else { p.muted },
            );
            toggle = response.clicked() || words.clicked();
        });
        if toggle {
            ui.data_mut(|d| d.insert_temp(open_id, !open));
        }
        if manage {
            self.open_mcp_servers();
        }
        if !open || servers.is_empty() {
            return;
        }
        let mut switch: Option<(String, bool)> = None;
        for server in &servers {
            let said = match self.tools.status.get(&server.name) {
                _ if server.disabled => (String::new(), p.faint),
                Some(ServerStatus::Ready(tools)) => (
                    match tools.len() {
                        1 => "1 tool".to_string(),
                        n => format!("{n} tools"),
                    },
                    p.faint,
                ),
                Some(ServerStatus::Starting) => ("starting…".to_string(), p.faint),
                Some(ServerStatus::Failed(_)) => ("did not start".to_string(), p.warn),
                None => (String::new(), p.faint),
            };
            // the switch and what it has from the right, the name in what is left (shortened with … when long)
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut ticked = !server.disabled;
                    if theme::switch(ui, &mut ticked, true)
                        .on_hover_text(if ticked {
                            "On: the model may use its tools. Click to switch it off."
                        } else {
                            "Off: the model is not offered its tools. Click to switch it on."
                        })
                        .changed()
                    {
                        switch = Some((server.name.clone(), ticked));
                    }
                    if !said.0.is_empty() {
                        ui.label(egui::RichText::new(&said.0).small().color(said.1));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add_space(22.0);
                        let name = ui.add(
                            egui::Label::new(
                                egui::RichText::new(&server.name).color(if server.disabled {
                                    p.muted
                                } else {
                                    p.text
                                }),
                            )
                            .truncate(),
                        );
                        match self.tools.status.get(&server.name) {
                            Some(ServerStatus::Failed(why)) => {
                                name.on_hover_text(format!("{}: {why}", server.name));
                            }
                            _ => {
                                name.on_hover_text(&server.name);
                            }
                        }
                    });
                });
            });
        }
        if let Some((name, on)) = switch {
            self.set_server_on(&name, on, ui.ctx());
        }
    }

    /// What the corner of the Tools button says: nothing while no server is on, else how many are, and whether
    /// one of them did not start.
    pub(super) fn tools_badge(&self, servers: &[Server]) -> Option<Badge> {
        let on: Vec<&Server> = servers.iter().filter(|s| !s.disabled).collect();
        if on.is_empty() {
            return None;
        }
        let failed = on.iter().any(|s| {
            matches!(
                self.tools.status.get(&s.name),
                Some(ServerStatus::Failed(_))
            )
        });
        Some(Badge {
            count: on.len(),
            failed,
        })
    }

    /// What the Tools button says when the pointer rests on it: the servers that are on, with how many tools each
    /// has, or that none is.
    fn tools_hover(&self, servers: &[Server]) -> String {
        let on: Vec<String> = servers
            .iter()
            .filter(|s| !s.disabled)
            .map(|s| match self.tools.status.get(&s.name) {
                Some(ServerStatus::Ready(tools)) => match tools.len() {
                    1 => format!("{} (1 tool)", s.name),
                    n => format!("{} ({n} tools)", s.name),
                },
                Some(ServerStatus::Failed(_)) => format!("{} (did not start)", s.name),
                Some(ServerStatus::Starting) => format!("{} (starting)", s.name),
                None => s.name.clone(),
            })
            .collect();
        match on.len() {
            0 => "Tools: no MCP server is on. Click to choose the ones the model can use in this chat.".to_string(),
            1 => format!("Tools: 1 MCP server on, {}. Click to switch it off or choose others.", on[0]),
            n => format!(
                "Tools: {n} MCP servers on, {}. Click to switch them on or off.",
                on.join(", ")
            ),
        }
    }

    /// The page of the MCP servers (MCP servers in the sidebar): the list and the ways to change it, then what each
    /// server that is on offers, with what the person said of each of its tools.
    pub(super) fn show_mcp_page(&mut self, ui: &mut egui::Ui) {
        if !self.tools.started && self.mcp_list().iter().any(|s| !s.disabled) {
            self.start_tools(ui.ctx());
        }
        let p = theme::palette();
        super::settings_window::page_head(
            ui,
            "MCP servers",
            Some(
                "Tools the model can use when you chat in QuickAI, with llama.cpp or Ollama, and with a model on \
                 another computer too: QuickAI runs them on this computer, and asks you before a tool runs unless you \
                 chose otherwise below. llama.cpp's own chat page (Open Chat UI) gets them as well.",
            ),
        );
        ui.hyperlink_to(
            "How to add and use them",
            "https://github.com/everybodyai/quickai/blob/main/docs/mcp-servers.md",
        );
        ui.add_space(6.0);
        let text = self.mcp_text();
        let reply = super::settings_window::group(ui, |ui| {
            super::mcp_servers::editor_text(ui, "app", &text)
        });
        if let Some(new) = reply {
            self.set_mcp_text(new, ui.ctx());
        }
        self.show_tool_use(ui);
        let servers: Vec<Server> = self
            .mcp_list()
            .into_iter()
            .filter(|s| !s.disabled)
            .collect();
        if !servers.is_empty() {
            ui.add_space(14.0);
            ui.label(
                egui::RichText::new("WHAT THEY OFFER")
                    .size(11.5)
                    .family(theme::semibold(ui))
                    .color(p.muted),
            );
            ui.label(
                theme::muted(
                    "Ask: QuickAI asks each time the model wants the tool (unless Ask before a tool runs is off). \
                     Always: it runs without asking. Off: the model is not offered it.",
                )
                .small(),
            );
            ui.add_space(4.0);
        }
        let mut changed: Option<(String, String, Permission)> = None;
        for server in &servers {
            super::settings_window::group(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&server.name)
                            .family(theme::semibold(ui))
                            .color(p.text),
                    );
                    match self.tools.status.get(&server.name) {
                        Some(ServerStatus::Ready(tools)) => {
                            theme::dot(ui, 8.0, 3.5, p.ok);
                            ui.label(theme::muted(match tools.len() {
                                1 => "Ready · 1 tool".to_string(),
                                n => format!("Ready · {n} tools"),
                            }));
                        }
                        Some(ServerStatus::Starting) | None => {
                            theme::dot(ui, 8.0, 3.5, p.warn);
                            ui.label(theme::muted("Starting…"));
                        }
                        Some(ServerStatus::Failed(_)) => {
                            theme::dot(ui, 8.0, 3.5, p.bad);
                            ui.label(egui::RichText::new("Did not start").color(p.bad));
                        }
                    }
                });
                ui.label(
                    egui::RichText::new(server.summary())
                        .monospace()
                        .small()
                        .color(p.muted),
                );
                match self.tools.status.get(&server.name) {
                    Some(ServerStatus::Failed(why)) => {
                        ui.add(
                            egui::Label::new(egui::RichText::new(why).small().color(p.bad)).wrap(),
                        );
                    }
                    Some(ServerStatus::Ready(tools)) => {
                        egui::CollapsingHeader::new(format!("Its tools ({})", tools.len()))
                            .id_salt(("server_tools", &server.name))
                            .show(ui, |ui| {
                                for tool in tools {
                                    let now = self.tool_permission(&server.name, &tool.name);
                                    ui.horizontal(|ui| {
                                        let name =
                                            ui.label(egui::RichText::new(&tool.name).monospace());
                                        if !tool.description.is_empty() {
                                            name.on_hover_text(cut(&tool.description, 600));
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                for (permission, word) in [
                                                    (Permission::Off, "Off"),
                                                    (Permission::Always, "Always"),
                                                    (Permission::Ask, "Ask"),
                                                ] {
                                                    if ui
                                                        .selectable_label(now == permission, word)
                                                        .clicked()
                                                        && now != permission
                                                    {
                                                        changed = Some((
                                                            server.name.clone(),
                                                            tool.name.clone(),
                                                            permission,
                                                        ));
                                                    }
                                                }
                                            },
                                        );
                                    });
                                }
                            });
                    }
                    _ => {}
                }
            });
            ui.add_space(6.0);
        }
        if let Some((server, tool, permission)) = changed {
            self.set_tool_permission(&server, &tool, permission);
        }
        ui.add_space(8.0);
        for line in [
            "A server that is a command runs on this computer, as you, and can do whatever its program does: add only ones \
             you trust. Commands such as npx and uvx need Node.js or uv.",
            "Apps you connect to the model do not get these tools: they bring their own.",
        ] {
            ui.add(egui::Label::new(egui::RichText::new(line).small().color(p.muted)).wrap());
        }
        if self.runs_alone() {
            ui.add_space(4.0);
            ui.colored_label(
                p.warn,
                format!(
                    "{} has no chat, so it does not use them.",
                    self.engine_name()
                ),
            );
        }
    }
}

impl App {
    /// When the model uses a tool: whether QuickAI asks first, and how many replies in a row may use tools after one
    /// message before the chat waits for the person.
    fn show_tool_use(&mut self, ui: &mut egui::Ui) {
        use super::settings_window::{group, row_line, setting_row, switch_row};
        let p = theme::palette();
        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("WHEN THE MODEL USES A TOOL")
                .size(11.5)
                .family(theme::semibold(ui))
                .color(p.muted),
        );
        ui.add_space(4.0);
        let mut ask = !self.tools_allow_all();
        let mut rounds = self.stored.tool_rounds();
        let mut changed_rounds = false;
        let mut failures = self.stored.tool_failures();
        let mut changed_failures = false;
        let kept = self.stored.tool_media_kept();
        let mut changed_media: Option<usize> = None;
        group(ui, |ui| {
            if switch_row(
                ui,
                "Ask before a tool runs",
                Some(
                    "On, QuickAI shows what the tool would receive and waits for you. Off, every tool runs as soon as \
                     the model asks for it, except those set to Off below: turn it off only for servers you trust.",
                ),
                None,
                &mut ask,
                true,
            ) {
                self.set_tools_allow_all(!ask);
            }
            row_line(ui);
            setting_row(
                ui,
                "Tool calls in a row",
                Some(
                    "How many replies in a row may use tools after one message of yours. Then the chat stops and waits \
                     for you, so that a model that keeps asking for tools does not go on alone.",
                ),
                None,
                |ui| {
                    let words = |r: Option<u32>| r.map_or("No limit".to_string(), |n| n.to_string());
                    egui::ComboBox::from_id_salt("tool_rounds")
                        .selected_text(words(rounds))
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            for choice in TOOL_ROUND_CHOICES.map(Some).into_iter().chain([None]) {
                                if ui.selectable_label(rounds == choice, words(choice)).clicked() {
                                    rounds = choice;
                                    changed_rounds = true;
                                }
                            }
                        });
                },
            );
            row_line(ui);
            setting_row(
                ui,
                "Failures in a row",
                Some(
                    "How many replies in a row may end with each of their tool calls failed. Then the chat stops and \
                     says which tool kept failing, whatever Tool calls in a row allows.",
                ),
                None,
                |ui| {
                    egui::ComboBox::from_id_salt("tool_failures")
                        .selected_text(failures.to_string())
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            for choice in TOOL_FAILURE_CHOICES {
                                if ui
                                    .selectable_label(failures == choice, choice.to_string())
                                    .clicked()
                                {
                                    failures = choice;
                                    changed_failures = true;
                                }
                            }
                        });
                },
            );
            row_line(ui);
            setting_row(
                ui,
                "Pictures and sounds sent",
                Some(
                    "A model that reads pictures (or hears sounds) is sent those the tools gave, from the newest tool \
                     calls that gave any: as many calls as this says, or a few more. Older ones are named, not sent, so \
                     that a request does not grow with every screenshot. They are let go this many at a time, as the \
                     engine reads the conversation again from where it changed.",
                ),
                None,
                |ui| {
                    let words = |n: usize| {
                        format!("Newest {n} {}", if n == 1 { "call" } else { "calls" })
                    };
                    egui::ComboBox::from_id_salt("tool_media_kept")
                        .selected_text(words(kept))
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            for choice in TOOL_MEDIA_CHOICES {
                                if ui.selectable_label(kept == choice, words(choice)).clicked() {
                                    changed_media = Some(choice);
                                }
                            }
                        });
                },
            );
        });
        if changed_rounds {
            self.set_tool_rounds(rounds);
        }
        if changed_failures {
            self.set_tool_failures(failures);
        }
        if let Some(kept) = changed_media {
            self.set_tool_media_kept(kept);
        }
    }
}

/// The tools of the last `most` replies, when each of them asked for tools and every call of each failed (C225): the
/// replies since the person's last message, from the last back. A reply with a call that ran, or that the person did not
/// allow, or with no call, ends the run.
fn failed_in_a_row(turns: &[Turn], most: u32) -> Option<Vec<String>> {
    let mut tools: Vec<String> = Vec::new();
    let mut count = 0;
    for turn in turns.iter().rev() {
        let failed = !turn.from_person
            && !turn.calls.is_empty()
            && turn
                .calls
                .iter()
                .all(|c| matches!(c.state, CallState::Failed(_)));
        if !failed {
            break;
        }
        for call in &turn.calls {
            let name = if call.tool.is_empty() {
                &call.name
            } else {
                &call.tool
            };
            if !tools.contains(name) {
                tools.push(name.clone());
            }
        }
        count += 1;
        if count >= most {
            tools.reverse();
            return Some(tools);
        }
    }
    None
}

/// What the chat says when it stopped after `most` replies in a row whose tool calls all failed (C225).
fn failures_words(most: u32, tools: &[String]) -> String {
    let which = tools.join(", ");
    let failed = if most == 1 {
        format!("A tool call of the model failed ({which})")
    } else {
        format!("The model's tool calls failed {most} times in a row ({which})")
    };
    format!(
        "{failed}; the chat stopped there. Send a message to go on, or allow more under Failures in a row in MCP \
         servers."
    )
}

/// What can be done with a call of the chat, from its card.
#[derive(Clone, Copy)]
pub enum CardAction {
    Allow,
    Always,
    /// Every tool, from now on (Ask before a tool runs, off).
    AllowAll,
    Deny,
    Toggle,
}

/// A call the model asked for, as the chat shows it: the server and the tool, what came of it, and while it waits for the
/// person, what it would be given and the buttons that say yes or no.
pub fn tool_card(
    ui: &mut egui::Ui,
    call: &ToolCall,
    model: &str,
    width: f32,
    fates: &[Fate],
    keep: usize,
) -> Option<CardAction> {
    let p = theme::palette();
    let mut action = None;
    let asking = call.state == CallState::Asking;
    egui::Frame::new()
        .fill(p.card)
        .stroke(egui::Stroke::new(1.0, if asking { p.warn } else { p.line }))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            // its parts one under the other, whatever the row it is drawn in
            ui.vertical(|ui| {
            ui.set_width(width.min(560.0));
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                icons::paint(ui.painter(), rect, Icon::Wrench, p.muted);
                ui.label(egui::RichText::new(&call.server).family(theme::semibold(ui)).color(p.text));
                ui.label(egui::RichText::new(format!("· {}", call.tool)).color(p.body));
                ui.add_space(10.0);
                match &call.state {
                    CallState::Asking => {
                        ui.label(egui::RichText::new("Waiting for you").color(p.warn).small());
                    }
                    CallState::Running => {
                        ui.add(egui::Spinner::new().size(12.0));
                        ui.label(theme::muted("Running…").small());
                    }
                    CallState::Done(_) => {
                        ui.label(egui::RichText::new("Used").color(p.ok).small());
                        if let Some(gave) = media_words(call) {
                            ui.label(theme::muted(format!("· {gave}")).small());
                        }
                        left_out_mark(ui, call);
                        if ui
                            .small_button(if call.open { "Hide" } else { "Show" })
                            .on_hover_text("What it was given and what it gave back.")
                            .clicked()
                        {
                            action = Some(CardAction::Toggle);
                        }
                    }
                    CallState::Failed(_) => {
                        ui.label(egui::RichText::new("Failed").color(p.bad).small());
                        left_out_mark(ui, call);
                    }
                    CallState::Denied => {
                        ui.label(theme::muted("Not allowed").small());
                    }
                }
            });
            let arguments = pretty(&call.arguments);
            match &call.state {
                CallState::Asking => {
                    ui.label(theme::muted(format!("{model} wants to use this tool, with:")).small());
                    theme::well_frame(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(cut(&arguments, 800)).monospace().small()).wrap());
                    });
                    ui.horizontal(|ui| {
                        if theme::button_sized(ui, Role::Primary, true, "Allow once", egui::vec2(0.0, 26.0))
                            .clicked()
                        {
                            action = Some(CardAction::Allow);
                        }
                        if theme::button_sized(ui, Role::Normal, true, "Always allow", egui::vec2(0.0, 26.0))
                            .on_hover_text("Run this tool without asking from now on (the page of the MCP servers changes it back).")
                            .clicked()
                        {
                            action = Some(CardAction::Always);
                        }
                        if theme::button_sized(ui, Role::Normal, true, "Allow all tools", egui::vec2(0.0, 26.0))
                            .on_hover_text(
                                "Run every tool without asking from now on, except those set to Off (Ask before a tool \
                                 runs, in MCP servers, changes it back).",
                            )
                            .clicked()
                        {
                            action = Some(CardAction::AllowAll);
                        }
                        if theme::button_sized(ui, Role::Quiet, true, "Deny", egui::vec2(0.0, 26.0))
                            .on_hover_text("Do not run it: the model is told so.")
                            .clicked()
                        {
                            action = Some(CardAction::Deny);
                        }
                    });
                    ui.label(theme::muted("It runs on this computer, as you.").small());
                }
                CallState::Failed(_) => {
                    let why = call.answer();
                    let why = why.strip_prefix("The tool failed: ").unwrap_or(&why);
                    ui.add(egui::Label::new(egui::RichText::new(cut(why, 600)).small().color(p.bad)).wrap());
                    show_media(ui, call, fates, keep);
                }
                CallState::Done(_) if call.open => {
                    theme::well_frame(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(egui::RichText::new(cut(&arguments, 800)).monospace().small()).wrap());
                    });
                    theme::well_frame(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(egui::RichText::new(cut(&call.answer(), 2000)).monospace().small()).wrap());
                    });
                    show_media(ui, call, fates, keep);
                }
                _ => {}
            }
            });
        });
    action
}

/// What a call gave besides words, in a few words for its card's head: `1 picture`, `3 pictures and a sound`.
fn media_words(call: &ToolCall) -> Option<String> {
    let count = |kind: MediaKind| call.media.iter().filter(|m| m.kind == kind).count();
    let words = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    match (
        words(count(MediaKind::Picture), "picture", "pictures"),
        words(count(MediaKind::Sound), "sound", "sounds"),
    ) {
        (Some(p), Some(s)) => Some(format!("{p} and {s}")),
        (p, s) => p.or(s),
    }
}

/// The pictures a call gave, small, and its sounds named, with what became of them in the request the chat sends next
/// (C229): sent; no longer sent, its call older than the newest that gave any; not sent, the model does not take them.
fn show_media(ui: &mut egui::Ui, call: &ToolCall, fates: &[Fate], keep: usize) {
    if call.media.is_empty() {
        return;
    }
    let p = theme::palette();
    ui.horizontal_wrapped(|ui| {
        for (i, media) in call.media.iter().enumerate() {
            let label = call.media_label(i);
            let size = media.bytes();
            let about = format!(
                "{label} ({}, {})",
                media.mime,
                if size >= 1024 * 1024 {
                    format!("{:.1} MB", size as f64 / (1024.0 * 1024.0))
                } else {
                    format!("{} KB", size.div_ceil(1024))
                }
            );
            match (media.kind, media_preview(ui, call, i)) {
                (MediaKind::Picture, Some(texture)) => {
                    let side = texture.size_vec2();
                    let scale = (120.0 / side.x.max(side.y)).min(1.0);
                    ui.add(egui::Image::new(&texture).fit_to_exact_size(side * scale))
                        .on_hover_text(about);
                }
                _ => {
                    ui.label(theme::muted(about).small());
                }
            }
        }
    });
    let took = |kind: MediaKind| {
        call.media
            .iter()
            .zip(fates)
            .filter(|(m, _)| m.kind == kind)
            .map(|(_, f)| *f)
            .collect::<Vec<Fate>>()
    };
    let mut said = Vec::new();
    for (kind, word, cannot) in [
        (
            MediaKind::Picture,
            "pictures",
            "this model does not read pictures",
        ),
        (
            MediaKind::Sound,
            "sounds",
            "this model does not hear sounds",
        ),
    ] {
        let fates = took(kind);
        if fates.is_empty() {
            continue;
        }
        if call.left_out {
            said.push(format!(
                "Its {word} are no longer sent to the model: its result was left out to make room."
            ));
        } else if fates.contains(&Fate::NotTaken) {
            said.push(format!("Its {word} were not sent: {cannot}."));
        } else if fates.contains(&Fate::Older) {
            said.push(format!(
                "Its {word} are no longer sent to the model: it gets those of the newest tool calls that gave any, {keep} \
                 or a few more (Pictures and sounds sent, in MCP servers)."
            ));
        } else {
            said.push(format!("Its {word} go to the model with what it gave."));
        }
    }
    for line in said {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
            icons::paint(ui.painter(), rect.shrink(1.0), Icon::Info, p.faint);
            ui.add(egui::Label::new(theme::muted(line).small()).wrap());
        });
    }
}

/// The small picture of a call's picture `i`, made once and kept in the window's memory; `None` when it cannot be drawn.
fn media_preview(ui: &egui::Ui, call: &ToolCall, i: usize) -> Option<egui::TextureHandle> {
    let id = egui::Id::new(("tool media preview", &call.id, call.ticket, i));
    if let Some(kept) = ui
        .ctx()
        .data(|d| d.get_temp::<Option<egui::TextureHandle>>(id))
    {
        return kept;
    }
    let made = call
        .media
        .get(i)
        .filter(|m| m.kind == MediaKind::Picture)
        .and_then(|m| super::chat::base64_decoded(&m.base64))
        .and_then(|bytes| super::given::preview_of(&bytes))
        .map(|image| {
            ui.ctx().load_texture(
                format!("tool media {} {i}", call.id),
                image,
                egui::TextureOptions::LINEAR,
            )
        });
    ui.ctx().data_mut(|d| d.insert_temp(id, made.clone()));
    made
}

/// The arguments of a call, laid out to be read; as they came when they are not JSON.
/// A grey (i) beside a call whose result is no longer sent to the model (Auto-compact made room): the pointer on it says so.
fn left_out_mark(ui: &mut egui::Ui, call: &ToolCall) {
    if !call.left_out {
        return;
    }
    let (rect, mark) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
    icons::paint(
        ui.painter(),
        rect.shrink(1.0),
        Icon::Info,
        theme::palette().faint,
    );
    mark.on_hover_text(
        "What this tool gave is no longer sent to the model, to make room in the context (Auto-compact). Show still \
         shows it here, and the model can use the tool again if it needs it.",
    );
}

fn pretty(arguments: &str) -> String {
    serde_json::from_str::<Json>(arguments)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| arguments.to_string())
}

/// A small chevron at `at`: down while closed, up while open.
pub(super) fn chevron(painter: &egui::Painter, at: egui::Pos2, open: bool, color: egui::Color32) {
    let (w, h) = (4.0, 2.2);
    let dy = if open { -h } else { h };
    painter.add(egui::Shape::line(
        vec![
            at + egui::vec2(-w, -dy / 2.0),
            at + egui::vec2(0.0, dy / 2.0),
            at + egui::vec2(w, -dy / 2.0),
        ],
        egui::Stroke::new(1.5, color),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[cfg(unix)]
    use std::time::{Duration, Instant};

    use quickai_core::value::Value;

    use crate::config::{build_registry, ConfigDirs};
    // the cases that run a server are of Unix (a fake MCP server is a shell script)
    #[cfg(unix)]
    use crate::events::ServerState;
    use crate::settings::Settings;
    #[cfg(unix)]
    use crate::testkit::fake_ollama::{FakeOllama, ToolsBehave};
    use crate::testkit::scratch;

    const GB: u64 = 1024 * 1024 * 1024;

    /// A program that speaks MCP on its input and output: `say` gives back the words it is given, louder; `count`
    /// counts their letters. In Python, which the computer that runs the tests may not have: `None` then.
    #[cfg(unix)]
    fn echo_server(dir: &Path) -> Option<Server> {
        let python = ["python3", "python"].into_iter().find(|p| {
            std::process::Command::new(p)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        })?;
        let script = dir.join("echo_mcp.py");
        std::fs::write(
            &script,
            r#"import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    if m["method"] == "initialize":
        r = {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "echo"}}
    elif m["method"] == "tools/list":
        r = {"tools": [
            {"name": "say", "description": "Says the words back, louder", "inputSchema": {"type": "object", "properties": {"words": {"type": "string"}}}},
            {"name": "count", "description": "Counts letters", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}]}
    elif m["method"] == "tools/call":
        a = m["params"]["arguments"]
        if m["params"]["name"] == "say":
            r = {"content": [{"type": "text", "text": a.get("words", "").upper() + "!"}]}
        else:
            r = {"content": [{"type": "text", "text": str(len(a.get("text", "")))}]}
    else:
        r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#,
        )
        .unwrap();
        Some(Server {
            name: "echo".into(),
            reach: mcp::Reach::Command {
                command: python.into(),
                args: vec![script.display().to_string()],
                env: BTreeMap::new(),
            },
            disabled: false,
        })
    }

    /// A program that speaks MCP and gives pictures (C229): `screenshot` gives the picture in `shot.png` beside it, then
    /// a line of text; `listen` gives a sound. `first` is the tool it lists first, which the fake Ollama asks for. In
    /// Python: `None` without it.
    #[cfg(unix)]
    fn picture_server(dir: &Path, first: &str) -> Option<Server> {
        let python = ["python3", "python"].into_iter().find(|p| {
            std::process::Command::new(p)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        })?;
        let script = dir.join("picture_mcp.py");
        std::fs::write(
            &script,
            r#"import base64, json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
PNG = base64.b64encode(open(os.path.join(here, "shot.png"), "rb").read()).decode()
WAV = base64.b64encode(b"RIFF\x24\x00\x00\x00WAVEfmt ").decode()
TOOLS = {"screenshot": "Takes a screenshot", "listen": "Records a sound"}
order = [sys.argv[1]] + [t for t in TOOLS if t != sys.argv[1]]
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    if m["method"] == "initialize":
        r = {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "pictures"}}
    elif m["method"] == "tools/list":
        r = {"tools": [{"name": n, "description": TOOLS[n], "inputSchema": {"type": "object", "properties": {"note": {"type": "string"}}}} for n in order]}
    elif m["method"] == "tools/call" and m["params"]["name"] == "screenshot":
        r = {"content": [{"type": "image", "data": PNG, "mimeType": "image/png"}, {"type": "text", "text": "Screenshot, 2x2 pixels, origin top-left."}]}
    elif m["method"] == "tools/call":
        r = {"content": [{"type": "audio", "data": WAV, "mimeType": "audio/wav"}, {"type": "text", "text": "Recorded."}]}
    else:
        r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#,
        )
        .unwrap();
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(2, 2, |x, y| {
            image::Rgb([(x * 200) as u8, (y * 200) as u8, 90])
        }))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
        std::fs::write(dir.join("shot.png"), png).unwrap();
        Some(Server {
            name: "pictures".into(),
            reach: mcp::Reach::Command {
                command: python.into(),
                args: vec![script.display().to_string(), first.to_string()],
                env: BTreeMap::new(),
            },
            disabled: false,
        })
    }

    /// The fake Ollama with `model`, which reads pictures when `vision`, asking for tools as `behave` says; the window
    /// attached to it with the picture server, its tools allowed; the model listed and running.
    #[cfg(unix)]
    fn picture_world(
        name: &str,
        vision: bool,
        behave: ToolsBehave,
    ) -> Option<(FakeOllama, App, egui::Context, crate::testkit::Scratch)> {
        let dir = scratch(name);
        let server = picture_server(&dir, "screenshot")?;
        let fake = FakeOllama::start();
        fake.add_model("qwen3-vl:4b", 3 * GB);
        let capabilities: &[&str] = if vision {
            &["completion", "vision", "tools"]
        } else {
            &["completion", "tools"]
        };
        fake.set_capabilities("qwen3-vl:4b", capabilities);
        fake.behave(|b| b.tools = behave);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[server]);
        let ctx = egui::Context::default();
        start_with(&mut app, "qwen3-vl:4b");
        until(&mut app, &ctx, "Ollama to run, its model listed", |a| {
            a.session.state() == ServerState::Running && !a.models.is_empty()
        });
        app.set_tools_allow_all(true);
        Some((fake, app, ctx, dir))
    }

    /// An application with `engine`, its settings in `dir`, the MCP servers given (and, for Ollama, attached to the
    /// fake on `ollama_port`).
    fn app_with(dir: &Path, engine: &str, ollama_port: Option<u16>, servers: &[Server]) -> App {
        let mut settings = Settings::default();
        settings.set_chosen_engine(engine);
        settings.models_dir_override = Some(dir.join("models").display().to_string());
        if let Some(port) = ollama_port {
            let registry = build_registry(&ConfigDirs::default());
            let values: BTreeMap<String, Value> = [
                ("ollama.port".to_string(), Value::Int(port as i64)),
                ("ollama.mode".to_string(), Value::Str("attach".into())),
            ]
            .into_iter()
            .collect();
            settings
                .set_engine_values(registry.engine("ollama").unwrap(), &values)
                .unwrap();
        }
        settings.set_mcp_servers_text(&mcp::to_text(servers));
        settings.save_to(&dir.join("settings.json"));
        let mut app = App::build(
            settings,
            build_registry(&ConfigDirs::default()),
            16 * GB,
            Vec::new(),
            Some(dir.join("settings.json")),
        );
        app.data_dir_override = Some(dir.join("data").display().to_string());
        app.load_engine_state();
        app
    }

    /// Starts Ollama as Start does, attached to the fake, with `model` loaded.
    #[cfg(unix)]
    fn start_with(app: &mut App, model: &str) {
        let selection = crate::launch::selection_from_values(
            "ollama",
            Some(quickai_core::plan::ModelInfo {
                id: model.to_string(),
                display: model.to_string(),
                path: String::new(),
                size_bytes: 0,
            }),
            app.values.map(),
            false,
        );
        let plan = crate::launch::plan_selection(
            &app.registry,
            &selection,
            Path::new("/nowhere/ollama"),
            app.machine.clone(),
            None,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"));
        app.session.start(&plan, model, || {});
    }

    /// What a frame does for the server, the chat and the tools.
    #[cfg(unix)]
    fn frame(app: &mut App, ctx: &egui::Context) {
        let mut said = Vec::new();
        app.session.poll(&mut |line| said.push(line), &mut |_| {});
        for line in said {
            app.push_log(line);
        }
        app.poll_named_models(ctx);
        app.poll_chat();
        app.poll_tools(ctx);
    }

    #[cfg(unix)]
    fn until(app: &mut App, ctx: &egui::Context, what: &str, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(app) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; chat: {:#?}, error: {:?}, tools: {:?}",
                app.chat.turns,
                app.chat.error,
                app.tools.status
            );
            frame(app, ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The last call of the conversation.
    #[cfg(unix)]
    fn last_call(app: &App) -> Option<&ToolCall> {
        app.chat.turns.iter().rev().find_map(|t| t.calls.last())
    }

    /// The text of the last reply, when it has ended.
    #[cfg(unix)]
    fn last_reply(app: &App) -> Option<&str> {
        app.chat
            .turns
            .last()
            .filter(|t| !t.from_person && !app.chat.replying())
            .map(|t| t.text.as_str())
    }

    /// What the whole window draws, as text, at the width the suites use.
    #[cfg(unix)]
    fn painted(app: &mut App, ctx: &egui::Context) -> String {
        fn walk(shape: &egui::epaint::Shape, into: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, into)),
                egui::epaint::Shape::Text(t) => into.push(t.galley.text().to_string()),
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(980.0, 680.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| app.show_window(ui));
            output.textures_delta.clear();
            texts.clear();
            for clipped in &output.shapes {
                walk(&clipped.shape, &mut texts);
            }
        }
        texts.join("\n")
    }

    /// The fake Ollama with a model that goes in circles as `circles` says, the window attached to it and running.
    #[cfg(unix)]
    fn circling_world(
        name: &str,
        circles: crate::testkit::fake_ollama::Circles,
    ) -> (FakeOllama, App, egui::Context, crate::testkit::Scratch) {
        let dir = scratch(name);
        let fake = FakeOllama::start();
        fake.add_model("qwen3:4b", 2 * GB);
        fake.behave(|b| b.circles = circles);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[]);
        let ctx = egui::Context::default();
        start_with(&mut app, "qwen3:4b");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });
        (fake, app, ctx, dir)
    }

    /// Frames, as the window runs them for the chat (the asking again is `poll_capabilities`'s), until the reply came.
    #[cfg(unix)]
    fn until_answered(app: &mut App, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.chat.replying() || app.chat.again.is_some() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the answer; chat: {:#?}",
                app.chat.turns
            );
            frame(app, ctx);
            app.poll_capabilities(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// I88 (C235): thinking that goes in circles ("Wait, I will add a bit more. Okay, I will just write it." over and
    /// over) is stopped, cut where the circle began, and the answer is asked for again without thinking, with a presence
    /// penalty, once: what it thought stays shown, and it is said. The next message thinks again. With the guard off in
    /// the chat's options, nothing is stopped.
    #[cfg(unix)]
    #[test]
    fn p3_i88_thinking_in_circles_is_stopped_and_the_answer_asked_for_without_it() {
        use crate::testkit::fake_ollama::Circles;
        let (fake, mut app, ctx, _dir) = circling_world("u35a", Circles::Thinking);
        app.chat.input = "Why did the chicken cross the road?".into();
        app.send_chat(&ctx);
        until_answered(&mut app, &ctx);
        assert_eq!(app.chat.error, None);
        let last = app.chat.turns.last().unwrap();
        assert_eq!(last.text, "Hello! I'm Bonsai, your AI assistant.");
        assert!(last.thought.starts_with("The person asks a classic joke."));
        assert_eq!(
            last.thought.matches("Wait, I will add a bit more.").count(),
            1
        );
        assert_eq!(
            app.chat.notice.as_deref(),
            Some(super::super::chat::THINKING_CIRCLED)
        );
        let asked = fake.requests_to("/v1/chat/completions");
        assert_eq!(asked.len(), 2, "asked once more");
        let first = asked[0].body.as_ref().unwrap();
        let again = asked[1].body.as_ref().unwrap();
        assert!(first.get("reasoning_effort").is_none() && first.get("presence_penalty").is_none());
        assert_eq!(again["reasoning_effort"], "none");
        assert_eq!(again["presence_penalty"], serde_json::json!(1.5));
        // the asking again sends no empty answer of the model's: the conversation is the person's message
        assert_eq!(
            again["messages"].as_array().unwrap().len(),
            first["messages"].as_array().unwrap().len()
        );

        // the next message thinks again (and is asked again once more)
        app.chat.input = "And the duck?".into();
        app.send_chat(&ctx);
        until_answered(&mut app, &ctx);
        let asked = fake.requests_to("/v1/chat/completions");
        assert_eq!(asked.len(), 4);
        assert!(asked[2]
            .body
            .as_ref()
            .unwrap()
            .get("reasoning_effort")
            .is_none());

        // the guard off: the thinking goes on until the person stops it
        app.set_stop_circles(false);
        app.chat.input = "And the goose?".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "a long thought", |a| {
            a.chat
                .turns
                .last()
                .is_some_and(|t| t.thought.matches("Wait, I will add").count() > 30)
        });
        assert!(app.chat.replying());
        app.chat.stop();
        assert_eq!(fake.requests_to("/v1/chat/completions").len(), 5);
    }

    /// I88 (C235): an answer that goes in circles is stopped and cut where it began to, and that is said; it is not
    /// asked for again, and Continue is not offered.
    #[cfg(unix)]
    #[test]
    fn an_answer_in_circles_is_stopped_where_it_began_to() {
        use crate::testkit::fake_ollama::Circles;
        let (fake, mut app, ctx, _dir) = circling_world("u35b", Circles::Answer);
        app.chat.input = "Why did the chicken cross the road?".into();
        app.send_chat(&ctx);
        until_answered(&mut app, &ctx);
        let last = app.chat.turns.last().unwrap();
        assert!(last.text.starts_with("The person asks a classic joke."));
        assert_eq!(last.text.matches("Wait, I will add a bit more.").count(), 1);
        assert!(!last.stopped && !app.chat.cut_off, "nothing to continue");
        assert_eq!(
            app.chat.notice.as_deref(),
            Some(super::super::chat::ANSWER_CIRCLED)
        );
        assert_eq!(fake.requests_to("/v1/chat/completions").len(), 1);
    }

    /// I46 (C204): with Ollama, the chat offers the tools of the MCP servers QuickAI runs, named by their server; a call
    /// is a card that waits for the person; allowed, the tool runs on its server and the model is told what it gave back,
    /// and answers with it. Always runs it without asking; Off takes it out of what is offered; Deny tells the model.
    #[cfg(unix)]
    #[test]
    fn p3_i46_with_ollama_a_tool_is_asked_for_allowed_run_and_answered_with() {
        let dir = scratch("u05");
        let Some(echo) = echo_server(&dir) else {
            return; // no Python on this computer to run the MCP server with
        };
        let fake = FakeOllama::start();
        fake.add_model("qwen3:4b", 2 * GB);
        fake.behave(|b| b.tools = ToolsBehave::Call);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[echo]);
        let ctx = egui::Context::default();
        start_with(&mut app, "qwen3:4b");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });

        // the first message starts the server, and waits for it
        app.chat.input = "hello".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the card that asks", |a| {
            last_call(a).is_some_and(|c| c.state == CallState::Asking)
        });
        let call = last_call(&app).unwrap().clone();
        assert_eq!((call.server.as_str(), call.tool.as_str()), ("echo", "say"));
        assert_eq!(call.arguments, "{\"words\":\"hello\"}");
        let asked = fake.requests_to("/v1/chat/completions");
        let tools = asked[0].body.as_ref().unwrap()["tools"].clone();
        let names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["echo_say", "echo_count"]);
        // nothing runs until the person says so
        std::thread::sleep(Duration::from_millis(200));
        frame(&mut app, &ctx);
        assert_eq!(last_call(&app).unwrap().state, CallState::Asking);
        assert_eq!(fake.requests_to("/v1/chat/completions").len(), 1);

        // allowed once: it runs, and the model answers with what it gave back
        let at = app.chat.turns.len() - 1;
        app.allow_call(at, 0, false);
        until(
            &mut app,
            &ctx,
            "the reply with what the tool gave back",
            |a| last_reply(a).is_some_and(|t| t.contains("HELLO!")),
        );
        assert_eq!(
            app.chat.turns[at].calls[0].state,
            CallState::Done("HELLO!".into())
        );
        let second = fake.requests_to("/v1/chat/completions")[1]
            .body
            .clone()
            .unwrap();
        let messages = second["messages"].as_array().unwrap();
        assert_eq!(
            messages[messages.len() - 2]["tool_calls"][0]["id"],
            "call_fake_1"
        );
        assert_eq!(messages[messages.len() - 1]["role"], "tool");
        assert_eq!(messages[messages.len() - 1]["content"], "HELLO!");
        assert_eq!(
            app.tool_permission("echo", "say"),
            Permission::Ask,
            "once is once"
        );

        // always: the next call runs without asking
        app.set_tool_permission("echo", "say", Permission::Always);
        app.chat.input = "again".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the reply, without asking", |a| {
            a.chat.turns.len() > at + 3 && last_reply(a).is_some_and(|t| t.contains("HELLO!"))
        });

        // denied: the model is told so, and goes on
        app.set_tool_permission("echo", "say", Permission::Ask);
        app.chat.input = "once more".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the card", |a| {
            last_call(a).is_some_and(|c| c.state == CallState::Asking)
        });
        let at = app.chat.turns.len() - 1;
        app.deny_call(at, 0);
        until(&mut app, &ctx, "the reply after a no", |a| {
            last_reply(a).is_some_and(|t| t.contains("did not allow"))
        });

        // off: what is off is not offered, and with every tool off the request has none
        app.set_tool_permission("echo", "say", Permission::Off);
        app.set_tool_permission("echo", "count", Permission::Off);
        let before = fake.requests_to("/v1/chat/completions").len();
        app.chat.input = "no tools".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "a plain reply", |a| {
            last_reply(a).is_some_and(|t| t.starts_with("Hello!"))
        });
        let plain = fake.requests_to("/v1/chat/completions")[before]
            .body
            .clone()
            .unwrap();
        assert!(plain.get("tools").is_none(), "{plain}");
        app.session.stop_blocking();
    }

    /// I100 (C245): with the Live traffic tab on, what QuickAI and an MCP server say is in it. What the server said when it
    /// started is kept, so it is there when the tab is turned on later, and again after a Start empties the tab; with the
    /// tab off, nothing said after that is kept.
    #[cfg(unix)]
    #[test]
    fn p3_i100_what_quickai_and_a_server_say_is_in_the_live_tab_from_the_servers_start() {
        let dir = scratch("i100");
        let Some(echo) = echo_server(&dir) else {
            return; // no Python on this computer to run the MCP server with
        };
        let mut app = app_with(&dir, "ollama", None, &[echo]);
        let ctx = egui::Context::default();
        let paths =
            |app: &App| -> Vec<String> { app.traffic.iter().map(|t| t.path.clone()).collect() };
        let hello = ["initialize", "notifications/initialized", "tools/list"];
        let run = |app: &mut App, words: &str| {
            let ticket = app
                .tools
                .call("echo", "say", json!({"words": words}))
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let (results, said) = app.tools.poll(app.enable_traffic_proxy);
                said.into_iter().for_each(|e| app.apply_traffic_event(e));
                if results.iter().any(|(t, _)| *t == ticket) {
                    return;
                }
                assert!(Instant::now() < deadline, "the tool never ran");
                std::thread::sleep(Duration::from_millis(10));
            }
        };

        app.start_tools(&ctx);
        until(&mut app, &ctx, "the server", |a| !a.tools.any_starting());
        run(&mut app, "in private");
        assert!(app.traffic.is_empty(), "shown with the tab off");

        // turned on: the start is there, what was said meanwhile is not, and what follows is
        app.enable_traffic_proxy = true;
        frame(&mut app, &ctx);
        assert_eq!(paths(&app), hello);
        assert!(
            app.traffic[0].response.contains("It offers: tools."),
            "{}",
            app.traffic[0].response
        );
        assert_eq!(app.traffic[2].response, "2 tools: say, count");
        run(&mut app, "hi");
        assert_eq!(paths(&app).last().map(String::as_str), Some("tools/call"));
        let last = app.traffic.back().unwrap();
        assert_eq!(
            (last.prompt.as_deref(), last.response.as_str()),
            (Some("Runs the tool say."), "HI!")
        );
        assert!(last
            .asked_whole
            .as_ref()
            .unwrap()
            .contains("\"words\": \"hi\""));
        assert!(last.done && last.ended.is_some());
        frame(&mut app, &ctx);
        assert_eq!(app.traffic.len(), 4, "said twice");

        // a new Start empties the tab, and the server, which goes on running, is in it again from its start
        app.traffic.clear();
        app.tools.say_hello_again();
        frame(&mut app, &ctx);
        assert_eq!(paths(&app), hello);
    }

    /// I52: Allow all tools on a card runs that call and every one after it without asking (Ask before a tool runs, off);
    /// a model that keeps asking for tools is stopped after 20 replies in a row, or as many as Tool calls in a row says,
    /// and with no limit it goes on.
    #[cfg(unix)]
    #[test]
    fn p3_i52_tools_run_without_asking_when_allowed_and_stop_at_the_limit_chosen() {
        let dir = scratch("u09");
        let Some(echo) = echo_server(&dir) else {
            return; // no Python on this computer to run the MCP server with
        };
        let fake = FakeOllama::start();
        fake.add_model("qwen3:4b", 2 * GB);
        fake.behave(|b| b.tools = ToolsBehave::Loop);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[echo]);
        let ctx = egui::Context::default();
        start_with(&mut app, "qwen3:4b");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });
        let calls = |a: &App| a.chat.turns.iter().map(|t| t.calls.len()).sum::<usize>();

        // the first call asks; Allow all tools runs it, and the ones after it run without a card, up to 20 in a row
        assert!(!app.tools_allow_all());
        app.chat.input = "hello".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the card that asks", |a| {
            last_call(a).is_some_and(|c| c.state == CallState::Asking)
        });
        let at = app.chat.turns.len() - 1;
        app.allow_all_tools(at);
        assert!(app.tools_allow_all());
        until(&mut app, &ctx, "the chat to stop at 20", |a| {
            a.chat.error.is_some()
        });
        let error = app.chat.error.clone().unwrap();
        assert!(error.contains("20 times in a row"), "{error}");
        assert!(error.contains("Tool calls in a row"), "{error}");
        assert_eq!(calls(&app), 20);
        assert!(app
            .chat
            .turns
            .iter()
            .flat_map(|t| t.calls.iter())
            .all(|c| matches!(c.state, CallState::Done(_))));

        // a limit of 3
        app.set_tool_rounds(Some(3));
        app.chat.input = "again".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the chat to stop at 3", |a| {
            a.chat.error.is_some()
        });
        assert!(app
            .chat
            .error
            .as_deref()
            .unwrap()
            .contains("3 times in a row"));
        assert_eq!(calls(&app), 23);

        // no limit: past the 20 of the default, and nothing stops it
        app.set_tool_rounds(None);
        app.chat.input = "once more".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "more than 21 replies with tools", |a| {
            a.chat.tool_rounds > 21
        });
        assert_eq!(app.chat.error, None);
        // Stop ends it, whether a reply comes or its tools run
        app.chat.stop();
        let rounds = app.chat.tool_rounds;
        for _ in 0..40 {
            frame(&mut app, &ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(app.chat.tool_rounds, rounds, "the chat went on after Stop");
        assert!(!app.chat.replying() && !app.chat.tools_waiting);
        app.session.stop_blocking();
    }

    /// I53 (C225): a reply the context cut off while the model asked for a tool (`finish_reason` `length`, the arguments
    /// cut in the middle of a string): the tool does not run, the chat stops and says that the context was full, and
    /// nothing more is asked, even with no limit of replies with tools. The next message sends the call back with `{}`
    /// for its arguments (an engine refuses a conversation whose arguments are not JSON), and the reply comes.
    #[cfg(unix)]
    #[test]
    fn p3_i53_a_tool_call_the_context_cut_off_does_not_run_and_the_chat_says_why() {
        let dir = scratch("u11");
        let Some(echo) = echo_server(&dir) else {
            return;
        };
        let fake = FakeOllama::start();
        fake.add_model("qwen3:4b", 2 * GB);
        fake.behave(|b| b.tools = ToolsBehave::CutOff);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[echo]);
        let ctx = egui::Context::default();
        start_with(&mut app, "qwen3:4b");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });
        app.set_tools_allow_all(true);
        app.set_tool_rounds(None);
        app.chat.input = "save the query".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the reply that was cut off", |a| {
            !a.chat.replying() && last_call(a).is_some()
        });
        let call = last_call(&app).unwrap().clone();
        assert_eq!(
            call.state,
            CallState::Failed(super::super::chat::CALL_CUT_OFF.to_string())
        );
        assert_eq!(call.ticket, None, "the tool ran");
        let notice = app.chat.notice.clone().expect("the chat says why");
        assert!(
            notice.contains("was asking for a tool when the context")
                && notice.contains("did not run"),
            "{notice}"
        );
        assert!(!app.chat.cut_off, "Continue is offered under a call");
        assert_eq!(app.chat.error, None);
        assert!(painted(&mut app, &ctx).contains("so the tool did not run"));
        // nothing more is asked
        let asked = fake.requests_to("/v1/chat/completions").len();
        for _ in 0..30 {
            frame(&mut app, &ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fake.requests_to("/v1/chat/completions").len(), asked);
        assert!(!app.chat.tools_waiting && !app.chat.replying());
        // the next message: the call goes back with `{}`, the model is told why it did not run, and it answers
        app.chat.input = "go on".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the reply", |a| {
            last_reply(a).is_some_and(|t| t.starts_with("Hello!"))
        });
        assert_eq!(app.chat.error, None);
        let sent = fake
            .requests_to("/v1/chat/completions")
            .last()
            .unwrap()
            .body
            .clone()
            .unwrap();
        let messages = sent["messages"].as_array().unwrap();
        let asking = messages
            .iter()
            .find(|m| m.get("tool_calls").is_some())
            .unwrap();
        assert_eq!(asking["tool_calls"][0]["function"]["arguments"], "{}");
        let answer = messages.iter().find(|m| m["role"] == "tool").unwrap();
        assert!(
            answer["content"].as_str().unwrap().contains("cut off"),
            "{answer}"
        );
        app.session.stop_blocking();
    }

    /// I54 (C225): a model that keeps asking for a tool with arguments that are not JSON: no call runs, the model is told
    /// why, and the chat stops after 3 such replies in a row and names the tool, even with no limit of replies with
    /// tools; then after as many as *Failures in a row* says (`app.tool_failures`).
    #[cfg(unix)]
    #[test]
    fn p3_i54_the_chat_stops_after_the_failures_in_a_row_chosen() {
        let dir = scratch("u12");
        let Some(echo) = echo_server(&dir) else {
            return;
        };
        let fake = FakeOllama::start();
        fake.add_model("qwen3:4b", 2 * GB);
        fake.behave(|b| b.tools = ToolsBehave::LoopBroken);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[echo]);
        let ctx = egui::Context::default();
        start_with(&mut app, "qwen3:4b");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });
        app.set_tools_allow_all(true);
        app.set_tool_rounds(None);
        let calls = |a: &App| a.chat.turns.iter().map(|t| t.calls.len()).sum::<usize>();

        app.chat.input = "hello".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the chat to stop at 3 failures", |a| {
            a.chat.error.is_some()
        });
        let error = app.chat.error.clone().unwrap();
        assert!(error.contains("failed 3 times in a row (say)"), "{error}");
        assert!(error.contains("Failures in a row"), "{error}");
        assert_eq!(calls(&app), 3);
        assert!(app.chat.turns.iter().flat_map(|t| t.calls.iter()).all(|c| {
            c.state == CallState::Failed(super::super::chat::CALL_NOT_JSON.to_string())
                && c.ticket.is_none()
        }));
        assert_eq!(fake.requests_to("/v1/chat/completions").len(), 3);

        // a limit of 1
        app.set_tool_failures(1);
        app.chat.input = "again".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the chat to stop at 1 failure", |a| {
            a.chat.error.is_some()
        });
        let error = app.chat.error.clone().unwrap();
        assert!(
            error.starts_with("A tool call of the model failed (say)"),
            "{error}"
        );
        assert_eq!(calls(&app), 4);
        app.session.stop_blocking();
    }

    /// I55 (C225): the engine fails each request after a tool ran (500): it is asked again twice, after a wait, with
    /// the tools and then without them; then the chat stops and says the engine's words, and nothing more is asked, even
    /// with no limit of replies with tools. (A failed request used to leave the reply before it last, whose calls were
    /// settled again and the reply asked for again, without end.)
    #[cfg(unix)]
    #[test]
    fn p3_i55_an_engine_that_keeps_failing_after_a_tool_ran_stops_the_chat_with_its_words() {
        let dir = scratch("u13");
        let Some(echo) = echo_server(&dir) else {
            return;
        };
        let fake = FakeOllama::start();
        fake.add_model("qwen3:4b", 2 * GB);
        fake.behave(|b| b.tools = ToolsBehave::Call);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[echo]);
        let ctx = egui::Context::default();
        start_with(&mut app, "qwen3:4b");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });
        app.set_tool_rounds(None);
        app.chat.input = "hello".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the card that asks", |a| {
            last_call(a).is_some_and(|c| c.state == CallState::Asking)
        });
        let route = "/v1/chat/completions";
        fake.behave(|b| {
            b.fail_next.insert(route.into(), (500, 100));
        });
        let before = fake.requests_to(route).len();
        let at = app.chat.turns.len() - 1;
        app.allow_call(at, 0, false);
        until(&mut app, &ctx, "the error", |a| a.chat.error.is_some());
        assert_eq!(app.chat.error.as_deref(), Some("injected failure"));
        assert!(matches!(last_call(&app).unwrap().state, CallState::Done(_)));
        assert_eq!(
            fake.requests_to(route).len() - before,
            6,
            "3 with the tools, 3 without"
        );
        for _ in 0..40 {
            frame(&mut app, &ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            fake.requests_to(route).len() - before,
            6,
            "the chat went on asking"
        );
        assert_eq!(app.chat.error.as_deref(), Some("injected failure"));
        assert!(!app.chat.replying() && !app.chat.tools_waiting);
        app.session.stop_blocking();
    }

    /// I47 (C204): an engine that refuses the tools (Ollama, for a model whose template has none) is asked again without
    /// them, and the chat says so under the conversation.
    #[cfg(unix)]
    #[test]
    fn p3_i47_an_engine_that_refuses_the_tools_is_asked_again_without_them() {
        let dir = scratch("u06");
        let Some(echo) = echo_server(&dir) else {
            return;
        };
        let fake = FakeOllama::start();
        fake.add_model("gemma3:270m", GB);
        fake.behave(|b| b.tools = ToolsBehave::Refuse);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[echo]);
        let ctx = egui::Context::default();
        start_with(&mut app, "gemma3:270m");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });
        app.chat.input = "hello".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the reply without tools", |a| {
            last_reply(a).is_some_and(|t| t.starts_with("Hello!"))
        });
        let notice = app.chat.notice.clone().expect("the chat says so");
        assert!(
            notice.contains("did not take the tools") && notice.contains("does not support tools"),
            "{notice}"
        );
        assert!(app.chat.error.is_none(), "{:?}", app.chat.error);
        let asked = fake.requests_to("/v1/chat/completions");
        assert_eq!(asked.len(), 2);
        assert!(asked[1].body.as_ref().unwrap().get("tools").is_none());
        app.session.stop_blocking();
    }

    /// I49 (C204): the MCP servers are one list, whatever the engine: what is added with Ollama is llama.cpp's field (its
    /// chat page has them too), and a server switched off in the chat's menu is off there.
    #[test]
    fn p3_i49_the_mcp_servers_are_one_list_whatever_the_engine() {
        let dir = scratch("u08");
        let mut app = app_with(&dir, "ollama", None, &[]);
        let ctx = egui::Context::default();
        assert!(app.mcp_list().is_empty());
        let wiki = Server {
            name: "wiki".into(),
            reach: mcp::Reach::Url {
                url: "https://mcp.deepwiki.com/mcp".into(),
                headers: BTreeMap::new(),
            },
            disabled: false,
        };
        app.set_mcp_text(mcp::to_text(std::slice::from_ref(&wiki)), &ctx);
        assert_eq!(app.mcp_list(), std::slice::from_ref(&wiki));
        assert_eq!(app.mcp_server_count(), Some(1));
        let file: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap())
                .unwrap();
        assert!(
            file["values"]["llamacpp.mcp_servers"]
                .as_str()
                .is_some_and(|t| t.contains("mcp.deepwiki.com")),
            "{file}"
        );
        // llama.cpp, chosen, has it in its field
        app.switch_engine("llamacpp");
        assert_eq!(app.engine, "llamacpp");
        assert_eq!(app.mcp_list(), std::slice::from_ref(&wiki));
        assert!(app
            .values
            .text("mcp_servers")
            .is_some_and(|t| t.contains("mcp.deepwiki.com")));
        // switched off (the chat's menu), it is kept and off, and counted out
        app.set_server_on("wiki", false, &ctx);
        assert!(app.mcp_list()[0].disabled);
        assert_eq!(app.mcp_server_count(), Some(0));
    }

    /// I50 (C204): what the person said of a tool is kept: a window started again knows it.
    #[test]
    fn p3_i50_what_the_person_said_of_a_tool_is_kept() {
        let dir = scratch("u09");
        let mut app = app_with(&dir, "llamacpp", None, &[]);
        assert_eq!(app.tool_permission("files", "write_file"), Permission::Ask);
        app.set_tool_permission("files", "write_file", Permission::Off);
        app.set_tool_permission("files", "read_text_file", Permission::Always);
        let again = App::build(
            Settings::load_from(&dir.join("settings.json")),
            build_registry(&ConfigDirs::default()),
            16 * GB,
            Vec::new(),
            Some(dir.join("settings.json")),
        );
        assert_eq!(
            again.tool_permission("files", "write_file"),
            Permission::Off
        );
        assert_eq!(
            again.tool_permission("files", "read_text_file"),
            Permission::Always
        );
        assert_eq!(
            again.tool_permission("files", "list_directory"),
            Permission::Ask
        );
        // and Ask again takes it out of what is kept
        app.set_tool_permission("files", "write_file", Permission::Ask);
        assert!(!app
            .stored
            .tool_permissions()
            .contains_key("files.write_file"));
    }

    /// I51 (C203, C204): while the model runs, the panel at the right is Connect an app (with Ollama's own address), and
    /// the chat's box has Tools with how many servers are on, whose menu lists them.
    #[cfg(unix)]
    #[test]
    fn p3_i51_while_it_runs_the_panel_is_connect_an_app_and_the_box_has_tools() {
        let dir = scratch("u10");
        let Some(echo) = echo_server(&dir) else {
            return;
        };
        let fake = FakeOllama::start();
        fake.add_model("qwen3:4b", 2 * GB);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[echo]);
        // Ollama's program is there (a file is all the window looks for): the page is the model's, not the installer
        std::fs::write(dir.join("ollama"), "").unwrap();
        app.binary = dir.join("ollama");
        app.models = vec![crate::models::ModelEntry {
            filename: "qwen3:4b".into(),
            path: std::path::PathBuf::new(),
            display: "qwen3:4b".into(),
            note: String::new(),
            bundled: false,
            size_bytes: 2 * GB,
            companions: Vec::new(),
            mode: None,
        }];
        app.selected = 0;
        let ctx = egui::Context::default();
        let stopped = painted(&mut app, &ctx);
        assert!(stopped.contains("How it runs"), "{stopped}");
        start_with(&mut app, "qwen3:4b");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });
        until(&mut app, &ctx, "the server to be ready", |a| {
            matches!(a.tools.status.get("echo"), Some(ServerStatus::Ready(_)))
        });
        let running = painted(&mut app, &ctx);
        for text in [
            "Connect an app",
            "http://127.0.0.1",
            "Ollama API",
            "MCP servers",
            "1 on",
        ] {
            assert!(running.contains(text), "{text}: {running}");
        }
        // the wrench of the chat's box has the one server that is on in its corner
        let servers = app.mcp_list();
        assert_eq!(
            app.tools_badge(&servers),
            Some(Badge {
                count: 1,
                failed: false
            })
        );
        app.session.stop_blocking();
    }

    /// A file dropped on the window, as egui-winit gives it.
    #[cfg(unix)]
    #[derive(Debug)]
    struct Dropped(std::path::PathBuf);

    #[cfg(unix)]
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }

    /// What one frame of the whole window draws, as text, with `input` given to it.
    #[cfg(unix)]
    fn painted_with(
        app: &mut App,
        ctx: &egui::Context,
        input: impl FnOnce(&mut egui::RawInput),
    ) -> String {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(980.0, 680.0),
            )),
            ..Default::default()
        };
        input(&mut raw);
        let mut output = ctx.run_ui(raw, |ui| app.show_window(ui));
        output.textures_delta.clear();
        fn walk(shape: &egui::epaint::Shape, into: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, into)),
                egui::epaint::Shape::Text(t) => into.push(t.galley.text().to_string()),
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut texts);
        }
        texts.join("\n")
    }

    /// I59 (C226, D1, B): while files are dragged over the window the chat says what a drop does; dropped, a picture goes
    /// with the next message with its preview, a text file goes into the box, and a folder is said and not looked into.
    /// The picture goes to the engine with the words. Text pasted that is longer than a message takes is said, and not
    /// put in the box.
    #[cfg(unix)]
    #[test]
    fn p3_i59_files_dropped_on_the_chat_go_with_the_next_message_and_a_folder_is_said() {
        let dir = scratch("u14");
        let fake = FakeOllama::start();
        fake.add_model("gemma3:4b", 2 * GB);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[]);
        std::fs::write(dir.join("ollama"), "").unwrap();
        app.binary = dir.join("ollama");
        app.models = vec![crate::models::ModelEntry {
            filename: "gemma3:4b".into(),
            path: std::path::PathBuf::new(),
            display: "gemma3:4b".into(),
            note: "vision".into(),
            bundled: false,
            size_bytes: 2 * GB,
            companions: Vec::new(),
            mode: None,
        }];
        app.selected = 0;
        let ctx = egui::Context::default();
        start_with(&mut app, "gemma3:4b");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });

        let hovered = painted_with(&mut app, &ctx, |raw| {
            raw.hovered_files.push(egui::HoveredFile::default())
        });
        assert!(hovered.contains("Drop to add to your message"), "{hovered}");

        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            80,
            40,
            image::Rgba([9, 99, 199, 255]),
        ))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        std::fs::write(dir.join("chart.png"), png.get_ref()).unwrap();
        std::fs::write(dir.join("notes.txt"), "buy milk\n").unwrap();
        std::fs::create_dir_all(dir.join("photos")).unwrap();
        let dropped = ["chart.png", "notes.txt", "photos"].map(|n| dir.join(n));
        painted_with(&mut app, &ctx, |raw| {
            for path in &dropped {
                raw.dropped_files
                    .push(std::sync::Arc::new(Dropped(path.clone())));
            }
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while !app.chat.reading.is_empty() {
            assert!(
                Instant::now() < deadline,
                "what was dropped is still being read"
            );
            std::thread::sleep(Duration::from_millis(10));
            painted_with(&mut app, &ctx, |_| {});
        }
        let shown = painted_with(&mut app, &ctx, |_| {});
        assert_eq!(app.chat.pictures.len(), 1);
        assert_eq!(app.chat.pictures[0].name, "chart.png");
        assert_eq!(
            app.chat.pictures[0].preview.0.as_ref().map(|t| t.size()),
            Some([128, 64]),
            "the preview keeps the picture's shape"
        );
        assert_eq!(app.chat.input, "notes.txt:\n```\nbuy milk\n```");
        assert!(
            shown.contains("photos is a folder: add the files in it, not the folder."),
            "{shown}"
        );
        assert!(
            !shown.contains("may not see pictures"),
            "the model says vision: {shown}"
        );

        // a paste longer than a message takes is said, and the box is as it was
        ctx.memory_mut(|m| m.request_focus(egui::Id::new("chat_input")));
        painted_with(&mut app, &ctx, |_| {});
        let long = "x".repeat(300 * 1024);
        let said = painted_with(&mut app, &ctx, |raw| {
            raw.events.push(egui::Event::Paste(long.clone()))
        });
        assert_eq!(app.chat.input, "notes.txt:\n```\nbuy milk\n```");
        assert!(said.contains("too long to paste"), "{said}");

        // sent, the words and the picture are one message, and the notes are gone
        app.chat.input = "What is in the chart?".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the reply", |a| last_reply(a).is_some());
        assert!(app.chat.given_notes.is_empty());
        let asked = fake.requests_to("/v1/chat/completions");
        let content = asked[0].body.as_ref().unwrap()["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["content"]
            .clone();
        assert_eq!(content[0]["text"], "What is in the chart?");
        let url = content[1]["image_url"]["url"].as_str().unwrap();
        assert!(
            url.starts_with("data:image/png;base64,iVBORw0KGgo"),
            "{}",
            &url[..40]
        );
        // the message shows the picture small over its words
        assert_eq!(app.chat.turns[0].pictures.len(), 1);
        assert!(app.chat.turns[0].pictures[0].preview.0.is_some());
        app.session.stop_blocking();
    }

    #[test]
    fn a_tool_is_named_by_its_server_and_itself_in_the_letters_a_function_may_have() {
        assert_eq!(tool_name("files", "read_text_file"), "files_read_text_file");
        assert_eq!(tool_name("my server", "do.it"), "my_server_do_it");
        assert_eq!(tool_name("a", &"x".repeat(80)).len(), 64);
    }

    #[test]
    fn a_long_text_is_cut_with_an_ellipsis() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut("abcdef", 3), "abc…");
    }

    /// I60 (C227): with Auto-compact on, a long run of tool calls after one message makes room as it goes. What the older
    /// calls gave is left out of what is sent first (the last three stay whole, and the chat still has each); when that
    /// is not enough, the earlier steps are summarized, and the model reads the message again before the last steps.
    /// Room is made from the share of the context chosen.
    #[cfg(unix)]
    #[test]
    fn p3_i60_a_long_run_of_tool_calls_makes_room_as_it_goes() {
        use super::super::chat::{Dialect, RESULT_LEFT_OUT};
        use super::super::compact::{Capability, RunFacts, SUMMARY_ASK};
        let dir = scratch("u15");
        let fake = FakeOllama::start();
        fake.add_model("qwen3:4b", 2 * GB);
        let mut app = app_with(&dir, "ollama", Some(fake.port()), &[]);
        let ctx = egui::Context::default();
        start_with(&mut app, "qwen3:4b");
        until(&mut app, &ctx, "Ollama to run", |a| {
            a.session.state() == ServerState::Running
        });
        let (port, model) = app.chat_target().unwrap();
        app.chat.run_facts = Some(RunFacts {
            port,
            model,
            dialect: Dialect::Ollama,
            context: Some(4096),
            asked_again: true,
            ..RunFacts::default()
        });
        app.set_capability(Capability::AutoCompact, true);
        let step = |i: usize, text: String, gave: String| {
            let mut t = Turn::said(false, text);
            t.calls.push(ToolCall {
                id: format!("call_{i}"),
                name: "jq_set_query".into(),
                server: "jq".into(),
                tool: "set_query".into(),
                arguments: "{\"query\":\".items\"}".into(),
                state: CallState::Done(gave),
                open: false,
                ticket: None,
                left_out: false,
                media: Vec::new(),
            });
            t
        };
        let replies = || fake.requests_to("/v1/chat/completions");
        let wait = |app: &mut App, what: &str, done: &dyn Fn(&App) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while !done(app) {
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {what}: {:?}",
                    app.chat.error
                );
                frame(app, &ctx);
                app.poll_capabilities(&ctx);
                std::thread::sleep(Duration::from_millis(10));
            }
        };

        // eight steps that each got 2000 characters back take more than 75% of the 4096 tokens: what the first five
        // gave is left out, which is room enough, and nothing is summarized
        app.chat
            .turns
            .push(Turn::said(true, "Show what jq can do."));
        for i in 0..8 {
            app.chat
                .turns
                .push(step(i, format!("Step {i}."), "x".repeat(2000)));
        }
        assert!(app.needs_room());
        app.ask_for_reply(&ctx);
        wait(&mut app, "the reply", &|a: &App| {
            !a.chat.replying() && a.chat.turns.len() == 10
        });
        assert_eq!(app.chat.error, None);
        assert!(app.chat.summary.is_none());
        let left: Vec<bool> = app.chat.turns[1..9]
            .iter()
            .map(|t| t.calls[0].left_out)
            .collect();
        assert_eq!(left, [true, true, true, true, true, false, false, false]);
        assert!(
            matches!(&app.chat.turns[1].calls[0].state, CallState::Done(gave) if gave.len() == 2000),
            "the chat still has what it gave"
        );
        assert_eq!(replies().len(), 1, "nothing was asked but the reply");
        let sent = replies()[0].body.clone().unwrap();
        let gave: Vec<String> = sent["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(gave.len(), 8);
        assert!(gave[..5].iter().all(|g| g == RESULT_LEFT_OUT), "{gave:?}");
        assert!(gave[5..].iter().all(|g| g.len() == 2000));

        // twelve steps whose own words are long (what their tools gave is short) fit under 75%, but not under the 50%
        // chosen: the first steps are summarized, and the model reads the message again before the last ones
        app.chat.new_conversation();
        app.chat
            .turns
            .push(Turn::said(true, "Show more of what jq can do."));
        for i in 0..12 {
            app.chat.turns.push(step(
                i,
                format!("Step {i}: {}", "y".repeat(600)),
                "ok".into(),
            ));
        }
        assert!(!app.needs_room());
        app.set_auto_compact_at(50);
        assert_eq!(app.stored.auto_compact_at(), 50);
        assert!(app.needs_room());
        app.ask_for_reply(&ctx);
        wait(&mut app, "the summary, then the reply", &|a: &App| {
            !a.chat.replying() && a.chat.summary.is_some() && a.chat.turns.len() == 14
        });
        assert_eq!(app.chat.error, None);
        let upto = app.chat.summary.as_ref().unwrap().upto;
        assert!(
            upto > 1 && upto < 13 && !app.chat.turns[upto].from_person,
            "{upto}"
        );
        let asked = replies();
        assert_eq!(asked.len(), 3, "the summary, then the reply");
        // the summary is asked for the message and the first steps, and the reply after it
        let summary = asked[1].body.clone().unwrap();
        let messages = summary["messages"].as_array().unwrap();
        assert_eq!(messages[0]["content"], "Show more of what jq can do.");
        assert_eq!(messages.last().unwrap()["content"], SUMMARY_ASK);
        let ids = |m: &[serde_json::Value]| -> Vec<String> {
            m.iter()
                .filter(|m| m["role"] == "tool")
                .map(|m| m["tool_call_id"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(ids(messages).len(), upto - 1);
        let reply = asked[2].body.clone().unwrap();
        let messages = reply["messages"].as_array().unwrap();
        assert_eq!(messages[0]["role"], "system");
        assert!(
            messages[0]["content"].as_str().unwrap().contains("Bonsai"),
            "the summary is read"
        );
        assert_eq!(
            (
                messages[1]["role"].as_str(),
                messages[1]["content"].as_str()
            ),
            (Some("user"), Some("Show more of what jq can do."))
        );
        let kept: Vec<String> = (upto - 1..12).map(|i| format!("call_{i}")).collect();
        assert_eq!(ids(messages), kept);
        app.session.stop_blocking();
    }

    /// I61 (C229): a picture a tool gives reaches a model that reads pictures. The next request has the tool message, as
    /// text that says the picture is shown below, then a message of its own that carries the picture as the tool gave it
    /// (its bytes and its kind exactly), under the words that name the tool and the call. The tool's card shows the
    /// picture, and says it goes to the model.
    #[cfg(unix)]
    #[test]
    fn p3_i61_a_picture_a_tool_gives_reaches_a_model_that_reads_pictures() {
        let Some((fake, mut app, ctx, dir)) = picture_world("c229-i61", true, ToolsBehave::Call)
        else {
            return; // no Python on this computer to run the MCP server with
        };
        app.chat.input = "please look at the screen".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the reply with what the tool gave", |a| {
            last_reply(a).is_some_and(|t| t.contains("The tool said"))
        });
        let asked = fake.requests_to("/v1/chat/completions");
        let second = asked[1].body.clone().unwrap();
        let messages = second["messages"].as_array().unwrap();
        let roles: Vec<&str> = messages
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["user", "assistant", "tool", "user"], "{second}");
        let tool = messages[1]["tool_calls"][0]["function"]["name"]
            .as_str()
            .unwrap();
        assert_eq!(
            messages[2]["content"],
            "[picture 1: shown below]\nScreenshot, 2x2 pixels, origin top-left."
        );
        let parts = messages[3]["content"].as_array().unwrap();
        assert_eq!(parts[0]["text"], super::super::chat::MEDIA_LEAD);
        assert_eq!(
            parts[1]["text"],
            format!("Picture 1, from {tool} (call call_fake_1):")
        );
        let url = parts[2]["image_url"]["url"].as_str().unwrap();
        let (head, data) = url.split_once(',').unwrap();
        assert_eq!(head, "data:image/png;base64");
        assert_eq!(
            super::super::chat::base64_decoded(data).unwrap(),
            std::fs::read(dir.join("shot.png")).unwrap(),
            "the picture's bytes, as the tool gave them"
        );
        // the person sees it on the card, and that it went to the model
        let at = app.chat.turns.len() - 2;
        app.chat.turns[at].calls[0].open = true;
        let painted = painted(&mut app, &ctx);
        assert!(painted.contains("1 picture"), "{painted}");
        assert!(
            painted.contains("Its pictures go to the model"),
            "{painted}"
        );
        assert_eq!(app.chat.notice, None);
        // the message that carries the picture is never a turn: the reply asked for again is asked with the same
        // messages, and the person's message, taken back to be changed, is theirs alone
        let before = fake.requests_to("/v1/chat/completions").len();
        app.regenerate_chat(&ctx);
        until(&mut app, &ctx, "the reply asked for again", |a| {
            fake.requests_to("/v1/chat/completions").len() > before
                && last_reply(a).is_some_and(|t| t.contains("The tool said"))
        });
        let again = fake.requests_to("/v1/chat/completions")[before]
            .body
            .clone()
            .unwrap();
        assert_eq!(again["messages"], second["messages"]);
        app.edit_last_message();
        assert_eq!(app.chat.input, "please look at the screen");
        assert!(app.chat.turns.is_empty(), "{:#?}", app.chat.turns);
        app.session.stop_blocking();
    }

    /// I63b (C229): with a model that does not read pictures, the picture a tool gave is not sent: the tool message says so
    /// and why, no message carries it, and the chat tells the person.
    #[cfg(unix)]
    #[test]
    fn p3_i63b_the_chat_says_a_picture_was_not_sent_to_a_model_that_does_not_read_pictures() {
        let Some((fake, mut app, ctx, _dir)) = picture_world("c229-i63", false, ToolsBehave::Call)
        else {
            return;
        };
        app.chat.input = "please look at the screen".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the reply with what the tool gave", |a| {
            last_reply(a).is_some_and(|t| t.contains("The tool said"))
        });
        let second = fake.requests_to("/v1/chat/completions")[1]
            .body
            .clone()
            .unwrap();
        assert!(!second.to_string().contains("image_url"), "{second}");
        let messages = second["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(
            messages[2]["content"],
            "[picture 1, not sent: this model does not read pictures]\nScreenshot, 2x2 pixels, origin top-left."
        );
        let notice = app.chat.notice.clone().unwrap_or_default();
        assert!(notice.contains("was not sent"), "{notice}");
        app.session.stop_blocking();
    }

    /// I64 (C229): a model that asks for a screenshot again and again stops at the limit of replies with tools, counted
    /// from the person's last message: the messages that carry the pictures are not the person's and count for nothing.
    /// Each request carries the pictures of the newest calls (two or three: they are let go two at a time).
    #[cfg(unix)]
    #[test]
    fn p3_i64_a_model_that_keeps_asking_for_pictures_stops_at_the_limit_of_tool_calls() {
        let Some((fake, mut app, ctx, _dir)) = picture_world("c229-i64", true, ToolsBehave::Loop)
        else {
            return;
        };
        app.set_tool_rounds(Some(4));
        let calls = |a: &App| a.chat.turns.iter().map(|t| t.calls.len()).sum::<usize>();
        app.chat.input = "keep watching".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the chat to stop at 4", |a| {
            a.chat.error.is_some()
        });
        assert!(
            app.chat
                .error
                .as_deref()
                .unwrap()
                .contains("4 times in a row"),
            "{:?}",
            app.chat.error
        );
        assert_eq!(calls(&app), 4);
        let last = fake
            .requests_to("/v1/chat/completions")
            .last()
            .unwrap()
            .body
            .clone()
            .unwrap();
        // the last request answered three calls: the pictures of all three go (two are let go with the fourth)
        assert_eq!(
            last.to_string().matches("\"type\":\"image_url\"").count(),
            3,
            "{last}"
        );
        assert!(!last.to_string().contains("no longer sent"), "{last}");
        // the person's next message begins a new count
        app.chat.input = "go on".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the chat to stop again", |a| {
            a.chat.error.is_some() && calls(a) == 8
        });
        app.session.stop_blocking();
    }

    /// I70 (C229): a chat kept on this computer holds no picture a tool gave (no base64, no data address), and it opens
    /// again as it was written.
    #[cfg(unix)]
    #[test]
    fn p3_i70_a_kept_chat_holds_no_picture_a_tool_gave_and_opens_again() {
        let Some((_fake, mut app, ctx, dir)) = picture_world("c229-i70", true, ToolsBehave::Call)
        else {
            return;
        };
        app.set_keep_chats(true);
        app.chat.input = "please look at the screen".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the reply with what the tool gave", |a| {
            last_reply(a).is_some_and(|t| t.contains("The tool said"))
        });
        app.keep_conversation();
        let id = app.chat.saved_id.clone().expect("kept");
        let data = std::path::PathBuf::from(app.data_dir_override.clone().unwrap());
        let kept = std::fs::read_to_string(crate::chats::folder(&data).join(format!("{id}.json")))
            .unwrap();
        let png = std::fs::read(dir.join("shot.png")).unwrap();
        let coded = super::super::chat::base64(&png);
        assert!(!kept.contains(&coded[..12]), "{kept}");
        assert!(!kept.contains("data:image"), "{kept}");
        assert!(!kept.contains('\u{FFFC}'), "{kept}");
        app.begin_new_chat();
        app.open_kept_chat(&id);
        assert_eq!(app.chat.turns[0].text, "please look at the screen");
        assert!(app
            .chat
            .turns
            .last()
            .unwrap()
            .text
            .contains("The tool said"));
        app.session.stop_blocking();
    }

    /// I71 (C229): an engine that refuses a request because of the picture a tool gave (llama.cpp without a projector)
    /// is said in its own words, with that the request carried a picture; the chat does not ask again without the tools,
    /// as if they were the trouble.
    #[cfg(unix)]
    #[test]
    fn p3_i71_an_engine_that_refuses_a_tools_picture_is_said_and_not_asked_again_without_tools() {
        let Some((fake, mut app, ctx, _dir)) = picture_world("c229-i71", true, ToolsBehave::Call)
        else {
            return;
        };
        fake.behave(|b| b.refuse_pictures = true);
        app.chat.input = "please look at the screen".into();
        app.send_chat(&ctx);
        until(&mut app, &ctx, "the error", |a| a.chat.error.is_some());
        let error = app.chat.error.clone().unwrap();
        assert!(error.contains("image input is not supported"), "{error}");
        assert!(
            error.contains("carried pictures or sounds a tool gave"),
            "{error}"
        );
        let asked = fake.requests_to("/v1/chat/completions");
        // the first, then the one with the picture and its two tries after a wait (a 500 may pass): all with the tools
        assert_eq!(asked.len(), 4, "{asked:#?}");
        assert!(asked
            .iter()
            .all(|r| r.body.as_ref().is_some_and(|b| b.get("tools").is_some())));
        assert!(
            !app.chat
                .notice
                .as_deref()
                .unwrap_or_default()
                .contains("did not take the tools"),
            "{:?}",
            app.chat.notice
        );
        app.session.stop_blocking();
    }

    /// I75 (C229), by hand, with a real engine that runs a model reading pictures or hearing sounds: QuickAI's own MCP
    /// client calls a server in Python that gives the file `QUICKAI_REAL_MEDIA` (a picture, a sound or a PDF file); the
    /// run is asked what its model takes, and the chat's request, with what the tool gave, goes to the engine on
    /// `QUICKAI_REAL_CHAT_PORT` for the model `QUICKAI_REAL_MODEL` (any name for llama-server); the answer says
    /// `QUICKAI_REAL_MEDIA_SAYS`, which is in the file.
    #[cfg(unix)]
    #[test]
    #[ignore = "manual: a real engine (QUICKAI_REAL_CHAT_PORT) and a file (QUICKAI_REAL_MEDIA, QUICKAI_REAL_MEDIA_SAYS)"]
    fn p3_i75_a_real_engine_reads_what_a_tool_gave() {
        use super::super::chat::{spawn_reply_with_tools, ChatEvent, Options};
        let (Ok(port), Ok(file), Ok(says)) = (
            std::env::var("QUICKAI_REAL_CHAT_PORT"),
            std::env::var("QUICKAI_REAL_MEDIA"),
            std::env::var("QUICKAI_REAL_MEDIA_SAYS"),
        ) else {
            panic!("set QUICKAI_REAL_CHAT_PORT, QUICKAI_REAL_MEDIA and QUICKAI_REAL_MEDIA_SAYS");
        };
        let port: u16 = port.parse().unwrap();
        // the model the engine is asked for: llama-server takes any name, Ollama the one it loads
        let model = std::env::var("QUICKAI_REAL_MODEL").unwrap_or_else(|_| "m".to_string());
        let dir = scratch("c229-i75");
        let script = dir.join("give.py");
        std::fs::write(
            &script,
            r#"import base64, json, sys
path = sys.argv[1]
data = base64.b64encode(open(path, "rb").read()).decode()
end = path.lower().rsplit(".", 1)[-1]
kind = {"jpg": "image/jpeg", "jpeg": "image/jpeg", "png": "image/png", "wav": "audio/wav", "mp3": "audio/mpeg", "pdf": "application/pdf"}[end]
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    if m["method"] == "initialize":
        r = {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "give"}}
    elif m["method"] == "tools/list":
        r = {"tools": [{"name": "look", "description": "Gives the file", "inputSchema": {"type": "object"}}]}
    elif kind.startswith("image/"):
        r = {"content": [{"type": "image", "data": data, "mimeType": kind}, {"type": "text", "text": "A screenshot."}]}
    elif kind.startswith("audio/"):
        r = {"content": [{"type": "audio", "data": data, "mimeType": kind}, {"type": "text", "text": "A recording."}]}
    else:
        r = {"content": [{"type": "resource", "resource": {"uri": "file:///" + path.rsplit("/", 1)[-1], "mimeType": kind, "blob": data}}]}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#,
        )
        .unwrap();
        let server = Server {
            name: "give".into(),
            reach: mcp::Reach::Command {
                command: "python3".into(),
                args: vec![script.display().to_string(), file.clone()],
                env: BTreeMap::new(),
            },
            disabled: false,
        };
        let mut client = Client::start(&server).unwrap();
        let output = client.call("look", &json!({})).unwrap();
        let facts = super::super::compact::probe(port, &model);
        let options = Options {
            tool_media: super::super::chat::MediaPolicy {
                pictures: facts.vision.unwrap_or(false),
                sounds: facts.audio.unwrap_or(false),
                keep: 2,
            },
            dialect: facts.dialect,
            ..Options::default()
        };
        eprintln!(
            "the run takes pictures: {:?}, sounds: {:?}",
            facts.vision, facts.audio
        );
        let mut reply = Turn::said(false, "");
        reply.calls.push(ToolCall {
            id: "call_0".into(),
            name: "give_look".into(),
            server: "give".into(),
            tool: "look".into(),
            arguments: "{}".into(),
            state: CallState::Done(output.text),
            open: false,
            ticket: None,
            left_out: false,
            media: output.media,
        });
        let turns = vec![
            Turn::said(
                true,
                "Use the tool, then tell me exactly what the code or number in what it gave is.",
            ),
            reply,
        ];
        let offered = Some(
            json!([{"type": "function", "function": {"name": "give_look",
            "description": "Gives the file", "parameters": {"type": "object", "properties": {}}}}]),
        );
        let started = std::time::Instant::now();
        let (rx, _cancel) = spawn_reply_with_tools(port, model, options, turns, offered, || {});
        let mut text = String::new();
        loop {
            match rx
                .recv_timeout(Duration::from_secs(900))
                .expect("an answer within 15 minutes")
            {
                ChatEvent::Text(piece) => text.push_str(&piece),
                ChatEvent::Usage { prompt, .. } => eprintln!("prompt tokens: {prompt}"),
                ChatEvent::Done => break,
                ChatEvent::Failed(why) | ChatEvent::TooLong { why, .. } => {
                    panic!("the engine failed: {why}")
                }
                _ => {}
            }
        }
        eprintln!("answered in {:?}: {text}", started.elapsed());
        assert!(text.contains(&says), "the answer: {text}");
    }
}
