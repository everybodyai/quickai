//! Persists the last-used model/port/context-size/GPU-layers across runs, as
//! a small JSON file in the OS config dir (so it survives even though a
//! packaged build's own directory may be read-only, e.g. inside an AppImage).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use quickai_core::registry::Engine;
use quickai_core::value::Value;
use serde::{Deserialize, Serialize};

/// Where the chosen engine is kept: `values."app.engine"`.
pub const ENGINE_KEY: &str = "app.engine";

/// The engine a file with no choice in it means.
pub const DEFAULT_ENGINE: &str = "llamacpp";

/// Where the id of the active configuration is kept: `values."app.configuration"`, absent while it is
/// the Default (docs/configurations.md, section 6), so that the file of a person who does not use
/// configurations is what it always was.
pub const ACTIVE_CONFIGURATION_KEY: &str = "app.configuration";

/// Where the hashes of the documents the person said may run a program are kept:
/// `values."app.confirmed_engines"`, a list of texts.
pub const CONFIRMED_ENGINES_KEY: &str = "app.confirmed_engines";

/// The computers the models can run on besides this one (WP4.27).
pub const REMOTES_KEY: &str = "app.remotes";

/// The one of them the models run on now; absent for this computer.
pub const RUNNER_KEY: &str = "app.runner";

/// Whether QuickAI sets up other computers and runs configurations there (WP4.33); absent, it does, `false` when
/// the person switched it off in Settings.
pub const REMOTE_SETUP_KEY: &str = "app.remote_setup";

/// Whether the window has a Terminal tab for the computer QuickAI sets up that is shown (C228); absent, it has not:
/// the person turns it on in Settings.
pub const REMOTE_TERMINAL_KEY: &str = "app.remote_terminal";

/// The configuration last used on this computer while other computers were chosen in between (C228): the window comes
/// back to it when this computer is chosen again. Absent until the person chose one here.
pub const HERE_CONFIGURATION_KEY: &str = "app.here_configuration";

/// The conversations of the Chat tab are kept on this computer (WP4.28); absent, they are not.
pub const KEEP_CHATS_KEY: &str = "app.keep_chats";
/// The key under which a first conversation is remembered: the last step of Getting started is done.
pub const SAID_HELLO_KEY: &str = "app.said_hello";
/// Where the Jinson that was downloaded from the sidebar is (C247); absent until it was.
pub const JINSON_KEY: &str = "app.jinson";

/// What the telemetry of 0.2.1 to 0.2.5 kept in the settings: the level chosen and the version of what it collected
/// that the person answered about. Telemetry is gone (C202); `forget_telemetry` takes them out.
const TELEMETRY_KEYS: [&str; 2] = ["app.telemetry_level", "app.telemetry_asked"];

/// The tab the window shows under the model (`chat`, `log` or `live`); absent, the chat (UI v2).
pub const TAB_KEY: &str = "app.tab";

/// The sides of the main window the person put away (UI v3): the sidebar, the panel at the right; absent, shown.
pub const SIDEBAR_HIDDEN_KEY: &str = "app.sidebar_hidden";
pub const PANEL_HIDDEN_KEY: &str = "app.panel_hidden";

/// How the person chose the model to run (`light`, `balanced`, `long` or `custom`): kept as the choice, so that another
/// model is run the same way with its own numbers; absent, nothing was chosen yet.
pub const RUN_CHOICE_KEY: &str = "app.run_choice";

/// Whether what the window holds is a configuration with no name (C213): another
/// model was picked than the one the configuration in use names, which is left as it was saved; `app.configuration` is
/// still the one it came from. Absent, it is the named one.
pub const CONFIGURATION_UNNAMED_KEY: &str = "app.configuration_unnamed";

/// Where the person's MCP servers are kept: llama.cpp's field (its chat page is given them), read and written by the
/// window whatever the engine, since QuickAI's own chat uses them with every engine (C204).
pub const MCP_SERVERS_KEY: &str = "llamacpp.mcp_servers";

/// What the person said of each tool of an MCP server, `<server>.<tool>` to `always` or `off`; a tool not in it is asked
/// about each time (C204).
pub const TOOL_PERMISSIONS_KEY: &str = "app.tool_permissions";
/// Whether a tool the person left at Ask runs without asking (`true`); absent, QuickAI asks each time.
pub const TOOLS_ALLOW_ALL_KEY: &str = "app.tools_allow_all";
/// How many replies in a row may use tools after one message of the person's before the chat waits for them; 0 is no
/// limit, absent is `DEFAULT_TOOL_ROUNDS`.
pub const TOOL_ROUNDS_KEY: &str = "app.tool_rounds";
/// The replies in a row that may use tools, unless the person chose otherwise.
pub const DEFAULT_TOOL_ROUNDS: u32 = 20;
/// How many replies in a row may end with each of their tool calls failed before the chat stops and says so (C225),
/// whatever Tool calls in a row allows; absent is `DEFAULT_TOOL_FAILURES`. There is no "no limit": a model that keeps
/// asking for a tool that fails the same way would go on alone.
pub const TOOL_FAILURES_KEY: &str = "app.tool_failures";
/// The failed replies in a row the chat goes on after, unless the person chose otherwise.
pub const DEFAULT_TOOL_FAILURES: u32 = 3;
/// How many of the newest tool calls that gave pictures or sounds have them sent to the model with each request (C229);
/// the older are named and no longer sent. Absent is `DEFAULT_TOOL_MEDIA_KEPT`.
pub const TOOL_MEDIA_KEPT_KEY: &str = "app.tool_media_kept";
/// The tool calls whose pictures and sounds are sent, unless the person chose otherwise.
pub const DEFAULT_TOOL_MEDIA_KEPT: usize = 2;
/// The capabilities of the chat (How it runs, Capabilities): Auto-compact summarizes the earlier messages when the
/// conversation nears the end of the context (`true`; absent, off); Thinking is `true` or `false` once the person chose
/// (absent, as the model runs); Show thinking shows what a model thought, folded above its answer (`true`; absent, off).
pub const AUTO_COMPACT_KEY: &str = "app.auto_compact";
/// The share of the context, in percent, from which Auto-compact makes room: a request reckoned to take more of it waits
/// for the room (absent, `DEFAULT_AUTO_COMPACT_AT`), between `AUTO_COMPACT_LEAST` and `AUTO_COMPACT_MOST`.
pub const AUTO_COMPACT_AT_KEY: &str = "app.auto_compact_at";
pub const DEFAULT_AUTO_COMPACT_AT: u32 = 75;
pub const AUTO_COMPACT_LEAST: u32 = 50;
pub const AUTO_COMPACT_MOST: u32 = 90;
pub const THINKING_KEY: &str = "app.thinking";
pub const SHOW_THINKING_KEY: &str = "app.show_thinking";
/// How the chat's model picks its words (C235): absent for its makers' values, `"engine"` for the engine's own, an
/// object of the person's own values (`top_p`, `top_k`, `min_p`, `presence_penalty`).
pub const SAMPLING_KEY: &str = "app.sampling";
/// Whether a model that goes in circles is stopped (C235): absent for yes.
pub const STOP_CIRCLES_KEY: &str = "app.stop_circles";
/// Talking to QuickAI (C216): the microphone, the language, the speech model, reading aloud and its voice, as an
/// object of what differs from the defaults (the window's `voice::settings::VoiceSettings`).
pub const VOICE_KEY: &str = "app.voice";
/// Phones on the network may connect (C236, `phone_door`): `{ "on": true, "key": "…", "port": 47321 }`; absent, they may
/// not, and no key was made yet. The key and the port are kept when the person turns it off, so that a phone that scanned
/// the code connects again once it is turned on.
pub const PHONES_KEY: &str = "app.phones";
/// The connections one download may come over at most (C238): a large file comes in pieces over as many as make it
/// faster, up to this; 1 is one stream. Absent is `crate::downloader::pieces::DEFAULT_CONNECTIONS`, kept between 1 and
/// `crate::downloader::pieces::MAX_CONNECTIONS`.
pub const DOWNLOAD_CONNECTIONS_KEY: &str = "app.download_connections";

#[derive(Serialize, Deserialize, Clone)]
pub struct Settings {
    pub last_model_filename: Option<String>,
    pub port: u16,
    pub ctx_size: u32,
    pub n_gpu_layers: u32,
    /// Defaults to `true` (egui's own default) so settings files saved
    /// before this field existed keep the same look after an upgrade.
    #[serde(default = "default_dark_mode")]
    pub dark_mode: bool,
    /// `None` unless the user explicitly picked a custom downloaded-models
    /// folder in Settings — otherwise `paths::user_models_dir()` is
    /// recomputed fresh on every launch, which matters if this file is ever
    /// copied to a different machine/username.
    #[serde(default)]
    pub models_dir_override: Option<String>,
    /// Same idea as `models_dir_override`, for a custom llama-server binary.
    #[serde(default)]
    pub llama_bin_override: Option<String>,
    /// Extra command-line arguments appended verbatim to the llama-server
    /// invocation, e.g. `--threads 8 --flash-attn on`. Empty by default.
    #[serde(default)]
    pub extra_args: String,
    /// Off by default: clients connect straight to llama-server with no
    /// extra hop. When on, QuickAI puts a small local proxy in front of
    /// llama-server (see `proxy.rs`) so the Live traffic window can show
    /// chat/completion traffic as it happens.
    #[serde(default)]
    pub enable_traffic_proxy: bool,
    /// Everything else in the file: `values` (the settings of fields that have no `legacy_key`,
    /// keyed `<engine>.<field>`) and any key this version does not know. Kept so that saving never
    /// loses what a newer version, or an engine whose document is gone, stored.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

fn default_dark_mode() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            last_model_filename: None,
            port: 8080,
            ctx_size: 4096,
            n_gpu_layers: 999,
            dark_mode: true,
            models_dir_override: None,
            llama_bin_override: None,
            extra_args: String::new(),
            enable_traffic_proxy: false,
            other: serde_json::Map::new(),
        }
    }
}

/// A file an earlier version left for anyone on the computer to read is its owner's alone from now on, whether or not
/// anything is saved before the application is closed.
fn make_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = std::fs::metadata(path) {
            if metadata.permissions().mode() & 0o077 != 0 {
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn config_path() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("dev", "quickai", "quickai")?;
    Some(dirs.config_dir().join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        config_path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = config_path() else { return };
        self.save_to(&path);
    }

    /// The settings stored at `path`; the defaults when the file is missing, unreadable, not JSON
    /// or of the wrong shape (a wrongly typed value discards the whole file, as it always has).
    pub fn load_from(path: &Path) -> Self {
        make_private(path);
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| Self::from_json(&s))
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) {
        // whole or not at all: a file cut short by a crash or a full disk is read as no file, and every setting
        // (the engine, the folders, the programs) went back to its default. And for its owner alone: it holds the
        // keys of the MCP servers and whatever else the person put in their lines of environment
        if let Some(json) = self.to_json() {
            let _ = crate::assets::put_private(path, &json);
        }
    }

    /// The values this file holds for the fields of `engine`, keyed `<engine>.<field>`: a field with a
    /// `legacy_key` is read from that key at the top level, any other from `values`. A key that is
    /// null or absent is a value that is not set, and is left out.
    pub fn engine_values(&self, engine: &Engine) -> BTreeMap<String, Value> {
        let object = self.as_object();
        let stored = object.get("values").and_then(serde_json::Value::as_object);
        let mut found = BTreeMap::new();
        for field in &engine.doc.fields {
            let key = format!("{}.{}", engine.id, field.id);
            let value = match &field.legacy_key {
                Some(legacy) => object.get(legacy),
                None => stored.and_then(|values| values.get(&key)),
            };
            if let Some(value) = value.filter(|v| !v.is_null()) {
                found.insert(key, Value::from_json(value));
            }
        }
        found
    }

    /// Stores `values` for the fields of `engine` into the shape of the file. A value that is not
    /// set is cleared: a field with a `legacy_key` returns to what a first run holds for that key,
    /// any other is removed from `values`. Values of other engines stay where they are. A value that
    /// does not fit its key (a port that is text) is refused, and `self` is left as it was.
    pub fn set_engine_values(
        &mut self,
        engine: &Engine,
        values: &BTreeMap<String, Value>,
    ) -> Result<(), String> {
        let mut object = self.as_object();
        let defaults = Settings::default().as_object();
        let mut stored = match object.get("values") {
            Some(serde_json::Value::Object(existing)) => existing.clone(),
            _ => serde_json::Map::new(),
        };
        for field in &engine.doc.fields {
            let key = format!("{}.{}", engine.id, field.id);
            let value = values
                .get(&key)
                .filter(|v| !v.is_null())
                .map(Value::to_json);
            match &field.legacy_key {
                Some(legacy) => {
                    let value = value.unwrap_or_else(|| {
                        defaults
                            .get(legacy)
                            .cloned()
                            .unwrap_or(serde_json::Value::Null)
                    });
                    object.insert(legacy.clone(), value);
                }
                None => match value {
                    Some(value) => {
                        stored.insert(key, value);
                    }
                    None => {
                        stored.remove(&key);
                    }
                },
            }
        }
        // A `values` entry that is not an object is not ours to rewrite; it stays unless there is
        // something to store in its place.
        let foreign = matches!(object.get("values"), Some(v) if !v.is_object());
        if !stored.is_empty() {
            object.insert("values".to_string(), serde_json::Value::Object(stored));
        } else if !foreign {
            object.remove("values");
        }
        *self = serde_json::from_value(serde_json::Value::Object(object))
            .map_err(|e| format!("a stored value does not fit its setting: {e}"))?;
        Ok(())
    }

    /// The engine the file says was chosen, `None` when it says nothing, which is llama.cpp (a
    /// llama.cpp user's file has no such key).
    pub fn chosen_engine(&self) -> Option<String> {
        self.other
            .get("values")
            .and_then(serde_json::Value::as_object)
            .and_then(|values| values.get(ENGINE_KEY))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    }

    /// Records the choice of an engine. llama.cpp is what a file with no choice means, so choosing
    /// it takes the key away again: a llama.cpp user's file keeps exactly the keys it has always
    /// had. The settings of every engine, the one chosen or not, are left as they are.
    pub fn set_chosen_engine(&mut self, id: &str) {
        let mut values = match self.other.get("values") {
            Some(serde_json::Value::Object(existing)) => existing.clone(),
            _ => serde_json::Map::new(),
        };
        if id == DEFAULT_ENGINE {
            values.remove(ENGINE_KEY);
        } else {
            values.insert(ENGINE_KEY.to_string(), serde_json::Value::from(id));
        }
        if values.is_empty() {
            self.other.remove("values");
        } else {
            self.other
                .insert("values".to_string(), serde_json::Value::Object(values));
        }
    }

    /// The id of the configuration the person chose, `None` for the Default (which a file with no choice
    /// in it means).
    pub fn active_configuration(&self) -> Option<String> {
        self.other
            .get("values")
            .and_then(serde_json::Value::as_object)
            .and_then(|values| values.get(ACTIVE_CONFIGURATION_KEY))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    }

    /// Records the configuration chosen. The Default is what a file with no choice means, so choosing
    /// it takes the key away again; everything else in the file is left as it is.
    #[allow(dead_code)] // the windows of WP4.17.5 are its user; the tests use it now
    pub fn set_active_configuration(&mut self, id: &str) {
        let mut values = match self.other.get("values") {
            Some(serde_json::Value::Object(existing)) => existing.clone(),
            _ => serde_json::Map::new(),
        };
        if id == crate::configurations::DEFAULT_ID {
            values.remove(ACTIVE_CONFIGURATION_KEY);
        } else {
            values.insert(
                ACTIVE_CONFIGURATION_KEY.to_string(),
                serde_json::Value::from(id),
            );
        }
        if values.is_empty() {
            self.other.remove("values");
        } else {
            self.other
                .insert("values".to_string(), serde_json::Value::Object(values));
        }
    }

    /// The hashes of the engine documents the person has said may start the program they name (see
    /// `quickai_core::guard`).
    /// The computers the models can run on besides this one (`values."app.remotes"`), as the person described them.
    /// What does not read as one is left out.
    pub fn remotes(&self) -> Vec<crate::remote::RemoteSpec> {
        self.app_value(REMOTES_KEY)
            .and_then(|v| v.as_array().cloned())
            .map(|list| {
                list.into_iter()
                    .filter_map(|v| serde_json::from_value(v).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Records the remote computers; none takes the key away.
    pub fn set_remotes(&mut self, remotes: &[crate::remote::RemoteSpec]) {
        let value = (!remotes.is_empty())
            .then(|| serde_json::to_value(remotes).ok())
            .flatten();
        self.set_app_value(REMOTES_KEY, value);
    }

    /// The remote computer the models run on (`values."app.runner"`), `None` for this one.
    pub fn runner(&self) -> Option<String> {
        self.app_value(RUNNER_KEY)
            .and_then(|v| v.as_str().map(str::to_string))
    }

    /// Records where the models run: a remote computer by its id, or this computer (`None`, the key taken away).
    pub fn set_runner(&mut self, id: Option<&str>) {
        self.set_app_value(RUNNER_KEY, id.map(serde_json::Value::from));
    }

    /// Whether QuickAI sets up other computers and runs configurations there: on unless it was switched off.
    pub fn remote_setup(&self) -> bool {
        self.app_value(REMOTE_SETUP_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
    }

    /// Records it; on takes the key away.
    pub fn set_remote_setup(&mut self, on: bool) {
        self.set_app_value(
            REMOTE_SETUP_KEY,
            (!on).then_some(serde_json::Value::Bool(false)),
        );
    }

    /// The configuration last used on this computer (by its id), which the window comes back to from another one.
    pub fn here_configuration(&self) -> Option<String> {
        self.app_value(HERE_CONFIGURATION_KEY)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    }

    /// Records it.
    pub fn set_here_configuration(&mut self, id: &str) {
        self.set_app_value(
            HERE_CONFIGURATION_KEY,
            Some(serde_json::Value::String(id.to_string())),
        );
    }

    /// Whether the window has a Terminal tab for the computer QuickAI sets up that is shown: off unless the person
    /// turned it on.
    pub fn remote_terminal(&self) -> bool {
        self.app_value(REMOTE_TERMINAL_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// Records it; off takes the key away.
    pub fn set_remote_terminal(&mut self, on: bool) {
        self.set_app_value(
            REMOTE_TERMINAL_KEY,
            on.then_some(serde_json::Value::Bool(true)),
        );
    }

    /// Whether the conversations of the Chat tab are kept on this computer.
    pub fn keep_chats(&self) -> bool {
        self.app_value(KEEP_CHATS_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// Records it; off takes the key away.
    pub fn set_keep_chats(&mut self, keep: bool) {
        self.set_app_value(
            KEEP_CHATS_KEY,
            keep.then_some(serde_json::Value::Bool(true)),
        );
    }

    /// The person's MCP servers, as llama.cpp's field keeps them (`{"mcpServers": {...}}`); empty when there are none.
    pub fn mcp_servers_text(&self) -> String {
        self.app_value(MCP_SERVERS_KEY)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// Keeps the list of MCP servers; an empty one takes the key away.
    pub fn set_mcp_servers_text(&mut self, text: &str) {
        self.set_app_value(
            MCP_SERVERS_KEY,
            (!text.trim().is_empty()).then(|| serde_json::Value::from(text)),
        );
    }

    /// What the person said of the tools: `<server>.<tool>` to `always` or `off`.
    pub fn tool_permissions(&self) -> std::collections::BTreeMap<String, String> {
        self.app_value(TOOL_PERMISSIONS_KEY)
            .and_then(serde_json::Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Keeps what the person said of the tools; none takes the key away.
    pub fn set_tool_permissions(
        &mut self,
        permissions: &std::collections::BTreeMap<String, String>,
    ) {
        let map: serde_json::Map<String, serde_json::Value> = permissions
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::from(v.as_str())))
            .collect();
        self.set_app_value(
            TOOL_PERMISSIONS_KEY,
            (!map.is_empty()).then_some(serde_json::Value::Object(map)),
        );
    }

    /// Whether a tool left at Ask runs without asking.
    pub fn tools_allow_all(&self) -> bool {
        self.app_value(TOOLS_ALLOW_ALL_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// Keeps it; asking, the default, takes the key away.
    pub fn set_tools_allow_all(&mut self, allow: bool) {
        self.set_app_value(
            TOOLS_ALLOW_ALL_KEY,
            allow.then_some(serde_json::Value::Bool(true)),
        );
    }

    /// How many replies in a row may use tools after one message of the person's; `None` is no limit.
    pub fn tool_rounds(&self) -> Option<u32> {
        match self
            .app_value(TOOL_ROUNDS_KEY)
            .and_then(serde_json::Value::as_u64)
        {
            Some(0) => None,
            Some(n) => Some(u32::try_from(n).unwrap_or(u32::MAX)),
            None => Some(DEFAULT_TOOL_ROUNDS),
        }
    }

    /// Keeps it (`None`: no limit); the default takes the key away.
    pub fn set_tool_rounds(&mut self, rounds: Option<u32>) {
        let value = match rounds {
            Some(DEFAULT_TOOL_ROUNDS) => None,
            Some(n) => Some(serde_json::Value::from(n.max(1))),
            None => Some(serde_json::Value::from(0)),
        };
        self.set_app_value(TOOL_ROUNDS_KEY, value);
    }

    /// How many replies in a row may end with each of their tool calls failed before the chat stops (C225).
    pub fn tool_failures(&self) -> u32 {
        self.app_value(TOOL_FAILURES_KEY)
            .and_then(serde_json::Value::as_u64)
            .map_or(DEFAULT_TOOL_FAILURES, |n| {
                u32::try_from(n).unwrap_or(u32::MAX).max(1)
            })
    }

    /// Keeps it (at least 1); the default takes the key away.
    pub fn set_tool_failures(&mut self, failures: u32) {
        let value =
            (failures != DEFAULT_TOOL_FAILURES).then(|| serde_json::Value::from(failures.max(1)));
        self.set_app_value(TOOL_FAILURES_KEY, value);
    }

    /// How many of the newest tool calls that gave pictures or sounds have them sent to the model (C229).
    pub fn tool_media_kept(&self) -> usize {
        self.app_value(TOOL_MEDIA_KEPT_KEY)
            .and_then(serde_json::Value::as_u64)
            .map_or(DEFAULT_TOOL_MEDIA_KEPT, |n| {
                usize::try_from(n).unwrap_or(usize::MAX).max(1)
            })
    }

    /// Keeps it (at least 1); the default takes the key away.
    pub fn set_tool_media_kept(&mut self, kept: usize) {
        let value = (kept != DEFAULT_TOOL_MEDIA_KEPT).then(|| serde_json::Value::from(kept.max(1)));
        self.set_app_value(TOOL_MEDIA_KEPT_KEY, value);
    }

    /// The connections one download may come over at most (C238), between 1 and the most.
    pub fn download_connections(&self) -> usize {
        use crate::downloader::pieces::{DEFAULT_CONNECTIONS, MAX_CONNECTIONS};
        self.app_value(DOWNLOAD_CONNECTIONS_KEY)
            .and_then(serde_json::Value::as_u64)
            .map_or(DEFAULT_CONNECTIONS, |n| {
                usize::try_from(n)
                    .unwrap_or(usize::MAX)
                    .clamp(1, MAX_CONNECTIONS)
            })
    }

    /// Keeps it (between 1 and the most); the default takes the key away.
    pub fn set_download_connections(&mut self, connections: usize) {
        use crate::downloader::pieces::{DEFAULT_CONNECTIONS, MAX_CONNECTIONS};
        let connections = connections.clamp(1, MAX_CONNECTIONS);
        let value =
            (connections != DEFAULT_CONNECTIONS).then(|| serde_json::Value::from(connections));
        self.set_app_value(DOWNLOAD_CONNECTIONS_KEY, value);
    }

    /// Whether the chat summarizes its earlier messages when the conversation nears the end of the context.
    pub fn auto_compact(&self) -> bool {
        self.app_value(AUTO_COMPACT_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// Keeps it; off, the default, takes the key away.
    pub fn set_auto_compact(&mut self, on: bool) {
        self.set_app_value(
            AUTO_COMPACT_KEY,
            on.then_some(serde_json::Value::Bool(true)),
        );
    }

    /// The share of the context, in percent, from which Auto-compact makes room.
    pub fn auto_compact_at(&self) -> u32 {
        self.app_value(AUTO_COMPACT_AT_KEY)
            .and_then(serde_json::Value::as_u64)
            .map_or(DEFAULT_AUTO_COMPACT_AT, |n| {
                u32::try_from(n)
                    .unwrap_or(u32::MAX)
                    .clamp(AUTO_COMPACT_LEAST, AUTO_COMPACT_MOST)
            })
    }

    /// Keeps it (between the least and the most); the default takes the key away.
    pub fn set_auto_compact_at(&mut self, percent: u32) {
        let percent = percent.clamp(AUTO_COMPACT_LEAST, AUTO_COMPACT_MOST);
        let value = (percent != DEFAULT_AUTO_COMPACT_AT).then(|| serde_json::Value::from(percent));
        self.set_app_value(AUTO_COMPACT_AT_KEY, value);
    }

    /// Whether a model that can answer without thinking first is told to think (`Some(true)`) or not (`Some(false)`);
    /// `None` leaves it as the model runs.
    pub fn thinking(&self) -> Option<bool> {
        self.app_value(THINKING_KEY)
            .and_then(serde_json::Value::as_bool)
    }

    /// Keeps it; `None` takes the key away.
    pub fn set_thinking(&mut self, thinking: Option<bool>) {
        self.set_app_value(THINKING_KEY, thinking.map(serde_json::Value::Bool));
    }

    /// How the chat's model picks its words, as it is kept (`SAMPLING_KEY`); `None` for its makers' values.
    pub fn sampling(&self) -> Option<&serde_json::Value> {
        self.app_value(SAMPLING_KEY)
    }

    /// Keeps it; `None` (the makers' values, the default) takes the key away.
    pub fn set_sampling(&mut self, sampling: Option<serde_json::Value>) {
        self.set_app_value(SAMPLING_KEY, sampling);
    }

    /// Whether a model that goes in circles is stopped (on unless the person turned it off).
    pub fn stop_circles(&self) -> bool {
        self.app_value(STOP_CIRCLES_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
    }

    /// Keeps it; on, the default, takes the key away.
    pub fn set_stop_circles(&mut self, on: bool) {
        self.set_app_value(
            STOP_CIRCLES_KEY,
            (!on).then_some(serde_json::Value::Bool(false)),
        );
    }

    /// Whether what a model thought is shown, folded above its answer.
    pub fn show_thinking(&self) -> bool {
        self.app_value(SHOW_THINKING_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// Keeps it; off, the default, takes the key away.
    pub fn set_show_thinking(&mut self, on: bool) {
        self.set_app_value(
            SHOW_THINKING_KEY,
            on.then_some(serde_json::Value::Bool(true)),
        );
    }

    /// Whether phones on the network may connect, with the door's key and port as they are kept (`None`: no key yet).
    pub fn phones(&self) -> (bool, Option<String>, u16) {
        let kept = self.app_value(PHONES_KEY);
        let on = kept
            .and_then(|v| v.get("on"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let key = kept
            .and_then(|v| v.get("key"))
            .and_then(serde_json::Value::as_str)
            .filter(|k| !k.is_empty())
            .map(str::to_string);
        let port = kept
            .and_then(|v| v.get("port"))
            .and_then(serde_json::Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p > 0)
            .unwrap_or(crate::phone_door::DEFAULT_PORT);
        (on, key, port)
    }

    /// Keeps them.
    pub fn set_phones(&mut self, on: bool, key: &str, port: u16) {
        self.set_app_value(
            PHONES_KEY,
            Some(serde_json::json!({ "on": on, "key": key, "port": port })),
        );
    }

    /// What the person chose for talking to QuickAI, as it is kept.
    pub fn voice(&self) -> Option<&serde_json::Value> {
        self.app_value(VOICE_KEY)
    }

    /// Keeps it; `None` (all as by default) takes the key away.
    pub fn set_voice(&mut self, voice: Option<serde_json::Value>) {
        self.set_app_value(VOICE_KEY, voice);
    }

    /// The tab the window showed under the model when it was last left (`chat`, `log`, `live`), if one was kept.
    pub fn tab(&self) -> Option<String> {
        self.app_value(TAB_KEY)
            .and_then(|v| v.as_str().map(str::to_string))
    }

    /// Records the tab shown; the chat, the first, takes the key away.
    pub fn set_tab(&mut self, tab: &str) {
        self.set_app_value(
            TAB_KEY,
            (tab != "chat").then(|| serde_json::Value::from(tab)),
        );
    }

    /// Whether the sidebar was put away when the window was last left.
    pub fn sidebar_hidden(&self) -> bool {
        self.app_value(SIDEBAR_HIDDEN_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// Records it; shown takes the key away.
    pub fn set_sidebar_hidden(&mut self, hidden: bool) {
        self.set_app_value(
            SIDEBAR_HIDDEN_KEY,
            hidden.then_some(serde_json::Value::Bool(true)),
        );
    }

    /// Whether the panel at the right was put away when the window was last left.
    pub fn panel_hidden(&self) -> bool {
        self.app_value(PANEL_HIDDEN_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// Records it; shown takes the key away.
    pub fn set_panel_hidden(&mut self, hidden: bool) {
        self.set_app_value(
            PANEL_HIDDEN_KEY,
            hidden.then_some(serde_json::Value::Bool(true)),
        );
    }

    /// Whether the window holds a configuration with no name (`CONFIGURATION_UNNAMED_KEY`).
    pub fn configuration_unnamed(&self) -> bool {
        self.app_value(CONFIGURATION_UNNAMED_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// Records it; a named one takes the key away.
    pub fn set_configuration_unnamed(&mut self, unnamed: bool) {
        self.set_app_value(
            CONFIGURATION_UNNAMED_KEY,
            unnamed.then_some(serde_json::Value::Bool(true)),
        );
    }

    /// How the person chose the model to run, if they chose (`RUN_CHOICE_KEY`).
    pub fn run_choice(&self) -> Option<String> {
        self.app_value(RUN_CHOICE_KEY)
            .and_then(|v| v.as_str().map(str::to_string))
    }

    /// Records it; none takes the key away.
    pub fn set_run_choice(&mut self, choice: Option<&str>) {
        self.set_app_value(RUN_CHOICE_KEY, choice.map(serde_json::Value::from));
    }

    /// Whether a model has answered in the chat once: the last step of Getting started is done.
    pub fn said_hello(&self) -> bool {
        self.app_value(SAID_HELLO_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// Records that a model has answered in the chat.
    pub fn set_said_hello(&mut self) {
        self.set_app_value(SAID_HELLO_KEY, Some(serde_json::Value::Bool(true)));
    }

    /// Where the Jinson the person downloaded from the sidebar is, if it is still there.
    pub fn jinson_file(&self) -> Option<PathBuf> {
        self.app_value(JINSON_KEY)
            .and_then(|v| v.as_str().map(PathBuf::from))
            .filter(|path| path.is_file())
    }

    /// Records where it was downloaded to.
    pub fn set_jinson_file(&mut self, path: &Path) {
        let path = path.to_string_lossy().into_owned();
        self.set_app_value(JINSON_KEY, Some(serde_json::Value::from(path)));
    }

    /// Takes out what the telemetry of 0.2.1 to 0.2.5 kept here; whether there was anything.
    pub fn forget_telemetry(&mut self) -> bool {
        let mut had = false;
        for key in TELEMETRY_KEYS {
            if self.app_value(key).is_some() {
                self.set_app_value(key, None);
                had = true;
            }
        }
        had
    }

    fn app_value(&self, key: &str) -> Option<&serde_json::Value> {
        self.other
            .get("values")
            .and_then(serde_json::Value::as_object)
            .and_then(|values| values.get(key))
    }

    /// Sets (or, with `None`, takes away) one key of `values`; a `values` left empty goes too.
    fn set_app_value(&mut self, key: &str, value: Option<serde_json::Value>) {
        let mut values = match self.other.get("values") {
            Some(serde_json::Value::Object(existing)) => existing.clone(),
            _ => serde_json::Map::new(),
        };
        match value {
            Some(value) => {
                values.insert(key.to_string(), value);
            }
            None => {
                values.remove(key);
            }
        }
        if values.is_empty() {
            self.other.remove("values");
        } else {
            self.other
                .insert("values".to_string(), serde_json::Value::Object(values));
        }
    }

    pub fn confirmed_engines(&self) -> Vec<String> {
        self.other
            .get("values")
            .and_then(serde_json::Value::as_object)
            .and_then(|values| values.get(CONFIRMED_ENGINES_KEY))
            .and_then(serde_json::Value::as_array)
            .map(|hashes| {
                hashes
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Remembers that the person said yes to the document with this hash.
    pub fn confirm_engine(&mut self, hash: &str) {
        let mut hashes = self.confirmed_engines();
        if hashes.iter().any(|h| h == hash) {
            return;
        }
        hashes.push(hash.to_string());
        let mut values = match self.other.get("values") {
            Some(serde_json::Value::Object(existing)) => existing.clone(),
            _ => serde_json::Map::new(),
        };
        values.insert(
            CONFIRMED_ENGINES_KEY.to_string(),
            serde_json::Value::from(hashes),
        );
        self.other
            .insert("values".to_string(), serde_json::Value::Object(values));
    }

    /// The file as a JSON object: the nine keys and everything in `other`, flattened.
    fn as_object(&self) -> serde_json::Map<String, serde_json::Value> {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::Object(object)) => object,
            _ => serde_json::Map::new(),
        }
    }

    fn from_json(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    fn to_json(&self) -> Option<String> {
        serde_json::to_string_pretty(self).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A settings.json written before models_dir_override/llama_bin_override/
    /// extra_args existed must still load — those fields fall back to their
    /// defaults via `#[serde(default)]` rather than failing to parse.
    #[test]
    fn loads_settings_json_missing_newer_fields() {
        let old_json = r#"{
            "last_model_filename": "Bonsai-8B-Q1_0.gguf",
            "port": 8080,
            "ctx_size": 4096,
            "n_gpu_layers": 999
        }"#;
        let settings: Settings = serde_json::from_str(old_json).unwrap();
        assert_eq!(
            settings.last_model_filename,
            Some("Bonsai-8B-Q1_0.gguf".to_string())
        );
        assert!(settings.dark_mode);
        assert_eq!(settings.models_dir_override, None);
        assert_eq!(settings.llama_bin_override, None);
        assert_eq!(settings.extra_args, "");
        assert!(!settings.enable_traffic_proxy);
    }

    // ---- compatibility contract (docs/implementation-plan.md, WP0.5) ---------------------------
    //
    // `settings.json` keeps these nine keys at its top level for as long as users' existing files and
    // the tools that read them depend on them; the declarative core maps fields onto them with `legacy_key`
    // (architecture.md section 6.5). The goldens pin today's exact output.

    const LEGACY_KEYS: [&str; 9] = [
        "last_model_filename",
        "port",
        "ctx_size",
        "n_gpu_layers",
        "dark_mode",
        "models_dir_override",
        "llama_bin_override",
        "extra_args",
        "enable_traffic_proxy",
    ];

    fn populated() -> Settings {
        Settings {
            last_model_filename: Some("Qwen3-4B-Q4_K_M.gguf".to_string()),
            port: 8099,
            ctx_size: 8192,
            n_gpu_layers: 20,
            dark_mode: false,
            models_dir_override: Some("/data/models".to_string()),
            llama_bin_override: Some("/opt/llama/llama-server".to_string()),
            extra_args: "--threads 8 --flash-attn on".to_string(),
            enable_traffic_proxy: true,
            other: serde_json::Map::new(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("quickai-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn keys_of(json: &str) -> Vec<String> {
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    }

    /// A18 of docs/phase3-test-plan.md: choosing the Default leaves a llama.cpp user's file with the nine
    /// keys it has always had, a first run's file exactly the golden one, and what a configuration does
    /// not carry (the theme, the folders, a program of the person's own) where it was.
    #[test]
    fn p3_a18_choosing_the_default_leaves_the_nine_keys_and_the_goldens_unchanged() {
        use crate::config::{build_registry, ConfigDirs};
        use crate::configurations::{choose, store_state, Installed};
        use quickai_core::profile::check::Inventory;
        let registry = build_registry(&ConfigDirs::default());
        let default = registry.profile("default").unwrap().configuration.clone();
        let mut want: Vec<String> = LEGACY_KEYS.iter().map(|k| k.to_string()).collect();
        want.sort();

        // a first run
        let mut first = Settings::default();
        let choice = choose(
            &registry,
            &first,
            &default,
            &Inventory::default(),
            &Installed::new(),
        )
        .unwrap();
        store_state(&registry, &mut first, &choice.state).unwrap();
        first.set_active_configuration("default");
        crate::golden::assert_golden("settings_default.json", &first.to_json().unwrap());

        // a person who has set everything
        let mut tuned = populated();
        let choice = choose(
            &registry,
            &tuned,
            &default,
            &Inventory::default(),
            &Installed::new(),
        )
        .unwrap();
        store_state(&registry, &mut tuned, &choice.state).unwrap();
        tuned.set_active_configuration("default");
        let json = tuned.to_json().unwrap();
        assert_eq!(keys_of(&json), want);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["port"], 8080);
        assert_eq!(value["ctx_size"], 4096);
        assert_eq!(value["n_gpu_layers"], 999);
        assert_eq!(value["extra_args"], "");
        assert_eq!(value["last_model_filename"], serde_json::Value::Null);
        assert_eq!(value["enable_traffic_proxy"], false);
        // the theme, the folder and the program are theirs, not a configuration's
        assert_eq!(value["dark_mode"], false);
        assert_eq!(value["models_dir_override"], "/data/models");
        assert_eq!(value["llama_bin_override"], "/opt/llama/llama-server");
    }

    #[test]
    fn default_settings_match_the_golden_file() {
        crate::golden::assert_golden(
            "settings_default.json",
            &Settings::default().to_json().unwrap(),
        );
    }

    #[test]
    fn populated_settings_match_the_golden_file() {
        crate::golden::assert_golden("settings_populated.json", &populated().to_json().unwrap());
    }

    #[test]
    fn a_saved_file_has_exactly_the_nine_legacy_keys() {
        let mut want: Vec<String> = LEGACY_KEYS.iter().map(|k| k.to_string()).collect();
        want.sort();
        assert_eq!(keys_of(&Settings::default().to_json().unwrap()), want);
        assert_eq!(keys_of(&populated().to_json().unwrap()), want);
    }

    #[test]
    fn an_old_file_is_upgraded_to_all_nine_keys_when_saved() {
        let old =
            r#"{"last_model_filename": null, "port": 8081, "ctx_size": 2048, "n_gpu_layers": 0}"#;
        let settings = Settings::from_json(old).unwrap();
        let mut want: Vec<String> = LEGACY_KEYS.iter().map(|k| k.to_string()).collect();
        want.sort();
        assert_eq!(keys_of(&settings.to_json().unwrap()), want);
        assert_eq!(settings.port, 8081);
        assert!(settings.dark_mode);
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = scratch("roundtrip");
        let path = dir.join("nested").join("settings.json");
        populated().save_to(&path);
        assert!(path.is_file(), "save_to creates missing parent directories");
        assert_eq!(
            Settings::load_from(&path).to_json().unwrap(),
            populated().to_json().unwrap()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_unparseable_file_gives_the_defaults() {
        let dir = scratch("fallbacks");
        std::fs::create_dir_all(&dir).unwrap();
        let defaults = Settings::default().to_json().unwrap();

        assert_eq!(
            Settings::load_from(&dir.join("absent.json"))
                .to_json()
                .unwrap(),
            defaults
        );

        let garbage = dir.join("garbage.json");
        std::fs::write(&garbage, "{ not json").unwrap();
        assert_eq!(Settings::load_from(&garbage).to_json().unwrap(), defaults);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Tools that write the file rely on this: a wrongly typed value does not fall back
    /// field by field, it discards the whole file.
    #[test]
    fn a_wrongly_typed_value_discards_the_whole_file() {
        let dir = scratch("wrongtype");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"last_model_filename": null, "port": "8081", "ctx_size": 1024, "n_gpu_layers": 0}"#,
        )
        .unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.port, 8080);
        assert_eq!(
            loaded.ctx_size, 4096,
            "ctx_size from the bad file must not survive"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- unknown keys and per-field persistence (docs/implementation-plan.md, WP2.2) ----------------

    /// A key this version does not know is kept when the file is saved: removing an engine document
    /// must not lose what the user stored for it, and an older build must not erase what a newer one
    /// wrote. (Until Phase 2 such a key was dropped on the next save.)
    #[test]
    fn unknown_keys_survive_a_load_and_a_save() {
        let dir = scratch("unknown");
        let path = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            r#"{"last_model_filename": null, "port": 8080, "ctx_size": 4096, "n_gpu_layers": 999,
                "future_key": {"a": [1, 2.5, null, "x"], "b": {"c": true}}, "also": 7}"#,
        )
        .unwrap();
        Settings::load_from(&path).save_to(&path);
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            saved["future_key"],
            serde_json::json!({"a": [1, 2.5, null, "x"], "b": {"c": true}})
        );
        assert_eq!(saved["also"], 7);
        assert_eq!(saved["port"], 8080, "the keys it does know are still there");

        // saving again changes nothing: the file is stable
        let first = std::fs::read_to_string(&path).unwrap();
        Settings::load_from(&path).save_to(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), first);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_known_keys_keep_their_order_and_the_extras_follow() {
        let settings = Settings::from_json(
            r#"{"zzz": 1, "last_model_filename": null, "port": 8080, "ctx_size": 4096, "n_gpu_layers": 999, "aaa": 2}"#,
        )
        .unwrap();
        let text = settings.to_json().unwrap();
        let at = |key: &str| text.find(&format!("\"{key}\"")).unwrap();
        assert!(at("last_model_filename") < at("port") && at("enable_traffic_proxy") < at("aaa"));
        assert!(at("aaa") < at("zzz"), "extras are sorted by name: {text}");
    }

    const DEMO: &str = r#"schema = 1
kind = "engine"
id = "demo"
requires = { primitives = ["spawn@1", "locate.setting@1"] }

[engine]
name = "Demo"

[locate]
strategies = [ { use = "setting", field = "bin" } ]

[launch]
strategies = ["spawn"]

[launch.spawn]
program = "${runtime.binary}"
args = []

[[field]]
id = "port"
type = "port"
default = 9000
legacy_key = "port"
bind.port = "public"

[[field]]
id = "bin"
type = "runtime_path"
legacy_key = "llama_bin_override"

[[field]]
id = "mode"
type = "choice"
options = ["auto", "attach"]
default = "auto"

[[field]]
id = "scale"
type = "float"
default = 1.5
"#;

    /// An engine that has fields of both persistence shapes: two with a `legacy_key`, two without.
    fn demo_registry() -> quickai_core::registry::Registry {
        use quickai_core::config::{load, Layer, LoadOptions, MemorySource};
        let source = MemorySource::new(&[("embedded:engines/demo.toml", DEMO)]);
        let registry = quickai_core::registry::Registry::build(
            load(&[(Layer::Embedded, &source)], &LoadOptions::default()),
            &crate::prims::known(),
        );
        assert!(
            registry.diagnostics.is_empty(),
            "{:#?}",
            registry.diagnostics
        );
        registry
    }

    fn llama_registry() -> quickai_core::registry::Registry {
        crate::config::build_registry(&crate::config::ConfigDirs::default())
    }

    fn v(value: impl Into<quickai_core::value::Value>) -> quickai_core::value::Value {
        value.into()
    }

    #[test]
    fn legacy_fields_are_read_from_their_top_level_keys() {
        let registry = llama_registry();
        let engine = registry.engine("llamacpp").unwrap();
        let values = populated().engine_values(engine);
        assert_eq!(values["llamacpp.port"], v(8099u16));
        assert_eq!(values["llamacpp.ctx_size"], v(8192u32));
        assert_eq!(values["llamacpp.n_gpu_layers"], v(20u32));
        assert_eq!(
            values["llamacpp.extra_args"],
            v("--threads 8 --flash-attn on")
        );
        assert_eq!(
            values["llamacpp.bin_override"],
            v("/opt/llama/llama-server")
        );
        // a null key is a value that is not there
        let none = Settings::default().engine_values(engine);
        assert!(!none.contains_key("llamacpp.bin_override"));
        assert_eq!(
            none["llamacpp.ctx_size"],
            v(4096u32),
            "a first run holds today's defaults"
        );
    }

    #[test]
    fn legacy_fields_are_written_to_their_top_level_keys_and_the_file_keeps_its_nine_keys() {
        let registry = llama_registry();
        let engine = registry.engine("llamacpp").unwrap();
        let mut settings = Settings::default();
        let mut values = settings.engine_values(engine);
        values.insert("llamacpp.port".into(), v(7000u16));
        values.insert("llamacpp.ctx_size".into(), v(2048u32));
        values.insert("llamacpp.bin_override".into(), v("/x/llama-server"));
        settings.set_engine_values(engine, &values).unwrap();
        assert_eq!((settings.port, settings.ctx_size), (7000, 2048));
        assert_eq!(
            settings.llama_bin_override.as_deref(),
            Some("/x/llama-server")
        );
        let mut want: Vec<String> = LEGACY_KEYS.iter().map(|k| k.to_string()).collect();
        want.sort();
        assert_eq!(
            keys_of(&settings.to_json().unwrap()),
            want,
            "nothing else is added, no `values`"
        );
    }

    #[test]
    fn a_cleared_value_goes_back_to_null_or_to_the_files_default() {
        let registry = llama_registry();
        let engine = registry.engine("llamacpp").unwrap();
        let mut settings = populated();
        let mut values = settings.engine_values(engine);
        values.remove("llamacpp.bin_override");
        values.remove("llamacpp.port");
        settings.set_engine_values(engine, &values).unwrap();
        assert_eq!(
            settings.llama_bin_override, None,
            "an optional value is cleared"
        );
        assert_eq!(
            settings.port, 8080,
            "a value the file always holds returns to its default"
        );
        assert_eq!(settings.ctx_size, 8192, "the others are untouched");
    }

    #[test]
    fn plain_fields_live_under_values_and_legacy_ones_never_do() {
        let registry = demo_registry();
        let engine = registry.engine("demo").unwrap();
        let mut settings = Settings::default();
        let values = std::collections::BTreeMap::from([
            ("demo.port".to_string(), v(9100u16)),
            ("demo.bin".to_string(), v("/x")),
            ("demo.mode".to_string(), v("attach")),
            ("demo.scale".to_string(), v(2.5)),
        ]);
        settings.set_engine_values(engine, &values).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&settings.to_json().unwrap()).unwrap();
        assert_eq!(saved["port"], 9100, "a field with a legacy_key keeps it");
        assert_eq!(saved["llama_bin_override"], "/x");
        assert_eq!(
            saved["values"],
            serde_json::json!({"demo.mode": "attach", "demo.scale": 2.5}),
            "the others are under `values`, keyed by engine and field"
        );
        assert_eq!(
            settings.engine_values(engine),
            values,
            "and read back the same"
        );
    }

    #[test]
    fn what_telemetry_kept_in_the_settings_is_forgotten_and_nothing_else() {
        let mut s = Settings::default();
        assert!(!s.forget_telemetry(), "nothing to forget");
        s.set_said_hello();
        for key in TELEMETRY_KEYS {
            s.set_app_value(key, Some(serde_json::Value::from("error")));
        }
        assert!(s.forget_telemetry());
        let back = Settings::from_json(&s.to_json().unwrap()).unwrap();
        let text = back.to_json().unwrap();
        assert!(!text.contains("telemetry"), "{text}");
        assert!(text.contains("said_hello"), "{text}");
    }

    #[test]
    fn values_survive_a_save_and_a_load() {
        let registry = demo_registry();
        let engine = registry.engine("demo").unwrap();
        let dir = scratch("values");
        let path = dir.join("settings.json");
        let mut settings = Settings::default();
        let mut values = settings.engine_values(engine);
        values.insert("demo.mode".into(), v("attach"));
        settings.set_engine_values(engine, &values).unwrap();
        settings.save_to(&path);
        assert_eq!(
            Settings::load_from(&path).engine_values(engine)["demo.mode"],
            v("attach")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_values_of_an_engine_that_is_no_longer_there_are_kept() {
        let registry = demo_registry();
        let engine = registry.engine("demo").unwrap();
        let mut settings = Settings::from_json(
            r#"{"last_model_filename": null, "port": 8080, "ctx_size": 4096, "n_gpu_layers": 999,
                "values": {"ollama.mode": "attach", "demo.mode": "auto"}}"#,
        )
        .unwrap();
        let mut values = settings.engine_values(engine);
        assert_eq!(values["demo.mode"], v("auto"));
        values.insert("demo.mode".into(), v("attach"));
        settings.set_engine_values(engine, &values).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&settings.to_json().unwrap()).unwrap();
        assert_eq!(
            saved["values"],
            serde_json::json!({"ollama.mode": "attach", "demo.mode": "attach"}),
            "the other engine's value is still there"
        );
    }

    #[test]
    fn clearing_the_last_plain_value_removes_the_values_object() {
        let registry = demo_registry();
        let engine = registry.engine("demo").unwrap();
        let mut settings = Settings::from_json(
            r#"{"last_model_filename": null, "port": 8080, "ctx_size": 4096, "n_gpu_layers": 999,
                "values": {"demo.mode": "attach"}}"#,
        )
        .unwrap();
        settings
            .set_engine_values(engine, &std::collections::BTreeMap::new())
            .unwrap();
        assert!(!settings.to_json().unwrap().contains("values"));
    }

    #[test]
    fn tools_ask_and_stop_after_twenty_rounds_unless_the_person_chose_otherwise() {
        let mut s: Settings =
            serde_json::from_str(r#"{"port": 8080, "ctx_size": 4096, "n_gpu_layers": 999}"#)
                .unwrap();
        assert!(!s.tools_allow_all());
        assert_eq!(s.tool_rounds(), Some(DEFAULT_TOOL_ROUNDS));
        s.set_tools_allow_all(true);
        s.set_tool_rounds(None);
        assert!(s.tools_allow_all());
        assert_eq!(s.tool_rounds(), None);
        assert_eq!(s.app_value(TOOL_ROUNDS_KEY), Some(&serde_json::json!(0)));
        s.set_tool_rounds(Some(32));
        assert_eq!(s.tool_rounds(), Some(32));
        // the defaults are not written down
        s.set_tools_allow_all(false);
        s.set_tool_rounds(Some(DEFAULT_TOOL_ROUNDS));
        assert_eq!(s.app_value(TOOLS_ALLOW_ALL_KEY), None);
        assert_eq!(s.app_value(TOOL_ROUNDS_KEY), None);
    }

    /// C225: the chat stops after 3 replies in a row whose tool calls all failed, unless the person chose another number;
    /// there is no "no limit", and the default is not written down.
    #[test]
    fn the_chat_stops_after_three_failed_tool_replies_unless_the_person_chose_otherwise() {
        let mut s: Settings =
            serde_json::from_str(r#"{"port": 8080, "ctx_size": 4096, "n_gpu_layers": 999}"#)
                .unwrap();
        assert_eq!(s.tool_failures(), DEFAULT_TOOL_FAILURES);
        s.set_tool_failures(5);
        assert_eq!(s.tool_failures(), 5);
        assert_eq!(s.app_value(TOOL_FAILURES_KEY), Some(&serde_json::json!(5)));
        s.set_tool_failures(0);
        assert_eq!(s.tool_failures(), 1, "0 is not a limit the chat takes");
        s.set_tool_failures(DEFAULT_TOOL_FAILURES);
        assert_eq!(s.app_value(TOOL_FAILURES_KEY), None);
        // the connections of one download: 16 until chosen, kept between 1 (one stream) and 32
        assert_eq!(s.download_connections(), 16);
        s.set_download_connections(4);
        assert_eq!(s.download_connections(), 4);
        assert_eq!(
            s.app_value(DOWNLOAD_CONNECTIONS_KEY),
            Some(&serde_json::json!(4))
        );
        s.set_download_connections(0);
        assert_eq!(s.download_connections(), 1, "1 is one stream, the least");
        s.set_download_connections(500);
        assert_eq!(s.download_connections(), 32);
        s.set_download_connections(16);
        assert_eq!(s.app_value(DOWNLOAD_CONNECTIONS_KEY), None);
        // the share of the context from which Auto-compact makes room: 75% until chosen, kept between 50% and 90%
        assert_eq!(s.auto_compact_at(), DEFAULT_AUTO_COMPACT_AT);
        s.set_auto_compact_at(60);
        assert_eq!(s.auto_compact_at(), 60);
        assert_eq!(
            s.app_value(AUTO_COMPACT_AT_KEY),
            Some(&serde_json::json!(60))
        );
        s.set_auto_compact_at(99);
        assert_eq!(s.auto_compact_at(), AUTO_COMPACT_MOST);
        s.set_app_value(AUTO_COMPACT_AT_KEY, Some(serde_json::json!(10)));
        assert_eq!(
            s.auto_compact_at(),
            AUTO_COMPACT_LEAST,
            "a share written by hand is kept within bounds"
        );
        s.set_auto_compact_at(DEFAULT_AUTO_COMPACT_AT);
        assert_eq!(s.app_value(AUTO_COMPACT_AT_KEY), None);
    }

    /// The chat's capabilities: Auto-compact and Show thinking are off and Thinking is as the model runs until the
    /// person chooses; what they choose is kept, and going back to the default writes nothing down.
    #[test]
    fn the_chats_capabilities_are_off_until_the_person_turns_them_on() {
        let mut s: Settings =
            serde_json::from_str(r#"{"port": 8080, "ctx_size": 4096, "n_gpu_layers": 999}"#)
                .unwrap();
        assert!(!s.auto_compact());
        assert_eq!(s.thinking(), None);
        assert!(!s.show_thinking());
        s.set_auto_compact(true);
        s.set_thinking(Some(false));
        s.set_show_thinking(true);
        let again: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(again.auto_compact() && again.show_thinking());
        assert_eq!(again.thinking(), Some(false));
        s.set_auto_compact(false);
        s.set_thinking(None);
        s.set_show_thinking(false);
        for key in [AUTO_COMPACT_KEY, THINKING_KEY, SHOW_THINKING_KEY] {
            assert_eq!(s.app_value(key), None, "{key}");
        }
    }

    #[test]
    fn a_values_entry_that_is_not_an_object_is_left_alone() {
        let registry = llama_registry();
        let engine = registry.engine("llamacpp").unwrap();
        let mut settings = Settings::from_json(
            r#"{"last_model_filename": null, "port": 8080, "ctx_size": 4096, "n_gpu_layers": 999,
                "values": "oops"}"#,
        )
        .unwrap();
        let values = settings.engine_values(engine);
        settings.set_engine_values(engine, &values).unwrap();
        assert!(settings.to_json().unwrap().contains(r#""values": "oops""#));
    }

    #[test]
    fn a_value_of_the_wrong_type_is_refused_and_nothing_changes() {
        let registry = llama_registry();
        let engine = registry.engine("llamacpp").unwrap();
        for bad in [v("eighty"), v(70000u32), v(-1i64), v(true)] {
            let mut settings = populated();
            let before = settings.to_json().unwrap();
            let mut values = settings.engine_values(engine);
            values.insert("llamacpp.port".into(), bad.clone());
            assert!(
                settings.set_engine_values(engine, &values).is_err(),
                "{bad:?} cannot be a port"
            );
            assert_eq!(
                settings.to_json().unwrap(),
                before,
                "{bad:?}: nothing changed"
            );
        }
    }

    #[test]
    fn a_legacy_key_the_struct_does_not_have_is_kept_as_an_extra() {
        // a document may name a key of its own; it is stored at the top level like the others
        let registry = {
            use quickai_core::config::{load, Layer, LoadOptions, MemorySource};
            let text = DEMO.replace(
                "id = \"scale\"",
                "id = \"scale\"\nlegacy_key = \"demo_scale\"",
            );
            let source = MemorySource::new(&[("embedded:engines/demo.toml", text.as_str())]);
            quickai_core::registry::Registry::build(
                load(&[(Layer::Embedded, &source)], &LoadOptions::default()),
                &crate::prims::known(),
            )
        };
        let engine = registry.engine("demo").unwrap();
        let mut settings = Settings::default();
        let mut values = settings.engine_values(engine);
        values.insert("demo.scale".into(), v(3.0));
        settings.set_engine_values(engine, &values).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&settings.to_json().unwrap()).unwrap();
        assert_eq!(saved["demo_scale"], 3.0);
        assert!(saved
            .get("values")
            .is_none_or(|v| v.get("demo.scale").is_none()));
        assert_eq!(settings.engine_values(engine)["demo.scale"], v(3.0));
    }

    /// It holds the keys of the MCP servers: only its owner reads it, whether it is written now or an earlier version
    /// left it for anyone.
    #[test]
    #[cfg(unix)]
    fn the_file_is_its_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("settings-mode");
        let path = dir.join("settings.json");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

        Settings::default().save_to(&path);
        assert_eq!(mode(&path), 0o600);

        // saved over a file an earlier version left open
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o664)).unwrap();
        Settings::default().save_to(&path);
        assert_eq!(mode(&path), 0o600);

        // and only read: it is closed all the same
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o664)).unwrap();
        let _ = Settings::load_from(&path);
        assert_eq!(mode(&path), 0o600);

        // nothing is left beside it, and a file that is not there stays not there
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        let _ = Settings::load_from(&dir.join("not-there.json"));
        assert!(!dir.join("not-there.json").exists());
    }

    #[test]
    fn a_downloaded_jinson_is_remembered_only_while_it_is_a_file() {
        let dir = std::env::temp_dir().join(format!("quickai-jinson-set-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (at, file) = (dir.join("settings.json"), dir.join("Jinson ü 1.AppImage"));
        assert_eq!(Settings::default().jinson_file(), None);
        std::fs::write(&file, "x").unwrap();
        let mut settings = Settings::default();
        settings.set_app_value(TAB_KEY, Some("log".into()));
        settings.set_jinson_file(&dir.join("an earlier one"));
        settings.set_jinson_file(&file);
        settings.save_to(&at);
        let read = Settings::load_from(&at);
        assert_eq!(read.jinson_file(), Some(file.clone()));
        assert_eq!(read.app_value(TAB_KEY), Some(&"log".into()));

        // gone, then a folder in its place, then back
        std::fs::remove_file(&file).unwrap();
        assert_eq!(read.jinson_file(), None);
        std::fs::create_dir(&file).unwrap();
        assert_eq!(read.jinson_file(), None);
        std::fs::remove_dir(&file).unwrap();
        std::fs::write(&file, "x").unwrap();
        assert_eq!(read.jinson_file(), Some(file));

        // what somebody else wrote there
        for odd in [
            serde_json::json!(7),
            serde_json::json!(null),
            serde_json::json!(["x"]),
        ] {
            let mut settings = Settings::default();
            settings.set_app_value(JINSON_KEY, Some(odd));
            assert_eq!(settings.jinson_file(), None);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
