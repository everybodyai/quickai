use std::collections::VecDeque;
use std::path::PathBuf;

use eframe::egui;

use crate::config;
use crate::events::TrafficEvent;
use crate::gpu::{self, GpuVendor};
use crate::hardware;
use crate::jobs::Job;
use crate::launch::MachineFacts;
use crate::models::{discover_all, ModelEntry};
use crate::paths;
use crate::runtime::Session;
use crate::settings::Settings;
use engine::NamedModels;
use lookup_view::{DownloadSource, LookupView};
use quickai_core::form::{self, FormModel};
use quickai_core::plan::{HostFacts, ModelInfo, Selection};
use quickai_core::registry::Registry;
use quickai_core::value::Value;
use runtime_manager::RuntimeManager;
use values::FieldValues;

mod about_window;
mod acquire;
mod add_model;
mod added;
mod api_info;
mod capabilities;
mod catalog_view;
mod chat;
mod circles;
mod command_line;
mod compact;
mod companion;
mod configurations_ui;
mod configurations_window;
mod confirm_delete;
mod controls;
mod diagnostics;
mod dialogs;
mod engine;
mod engine_bar;
mod engine_list;
mod extras;
mod foreign_program;
mod given;
mod graphics;
#[cfg(test)]
mod graphics_tests;
mod header;
mod help;
mod icons;
mod inspector;
mod install_page;
// Jinson's icon at the foot of the sidebar, and its card (C247)
mod jinson;
mod language_list;
mod live_traffic;
mod log_pane;
mod lookup_view;
mod mcp_servers;
mod model_bar;
mod model_details;
mod model_row;
mod named_models;
mod phones;
mod placement;
mod port_taken;
mod prepare;
mod prepared_panel;
#[cfg(feature = "remote-setup")]
mod remote_models;
#[cfg(feature = "remote-setup")]
mod remote_page;
#[cfg(feature = "remote-setup")]
mod remote_run;
#[cfg(feature = "remote-setup")]
mod remote_terminal;
#[cfg(feature = "remote-setup")]
mod remote_there;
// without runs QuickAI sets up on another computer, what stands in for them: nothing runs there, nothing is drawn
#[cfg(not(feature = "remote-setup"))]
#[path = "remote_run_off.rs"]
mod remote_run;
mod remote_ui;
mod report;
mod run_bar;
mod run_settings;
mod runtime_manager;
mod settings_window;
mod shell;
mod sidebar;
mod stall;
mod stoppable;
mod system_fonts;
mod theme;
mod tools;
// talking to QuickAI: the microphone, reading aloud and hands-free (C216)
mod talk;
mod talk_needs;
// the wake word: waiting for it, and the spoken conversation it starts (C231)
mod values;
mod wake;
// a wake that is not sure, checked before anything shows (C237)
#[cfg(feature = "voice")]
mod wake_check;
// Your voice: the wake word as the person says it, recorded and learnt from (C234, C237)
#[cfg(feature = "voice")]
mod wake_voice;
mod widgets;
mod workbench;

const MAX_LOG_LINES: usize = 2000;

/// What the log pane starts with: the problems found in the configuration, if any (the notes that
/// need no action are left out). A clean start shows nothing, as it always has.
fn config_log_lines(registry: &Registry) -> VecDeque<String> {
    registry
        .diagnostics
        .iter()
        .filter(|d| d.severity != quickai_core::diag::Severity::Info)
        .flat_map(|d| {
            format!("config: {d}")
                .lines()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The answer to what the engine has loaded, when it comes (`placement.rs`).
type LoadedAnswer =
    crossbeam_channel::Receiver<Result<Vec<crate::prims::engine_models::LoadedRow>, String>>;

pub struct App {
    session: Session,
    /// The loaded documents: what engines exist and how they run.
    registry: Registry,
    /// The application's own documents, without the person's: what the engine's own strategies find is
    /// judged against these (see `foreign_program.rs`).
    embedded: Registry,
    /// A program the person has not yet said may run, which Start is waiting on.
    pending_foreign: Option<quickai_core::guard::Foreign>,
    /// A Start that waits for the person: the port the engine is to listen on here is taken (`port_taken`).
    port_taken: Option<port_taken::PortTaken>,
    /// The next Start does not look at the port again: the person answered about it.
    port_check_skip: bool,
    /// The engine in use: the one the settings name, or llama.cpp when there is no document for it.
    engine: String,
    /// What the window holds for an engine whose models the daemon lists (Ollama).
    named: NamedModels,
    /// What is known about this machine, for planning a run.
    machine: MachineFacts,
    /// What the file held when it was loaded: the keys this version does not know are saved back.
    stored: Settings,
    /// Where settings are written; `None` is where `settings.json` is kept (a test names a file of
    /// its own).
    settings_path: Option<PathBuf>,
    /// The values of the engine's fields (`llamacpp.port`, ...): what the controls show and a run uses.
    values: FieldValues,
    /// The machine, as planning and the form see it; the parts that change are set at each use.
    host_facts: HostFacts,
    /// Where the application keeps its data (`~/.quickai`), when a test says another place.
    data_dir_override: Option<String>,
    models: Vec<ModelEntry>,
    selected: usize,
    log_lines: VecDeque<String>,
    bundled_models_dir: PathBuf,
    models_dir: PathBuf,
    /// The engine's executable, wherever its document says it is (or the user chose).
    binary: PathBuf,
    missing_binary_warned: bool,
    /// The run that is going or went reached Running (so a crash was not at the start).
    run_reached_running: bool,
    /// Scratch text-edit buffer for the combined URL/path/search box — not
    /// persisted. What it means depends on its shape: a `http(s)://` URL is
    /// downloaded, an existing local file path is imported, anything else
    /// is treated as a Hugging Face search term (see the "Go" button's
    /// dynamic label right where it's used).
    model_input: String,
    download: Option<Job<String>>,
    /// Where the files of the download that is going come from (`huggingface:owner/repo`), remembered when
    /// it ends well so that a configuration can say where to get the model.
    download_source: Option<DownloadSource>,
    /// The configuration of the engine's list whose files the download that is going gets (C238 S3b).
    list_getting: Option<String>,
    /// The preparation of a configuration of the engine's list that is going (C238 S3c), and the last that failed.
    preparing: Option<prepare::Preparing>,
    prepare_failed: Option<(String, String)>,
    /// The check whether the engine runs a build the person found (C242), and the last one it does not run.
    adding: Option<Job<added::Found>>,
    cannot_run: Option<added::Cannot>,
    /// The model of the engine's list the page is to show open, once.
    list_open: Option<String>,
    /// The memory of this computer's largest card, asked of its driver for the page of an engine's list.
    list_card: engine_list::CardProbe,
    /// What the models area of an engine that runs on its own holds besides its models: the folder a
    /// file given by hand goes in, and what the last fetch did.
    bench: workbench::Bench,
    /// What the look-up of models online has said, for whichever engine is in use.
    lookup: LookupView,
    /// The window of the recommended models: what it shows and which of them are there already.
    catalog: catalog_view::CatalogView,
    total_ram_bytes: u64,
    recommended_filename: Option<String>,
    dark_mode: bool,
    show_api_info: bool,
    /// The Settings window is open (a window of its own, see `settings_window.rs`).
    show_settings: bool,
    /// The Settings were asked for while open: the window comes to the front once.
    raise_settings: bool,
    show_about: bool,
    /// Jinson's card: its download, and what went wrong.
    jinson: jinson::JinsonUi,
    /// `None` unless the user picked a custom folder in Settings; see
    /// `Settings::models_dir_override` for why this isn't always Some.
    models_dir_override: Option<PathBuf>,
    /// Scratch text-edit buffer for the Settings window, separate from the `PathBuf` above so a
    /// half-typed path doesn't take effect until "Apply" is clicked.
    models_dir_input: String,
    settings_error: Option<String>,
    /// Off by default — see `Settings::enable_traffic_proxy`.
    enable_traffic_proxy: bool,
    active_tab: Tab,
    traffic: VecDeque<TrafficTurn>,
    /// `None` shows every session at once; `Some(session_key)` filters the
    /// Live traffic tab down to just that conversation — see `TrafficTurn::session`.
    selected_session: Option<String>,
    /// GPU vendor(s) this machine looks like it has — see `gpu::detect`.
    /// Best-effort and computed once; only used to warn about a vendor-
    /// locked llama.cpp build (CUDA/ROCm) that won't match the hardware.
    gpu_vendors: Vec<GpuVendor>,
    /// The binary box, the installed builds and the look-up of new ones (Settings → Advanced).
    runtime: RuntimeManager,
    /// A delete awaiting user confirmation — see `PendingDelete` and
    /// `show_confirm_delete_modal`.
    pending_delete: Option<PendingDelete>,
    /// Each frame beats, and a thread looks at how long ago (see `stall.rs`).
    heartbeat: stall::Heartbeat,
    /// When a window of its own was last open: the watcher goes on watching a while after one closes.
    window_open_at: Option<std::time::Instant>,
    /// Problem reports (C202): what broke waits here to be shown, for the person to post if they want.
    reports: report::ReportsUi,
    /// The program that goes with the engine in use (Open WebUI beside Ollama), if the engine has one:
    /// its settings, its builds and a run of its own (see `companion.rs`).
    companion: Option<companion::Companion>,
    /// The window's state for an engine is the companion's for the length of a call (`as_companion`).
    in_companion: bool,
    /// Something asked for the settings to be written while the companion's state was in the window: they
    /// are written when the call is over, whole.
    save_wanted: std::cell::Cell<bool>,
    /// The delete that waits for an answer was asked in the companion's section: it is answered there.
    delete_of_companion: bool,
    /// Where the configurations and the other documents are read from and written to.
    config_dirs: config::ConfigDirs,
    /// The configuration in use, and the questions the title row asks about it.
    configs: configurations_ui::Configs,
    /// The window that keeps the configurations is open (a window of its own, see
    /// `configurations_window.rs`).
    show_configurations: bool,
    /// It was asked for while open: it comes to the front once.
    raise_configurations: bool,
    /// The person pressed the chat button that sets the companion up: the Settings show its page the next time
    /// they are drawn, whatever page they were on.
    companion_section_wanted: bool,
    /// The page's "Choose a version..." (or *Manage engines...*) was pressed: the Settings show the page of the
    /// program's builds the next time they are drawn.
    advanced_section_wanted: bool,
    /// The page of the Settings that is shown (C190): the one last chosen, while the application runs.
    settings_page: settings_window::SettingsPage,
    /// The delete that waits for an answer was asked for in the main window (the list of models, the page): its
    /// question is asked there, and not in Settings.
    delete_asked_in_window: bool,
    /// The person chose another model for the server that runs one that cannot be swapped in place (llama.cpp):
    /// the server is stopped and started again with it.
    restart_with_selected: bool,
    /// The conversation of the Chat tab, with the model that runs.
    chat: chat::Chat,
    /// The MCP servers QuickAI runs for the chat (C204).
    tools: tools::Tools,
    talk: talk::Talk,
    /// The words the list of models is narrowed to (a box over it, when the list is long).
    model_filter: String,
    /// The model whose details are in a window of their own (`model_details.rs`), by its name.
    details_of: Option<String>,
    /// The other computers the models can run on, the one they run on, and the tunnel of the run (`remote_ui.rs`).
    remote: remote_ui::RemoteState,
    /// The door phones come in by, and its tab (C236).
    phones: phones::Phones,
    /// The application's icon as a picture the title row draws; made when the first frame needs it.
    logo: Option<egui::TextureHandle>,
    /// About's tab, and the partners' icons it shows, made when that tab is first shown.
    about_tab: about_window::AboutTab,
    partner_logos: Vec<egui::TextureHandle>,
    /// *Add a model* is open (a window; a first run has it on the page instead).
    add_model_open: bool,
    /// *Add a model* was asked for again while open: it comes to the front.
    raise_add_model: bool,
    /// The same for the window of a model's details, and for About.
    raise_details: bool,
    raise_about: bool,
    /// The box of *Add a model* is to be given the keyboard on the next frame.
    focus_add_box: bool,
    /// Help: a window of its own, its page, and what it shows in the main window (`help.rs`).
    help: help::HelpState,
    /// *Change* is open under the model's name.
    change_open: bool,
    /// The window of the chat's options was asked for again while it is open: it comes to the front.
    raise_chat_options: bool,
    /// The sidebar is shown (UI v3, C203): its button at its head puts it away, and the bar's brings it back. Kept
    /// for the next start, as the panel's is.
    sidebar_open: bool,
    /// The panel at the right of the page (how it runs; Connect an app while it runs) is open (UI v3, C203).
    panel_open: bool,
    /// The panel was opened with the bar's button: it shows in a window too narrow for it to show by itself.
    panel_asked: bool,
    /// The panel is drawn this frame (worked out before the bar, whose button is lit with it).
    panel_shown: bool,
    /// The log is open under the page (the bar's log button).
    dock_open: bool,
    /// What the page shows: the model, or a page of the sidebar.
    view: MainView,
    /// Custom was chosen among the presets: the fields are shown whatever the context size is.
    change_custom: bool,
    /// How the person chose the context (the suggested length, a length of the grid, or a number of their own), kept
    /// for the next model and the next start (`app.run_choice`); none until they chose, or the numbers said it.
    run_choice: Option<run_settings::RunChoice>,
    /// The choice the numbers said when nobody had kept one (at the start, or a configuration taken up): while it is still
    /// the choice it is not written, so a file the person never chose in keeps the keys it had.
    derived_choice: Option<run_settings::RunChoice>,
    /// The graphics cards of the installed llama.cpp, with their memory (C213).
    devices: graphics::Devices,
    /// What the selected model's file says of it (its layers, its longest context, what a token takes), for that file.
    facts: Option<(PathBuf, Option<quickai_core::gguf::ModelFacts>)>,
    /// Where the model runs is fitted to the cards (Auto) until the person chooses it; picking a model puts it back.
    gpu_auto: bool,
    /// The cards the engine named in its log, for an engine that finds them itself (Ollama's `inference compute`
    /// lines, C213), and whether a run started since they were said: its first card says them anew.
    engine_cards: Vec<crate::devices::Device>,
    cards_said_anew: bool,
    /// What the engine said it has loaded the last time it was asked (`[models] loaded`, C213): the model that runs,
    /// with how much of it is on the cards; and the question in flight, with when it was asked.
    loaded: Option<crate::prims::engine_models::LoadedRow>,
    /// The model the engine was asked about, and how many times since it loaded.
    loaded_asks: Option<(String, u32)>,
    loaded_asked: Option<(std::time::Instant, Option<LoadedAnswer>)>,
    /// A run went wrong since the log was last looked at: its tab has a red dot.
    log_unread: bool,
    /// The MCP servers being asked why they gave no tools: what the log says, when each has answered.
    mcp_checks: Vec<crossbeam_channel::Receiver<String>>,
    /// The state of the server the last frame, to see a run end in a crash once.
    seen_state: Option<crate::events::ServerState>,
    /// When Start was last pressed: Stop, which takes its place, does not take the second click of a double-click.
    start_pressed_at: Option<std::time::Instant>,
}

/// What the page shows (UI v3, C203): the chosen model, or a page of the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum MainView {
    /// The chosen model: its chat, with the bar and the panel.
    #[default]
    Model,
    /// The recommended models (`catalog_view.rs`).
    Recommended,
    /// The MCP servers of the engine.
    Tools,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    /// The log (the dock's first tab before the chat was the page's).
    Main,
    Live,
    /// The conversation with the model that runs (`chat.rs`).
    Chat,
    /// A shell on the computer QuickAI sets up that is shown, when Settings has it on (`remote_terminal.rs`, C228).
    Terminal,
}

/// One request/response pair shown in the Live traffic tab. `response` fills
/// in as it streams; `done`/`error` mark when there's nothing more coming.
struct TrafficTurn {
    id: u64,
    /// Which conversation this is part of — see `TrafficEvent::Request`'s doc.
    session: String,
    method: String,
    path: String,
    prompt: Option<String>,
    /// Best-effort description of any documents/images sent alongside the
    /// prompt — see `TrafficEvent::Request::attachments`.
    attachments: Vec<String>,
    response: String,
    done: bool,
    error: Option<String>,
    /// When the request came in, and when its answer ended (or failed): the Live tab says how long ago
    /// and how long it took.
    started: std::time::Instant,
    ended: Option<std::time::Instant>,
    /// The prompt is what a tool gave back, not what the person said.
    from_tool: bool,
    /// The tools the model was offered: their names, and the list as it was sent.
    tools: Option<(Vec<String>, String)>,
    /// The tools the model asked for, their arguments filled in as they are written.
    calls: Vec<quickai_core::decode::CallPart>,
    /// The request and its answer as they were sent, for messages that are not a conversation's.
    asked_whole: Option<String>,
    answered_whole: Option<String>,
    /// A message between QuickAI and an MCP server, and which of them sent it.
    mcp: Option<Mcp>,
}

/// Whose message of an MCP server's an exchange of the Live traffic tab is.
struct Mcp {
    server: String,
    from_server: bool,
}

impl TrafficTurn {
    fn new(id: u64, session: String, method: String, path: String) -> TrafficTurn {
        TrafficTurn {
            id,
            session,
            method,
            path,
            prompt: None,
            attachments: Vec::new(),
            response: String::new(),
            done: false,
            error: None,
            started: std::time::Instant::now(),
            ended: None,
            from_tool: false,
            tools: None,
            calls: Vec::new(),
            asked_whole: None,
            answered_whole: None,
            mcp: None,
        }
    }

    /// Adds what a reply says of the tools it asks for: a part goes on with the call it numbers, or with the last one.
    fn add_calls(&mut self, parts: Vec<quickai_core::decode::CallPart>) {
        for part in parts {
            let goes_on = match (part.index, &part.name) {
                (Some(n), _) => self.calls.iter_mut().rev().find(|c| c.index == Some(n)),
                (None, None) => self.calls.last_mut(),
                (None, Some(_)) => None,
            };
            match goes_on {
                Some(call) => {
                    call.arguments.push_str(&part.arguments);
                    if call.name.is_none() {
                        call.name = part.name;
                    }
                }
                None => self.calls.push(part),
            }
        }
    }
}

const MAX_TRAFFIC_TURNS: usize = 200;

/// A destructive delete waiting on user confirmation via a modal — see
/// `show_confirm_delete_modal`. Holding the info needed to both describe
/// and perform the delete means the modal doesn't need to re-derive it
/// (or risk acting on a stale index) once the user confirms.
enum PendingDelete {
    Model {
        filename: String,
        path: PathBuf,
    },
    Build {
        label: String,
        install_dir: PathBuf,
    },
    /// An install that stopped before it was whole.
    Unfinished {
        label: String,
        dir: PathBuf,
    },
    /// A build the person added to the engine's list; `own`: made of files of theirs, which stay.
    Added {
        id: String,
        name: String,
        own: bool,
    },
    /// A model an engine keeps and lists by name, removed by asking the engine.
    Listed {
        name: String,
    },
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings = Settings::load();
        let config_dirs = config::ConfigDirs::from_environment();
        let registry = config::build_registry(&config_dirs);
        theme::apply(&cc.egui_ctx, settings.dark_mode);
        let mut app = Self::build(
            settings,
            registry,
            hardware::total_ram_bytes(),
            gpu::detect(),
            None,
        );
        app.config_dirs = config_dirs;
        // the first start with configurations keeps what the person had set as their Default
        app.adopt_working_state();
        // how the model runs, as the person chose it last (with no choice kept, as the numbers say)
        app.take_up_run_choice();
        app.watch_the_window(cc.egui_ctx.clone());
        app.start_reports();
        app
    }

    /// Starts the thread that writes down the times the window stops answering.
    fn watch_the_window(&self, ctx: egui::Context) {
        #[cfg(target_os = "linux")]
        // SAFETY: gettid takes no arguments and cannot fail.
        let thread = Some(unsafe { libc::gettid() } as u32);
        #[cfg(not(target_os = "linux"))]
        let thread = None;
        self.heartbeat.watch(
            ctx,
            PathBuf::from(&self.host_facts.data_dir).join("ui-stalls.log"),
            thread,
            stall::LIMIT,
            stall::TICK,
        );
    }

    /// What is running that the window is showing and that goes on without it, for the watcher to know
    /// that a window which draws nothing is stuck and not just idle.
    fn running_now(&self) -> Option<&'static str> {
        if let Some(what) = self.companion_running_now() {
            Some(what)
        } else if self.runtime.install.is_some() {
            Some("an install")
        } else if self.runtime.delete.is_some() {
            Some("a delete")
        } else if self.download.is_some() {
            Some("a download")
        } else if self.runtime.lookup_rx.is_some() {
            Some("a look-up")
        } else {
            None
        }
    }

    /// What the watcher watches the window for: what is running, or else a window of its own that is open or was
    /// closed a moment ago. A window that stops answering as another closes would otherwise leave no record: nothing
    /// is running then.
    fn watched_now(&mut self) -> Option<&'static str> {
        /// How long after a window closed it is still watched.
        const AFTER: std::time::Duration = std::time::Duration::from_secs(10);
        let open = self.add_model_open
            || self.show_settings
            || self.show_configurations
            || self.help.open
            || self.show_about
            || self.details_of.is_some()
            || self.chat.show_instructions
            || self.remote.show_window
            || !self.reports.waiting.is_empty();
        if open {
            self.window_open_at = Some(std::time::Instant::now());
        }
        self.running_now().or_else(|| {
            self.window_open_at
                .filter(|at| at.elapsed() < AFTER)
                .map(|_| stall::OTHER_WINDOW)
        })
    }

    /// The application's state for these settings and documents. `settings_path` is where they are
    /// written (`None`: where `settings.json` is kept); the machine is what the caller found out
    /// about it.
    pub(crate) fn build(
        settings: Settings,
        registry: Registry,
        total_ram_bytes: u64,
        gpu_vendors: Vec<GpuVendor>,
        settings_path: Option<PathBuf>,
    ) -> Self {
        Self::build_in(
            settings,
            registry,
            total_ram_bytes,
            gpu_vendors,
            settings_path,
            None,
        )
    }

    /// As `build`, with the data directory the engines keep their own things in (`None`: the real one,
    /// below the home): a test's own, so that what starting an engine makes is made in its scratch
    /// directory and nowhere else.
    pub(crate) fn build_in(
        settings: Settings,
        registry: Registry,
        total_ram_bytes: u64,
        gpu_vendors: Vec<GpuVendor>,
        settings_path: Option<PathBuf>,
        data_dir: Option<String>,
    ) -> Self {
        let mut log_lines = config_log_lines(&registry);
        let voice = crate::voice::settings::VoiceSettings::from_value(settings.voice());
        #[cfg(feature = "voice")]
        crate::voice::clean::set_enabled(voice.clean_mic);
        let (engine, note) = config::engine_in_use(&registry, &settings);
        log_lines.extend(note);
        let values = FieldValues::from_settings(&settings, registry.engine(&engine));
        let machine = MachineFacts::detect(total_ram_bytes, &gpu_vendors);

        let mut app = Self {
            session: Session::new(),
            embedded: config::build_registry(&config::ConfigDirs::default()),
            pending_foreign: None,
            port_taken: None,
            port_check_skip: false,
            registry,
            engine,
            named: NamedModels::default(),
            host_facts: HostFacts::default(),
            data_dir_override: data_dir,
            machine,
            values,
            dark_mode: settings.dark_mode,
            enable_traffic_proxy: settings.enable_traffic_proxy,
            stored: settings,
            settings_path,
            models: Vec::new(),
            selected: 0,
            log_lines,
            bundled_models_dir: paths::bundled_models_dir(),
            models_dir: PathBuf::new(),
            binary: PathBuf::new(),
            missing_binary_warned: false,
            run_reached_running: false,
            model_input: String::new(),
            bench: workbench::Bench::default(),
            download: None,
            download_source: None,
            list_getting: None,
            preparing: None,
            prepare_failed: None,
            adding: None,
            cannot_run: None,
            list_open: None,
            list_card: engine_list::CardProbe::default(),
            lookup: LookupView::default(),
            catalog: catalog_view::CatalogView::default(),
            total_ram_bytes,
            recommended_filename: None,
            show_api_info: false,
            show_settings: false,
            raise_settings: false,
            show_about: false,
            jinson: jinson::JinsonUi::default(),
            models_dir_override: None,
            models_dir_input: String::new(),
            settings_error: None,
            active_tab: Tab::Chat,
            traffic: VecDeque::new(),
            selected_session: None,
            gpu_vendors,
            runtime: RuntimeManager::default(),
            pending_delete: None,
            heartbeat: stall::Heartbeat::new(),
            window_open_at: None,
            reports: report::ReportsUi::default(),
            companion: None,
            in_companion: false,
            save_wanted: std::cell::Cell::new(false),
            delete_of_companion: false,
            config_dirs: config::ConfigDirs::default(),
            configs: configurations_ui::Configs::new(),
            show_configurations: false,
            raise_configurations: false,
            companion_section_wanted: false,
            advanced_section_wanted: false,
            settings_page: settings_window::SettingsPage::default(),
            delete_asked_in_window: false,
            restart_with_selected: false,
            chat: chat::Chat::default(),
            tools: tools::Tools::default(),
            talk: talk::Talk::new(voice),
            model_filter: String::new(),
            details_of: None,
            remote: remote_ui::RemoteState::default(),
            phones: phones::Phones::default(),
            logo: None,
            about_tab: about_window::AboutTab::default(),
            partner_logos: Vec::new(),
            add_model_open: false,
            raise_add_model: false,
            raise_details: false,
            raise_about: false,
            focus_add_box: false,
            help: help::HelpState::default(),
            change_open: false,
            raise_chat_options: false,
            sidebar_open: true,
            panel_open: true,
            panel_asked: false,
            panel_shown: false,
            dock_open: false,
            view: MainView::Model,
            change_custom: false,
            run_choice: None,
            derived_choice: None,
            devices: graphics::Devices::default(),
            facts: None,
            gpu_auto: true,
            engine_cards: Vec::new(),
            cards_said_anew: true,
            loaded: None,
            loaded_asked: None,
            loaded_asks: None,
            log_unread: false,
            mcp_checks: Vec::new(),
            seen_state: None,
            start_pressed_at: None,
        };
        // the other computers the models can run on, and the one they run on
        app.remote.remotes = app.stored.remotes();
        app.remote.runner = app.stored.runner();
        // and whether the conversations are kept, and whether the log was open under the page (on which of its tabs)
        app.chat.keep = app.stored.keep_chats();
        (app.active_tab, app.dock_open) = match app.stored.tab().as_deref() {
            Some("log") => (Tab::Main, true),
            Some("live") => (Tab::Live, true),
            _ => (Tab::Chat, false),
        };
        // and the sides of the window that were put away
        app.sidebar_open = !app.stored.sidebar_hidden();
        app.panel_open = !app.stored.panel_hidden();
        // the executable, the models and the panels' state of the engine in use
        app.load_engine_state();
        // and the configuration in use: the one the settings name, else the Default
        app.find_active_configuration();
        app
    }

    /// The model the picker has selected, as the form and the planner know a model.
    fn selected_model_info(&self) -> Option<ModelInfo> {
        self.models.get(self.selected).map(|m| m.info())
    }

    /// What the form and the planner are asked about: the engine, the model and the field values.
    fn form_selection(&self) -> Selection {
        let mut selection = Selection::new(&self.engine);
        selection.model = self.selected_model_info();
        selection.values = self.values.map().clone();
        selection
    }

    /// The machine as the form sees it: with the executable that is in use now and whether the
    /// server is running (starting, running or stopping).
    fn form_facts(&self) -> HostFacts {
        let mut facts = self.host_facts.clone();
        facts.binary = Some(self.binary.display().to_string());
        // while the window holds the companion's state where it reads "the engine's", whether a program runs is a
        // question about the companion's own run: Open WebUI's box can be ticked while Ollama runs
        match self.companion.as_ref().filter(|_| self.in_companion) {
            Some(companion) => {
                facts.session_running = companion.session.is_active();
                facts.session_attached = false;
            }
            None => {
                facts.session_running = self.session.is_active();
                facts.session_attached = self.session.attached();
            }
        }
        facts
    }

    /// The engine's settings, as they are right now. `None` only when the engine document is
    /// missing, which a test of the embedded documents rules out.
    fn form(&self) -> Option<FormModel> {
        FormModel::build(&self.registry, &self.form_selection(), &self.form_facts()).ok()
    }

    /// Whether the engine uses the GPU: its own `gpu_offload` fact, which feeds the speed estimate
    /// and the model recommendation. Offload counts as on when the form cannot say.
    fn gpu_offload(&self) -> bool {
        self.form()
            .and_then(|form| form.derived("gpu_offload").and_then(Value::as_bool))
            .unwrap_or(true)
    }

    /// Picking a model re-derives the fields that depend on it (the context size), as it always has.
    fn apply_model_defaults(&mut self) {
        if self.selected_model_info().is_none() {
            return;
        }
        // the person's choice of how it runs is kept: the new model runs the same way, with its own numbers
        let kept = self.context_now();
        self.refresh_facts();
        self.apply_model_defaults_only();
        self.reapply_run_choice(kept);
    }

    /// The defaults the engine's document gives the selected model, and nothing else.
    fn apply_model_defaults_only(&mut self) {
        if let Ok(edits) = form::recompute(
            &self.registry,
            &self.form_selection(),
            &self.form_facts(),
            "model",
        ) {
            self.values.apply(edits);
        }
    }

    fn refresh_recommendation(&mut self) {
        // what this computer's memory says is nothing to go by for models that run on another one
        // nor is it for an engine that prepares its models: their fit is the engine's own measure (Strata, C238 S4)
        self.recommended_filename = if self.remote_in_use().is_some() || self.engine_prepares() {
            None
        } else {
            hardware::recommend(&self.models, self.total_ram_bytes, self.gpu_offload())
        };
    }

    /// The port the engine is on: the one chosen, else the default of the field the document marks as the public one
    /// (the one the run is planned with), else the engine's own.
    fn port(&self) -> u16 {
        // through a tunnel, the engine is on the tunnel's port here
        if let Some(port) = self.tunnel_port() {
            return port;
        }
        self.values
            .int("port")
            .and_then(|n| u16::try_from(n).ok())
            .or_else(|| self.engine_doc().and_then(|e| e.default_port()))
            .unwrap_or(8080)
    }

    /// The custom llama-server the user chose, if any.
    fn bin_override(&self) -> Option<PathBuf> {
        self.values.text("bin_override").map(PathBuf::from)
    }

    fn set_bin_override(&mut self, path: Option<PathBuf>) {
        // the program that came with the application, beside its executable, is the one it finds by itself: its path
        // is not kept, since a package such as an AppImage is opened at another place every time it starts
        let beside_us = |p: &PathBuf| {
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(PathBuf::from));
            exe_dir.is_some_and(|dir| p.parent() == Some(dir.as_path()))
        };
        match path {
            Some(path) if !beside_us(&path) => {
                self.values.set("bin_override", path.display().to_string())
            }
            _ => self.values.clear("bin_override"),
        }
    }

    /// Re-scans both models folders, keeping the current selection if it's
    /// still present. Shared by the Refresh button and the Settings
    /// "Apply"/"Reset to default" actions on the downloaded-models folder.
    fn rescan_models(&mut self) {
        let current = self.models.get(self.selected).map(|m| m.filename.clone());
        self.models = self.scan_models();
        // the files of the page of an engine that runs on its own are looked at again with them
        self.bench.files_at = None;
        if self.runs_alone() {
            // the results of a look-up say which of their files are there: a file the page fetched, or one put
            // in by hand, counts
            self.refresh_catalog_have();
        }
        self.selected = current
            .and_then(|f| self.models.iter().position(|m| m.filename == f))
            .unwrap_or(0);
        self.refresh_recommendation();
    }

    /// The models both folders hold, named as the picker shows them: what the file says, else what the
    /// recommended list calls it, with a sentence about the mode it is started in when its record
    /// names one.
    fn scan_models(&self) -> Vec<ModelEntry> {
        let sources = self.model_sources();
        let mut models = if sources.is_empty() {
            discover_all(
                &self.bundled_models_dir,
                &self.models_dir,
                &self.companion_patterns(),
            )
        } else {
            crate::models::discover_in_sources(&sources, &self.companion_patterns())
        };
        if let Some(engine) = self.engine_doc() {
            let list = quickai_core::models::recommended(&self.registry, engine);
            crate::models::name_from_list(&mut models, &crate::models::names_from_list(&list));
            let labels: Vec<(String, String)> = quickai_core::models::modes(engine)
                .iter()
                .map(|m| (m.id.clone(), m.label.clone()))
                .collect();
            crate::models::say_modes(&mut models, &labels);
        }
        self.name_prepared(&mut models);
        models
    }

    /// The patterns of the files that go with a model and are not models themselves (`mmproj*.gguf`):
    /// what the engine's bundles say, so the picker lists weights only.
    fn companion_patterns(&self) -> Vec<String> {
        self.engine_doc()
            .map(|e| {
                quickai_core::lookup::bundle::companion_patterns(quickai_core::models::bundles(e))
            })
            .unwrap_or_default()
    }

    fn push_log(&mut self, line: String) {
        self.log_lines.push_back(line);
        while self.log_lines.len() > MAX_LOG_LINES {
            self.log_lines.pop_front();
        }
    }

    /// What a button of a form asked for, by the id its document gave it. An id this version does
    /// not know is said in the log, and nothing is guessed.
    fn invoke(&mut self, action: &str) {
        match action {
            "open:settings" => self.open_settings(),
            other if other.starts_with("open:settings.") => self.open_settings(),
            other if other.starts_with("focus_field:") => {
                // the field is where it is shown: Settings for an advanced one, and for a primary one the panel does
                // not show (the port, C212); the panel for the context (Other…, opened) and the graphics
                let id = &other["focus_field:".len()..];
                let section = self
                    .engine_doc()
                    .and_then(|e| e.doc.fields.iter().find(|f| f.id == id))
                    .and_then(|f| f.ui.section.clone());
                // the fields of a companion are all on its page of the Settings; the engine's are on the page of its program,
                // of how it is started or the first one (C190)
                if self.in_companion {
                    self.companion_section_wanted = true;
                    self.open_settings();
                } else if section.as_deref().unwrap_or("advanced") != "primary"
                    || !self.panel_shows_field(id)
                {
                    let program = self
                        .form()
                        .and_then(|f| f.field(id).cloned())
                        .is_some_and(|f| settings_window::is_program_field(&f));
                    self.settings_page = match section.as_deref().unwrap_or("advanced") {
                        "advanced" if program => settings_window::SettingsPage::Program,
                        "advanced" | "primary" => settings_window::SettingsPage::Start,
                        _ => settings_window::SettingsPage::General,
                    };
                    self.open_settings();
                } else {
                    self.change_open = true;
                    self.change_custom = id == "ctx_size" || self.context_field().is_none();
                    self.panel_open = true;
                    self.panel_asked = true;
                }
                self.push_log(format!("[quickai] Look at the `{id}` setting."));
            }
            other => self.push_log(format!(
                "[quickai] A button asked for `{other}`, which this version of QuickAI does not do"
            )),
        }
    }

    /// The settings as they are now: the keys this version does not know come back from the file as it
    /// was loaded, the application's own two settings from here, and the fields of the engine in use
    /// through their `legacy_key`s (or under `values`). The settings of the engines that are not in
    /// use, and the choice of engine, are as they were.
    fn settings_now(&self) -> Settings {
        let mut settings = self.stored.clone();
        settings.dark_mode = self.dark_mode;
        // the log under the page is kept open for the next start, on the tab it was on (C203)
        settings.set_tab(match (self.dock_open, self.active_tab) {
            (false, _) | (true, Tab::Chat) => "chat",
            (true, Tab::Main) => "log",
            (true, Tab::Live) => "live",
            // a shell there is opened again by the person, not by a start of the window
            (true, Tab::Terminal) => "log",
        });
        settings.set_run_choice(
            self.run_choice_to_keep()
                .map(run_settings::RunChoice::key)
                .as_deref(),
        );
        settings.set_sidebar_hidden(!self.sidebar_open);
        settings.set_panel_hidden(!self.panel_open);
        settings.set_configuration_unnamed(self.configs.unnamed);
        settings.set_voice(self.talk.settings.to_value());
        settings.enable_traffic_proxy = self.enable_traffic_proxy;
        if let Some(engine) = self.registry.engine(&self.engine) {
            let mut values = self.values.clone();
            match self.models.get(self.selected) {
                Some(m) => values.set("last_model", m.filename.clone()),
                None => values.clear("last_model"),
            }
            // the models folder is the setting of an engine whose models are files
            if !self.lists_models() {
                match &self.models_dir_override {
                    Some(dir) => values.set("models_dir", dir.display().to_string()),
                    None => values.clear("models_dir"),
                }
            }
            // Every value the controls can produce fits its key; if one somehow does not, the
            // engine's keys keep what the file had rather than a half-written file.
            let _ = settings.set_engine_values(engine, values.map());
        }
        // and the program that goes with it keeps its own, in the same file under its own keys
        if let Some(companion) = &self.companion {
            if let (Some(engine), Some(slot)) =
                (self.registry.engine(&companion.id), companion.slot_values())
            {
                let _ = settings.set_engine_values(engine, slot.map());
            }
        }
        settings
    }

    /// Writes `settings.json`. While the companion's state is in the window the file is not written
    /// from it: it says that it wants to be, and the call that put the state there writes it when it is over.
    fn save_settings(&self) {
        if self.in_companion {
            self.save_wanted.set(true);
            return;
        }
        self.write_settings(&self.settings_now());
    }

    fn write_settings(&self, settings: &Settings) {
        match &self.settings_path {
            Some(path) => settings.save_to(path),
            None => settings.save(),
        }
    }

    /// A run that ends in a crash puts a dot on the log, once, and opens the log under the page (C203): what went wrong
    /// is in it.
    pub(super) fn follow_the_run(&mut self) {
        let state = self.session.state();
        if state == crate::events::ServerState::Crashed
            && self.seen_state != Some(crate::events::ServerState::Crashed)
        {
            self.log_unread = true;
            self.dock_open = true;
            self.active_tab = Tab::Main;
        }
        self.seen_state = Some(state);
    }

    fn add_turn(&mut self, turn: TrafficTurn) {
        if self.traffic.len() >= MAX_TRAFFIC_TURNS {
            self.traffic.pop_front();
        }
        self.traffic.push_back(turn);
    }

    /// Applies one `TrafficEvent`, of a proxy or of an MCP server, to the Live traffic tab's turn list.
    fn apply_traffic_event(&mut self, event: TrafficEvent) {
        match event {
            TrafficEvent::Request {
                id,
                session,
                method,
                path,
                prompt,
                attachments,
                more,
            } => self.add_turn(TrafficTurn {
                prompt,
                attachments,
                from_tool: more.from_tool,
                tools: more.tools,
                asked_whole: more.whole,
                ..TrafficTurn::new(id, session, method, path)
            }),
            TrafficEvent::ResponseCalls { id, calls } => {
                if let Some(turn) = self.traffic.iter_mut().rev().find(|t| t.id == id) {
                    turn.add_calls(calls);
                }
            }
            TrafficEvent::McpAsked {
                id,
                server,
                from_server,
                method,
                words,
                whole,
                answer_comes,
                at,
            } => self.add_turn(TrafficTurn {
                prompt: (!words.is_empty()).then_some(words),
                asked_whole: whole,
                done: !answer_comes,
                started: at,
                mcp: Some(Mcp {
                    server: server.clone(),
                    from_server,
                }),
                ..TrafficTurn::new(id, format!("mcp {server}"), "MCP".to_string(), method)
            }),
            TrafficEvent::McpAnswered {
                id,
                words,
                whole,
                at,
            } => {
                if let Some(turn) = self.traffic.iter_mut().rev().find(|t| t.id == id) {
                    match words {
                        Ok(words) => turn.response = words,
                        Err(why) => turn.error = Some(why),
                    }
                    turn.answered_whole = whole;
                    turn.done = true;
                    turn.ended = Some(at);
                }
            }
            TrafficEvent::ResponseDelta { id, text } => {
                if let Some(turn) = self.traffic.iter_mut().rev().find(|t| t.id == id) {
                    turn.response.push_str(&text);
                }
            }
            TrafficEvent::ResponseDone {
                id,
                full_text,
                whole,
            } => {
                if let Some(turn) = self.traffic.iter_mut().rev().find(|t| t.id == id) {
                    if let Some(text) = full_text {
                        turn.response = text;
                    }
                    turn.answered_whole = whole;
                    turn.done = true;
                    turn.ended = Some(std::time::Instant::now());
                }
            }
            TrafficEvent::ResponseError { id, message } => {
                if let Some(turn) = self.traffic.iter_mut().rev().find(|t| t.id == id) {
                    turn.error = Some(message);
                    turn.done = true;
                    turn.ended = Some(std::time::Instant::now());
                }
            }
        }
    }

    /// Drains the in-flight download's channel, if any. On completion,
    /// re-scans models_dir (the new file is now sitting there) and selects
    /// it; on failure, logs, and scans all the same: the weights of a bundle
    /// are there when only a file after them failed.
    /// Stops the download that is going. Its worker throws away what it fetched at its next chunk, and the window
    /// does not wait for that: a connection that stalled says nothing until it ends.
    pub(super) fn cancel_download(&mut self) {
        let Some(mut job) = self.download.take() else {
            return;
        };
        job.cancel();
        for line in job.take_statuses() {
            self.push_log(line);
        }
        self.push_log(format!("Download of {} cancelled.", job.label));
        self.download_source = None;
        self.bench_cancelled();
        self.rescan_models();
    }

    fn poll_download(&mut self) {
        let Some(mut job) = self.download.take() else {
            return;
        };
        // what the job said on the way, which polling is what gathers: the last of it comes with the end
        let outcome = job.poll();
        for line in job.take_statuses() {
            self.push_log(line);
        }
        let source = if outcome.is_some() {
            self.download_source.take()
        } else {
            None
        };
        match outcome {
            Some(Ok(filename)) => {
                self.push_log(format!("Download complete: {filename}"));
                // Add a model has done what it was opened for: the page shows the model, picked (UI v2). ComfyUI's
                // results are on its page, where several files are fetched one after the other: they stay
                if !self.runs_alone() {
                    self.add_model_open = false;
                    self.lookup.open = false;
                }
                // where it came from is remembered, in the data directory and not in the models folder
                if let Some(source) = source {
                    if let Ok(meta) = std::fs::metadata(self.models_dir.join(&filename)) {
                        let _ = crate::sources::remember_where(
                            std::path::Path::new(&self.host_facts.data_dir),
                            &filename,
                            meta.len(),
                            &source.place,
                            source.path.as_deref(),
                            source.revision.as_deref(),
                        );
                    }
                }
                self.catalog.note = None;
                self.bench_fetched();
                let current = self.models.get(self.selected).map(|m| m.filename.clone());
                self.models = self.scan_models();
                // and the files of the page of an engine that runs on its own, which the fetch added to
                self.bench.files_at = None;
                if self.catalog.open || self.lookup.open {
                    self.refresh_catalog_have();
                }
                self.selected = self
                    .models
                    .iter()
                    .position(|m| m.filename == filename)
                    .or_else(|| {
                        current
                            .as_ref()
                            .and_then(|f| self.models.iter().position(|m| m.filename == *f))
                    })
                    .unwrap_or(0);
                // a model chosen anew gets its own defaults, as a click on it in the list gives them (a context
                // size made for a small model was kept for a big one)
                let chosen = self.models.get(self.selected).map(|m| m.filename.clone());
                if chosen != current {
                    self.apply_model_defaults();
                    self.leave_configuration_for_model();
                }
                self.refresh_recommendation();
                self.save_settings();
            }
            Some(Err(msg)) if msg == crate::jobs::CANCELLED => {
                self.push_log(format!("Download of {} cancelled.", job.label));
                self.bench_cancelled();
                self.rescan_models();
            }
            Some(Err(msg)) => {
                self.push_log(format!("Download failed: {msg}"));
                self.catalog.note = Some(format!("Download failed: {msg}"));
                self.bench_failed(&msg);
                self.rescan_models();
            }
            None => self.download = Some(job),
        }
    }
}

/// A function that asks the window to repaint soon, however many times it is asked: an install or a
/// download says something many times a second, and a window that repaints for each of them is busy for
/// nothing (and, hidden or slow, busy waiting for the display).
pub(crate) fn calm_wake(ctx: egui::Context) -> impl Fn() + Send + Sync + 'static {
    move || ctx.request_repaint_after(std::time::Duration::from_millis(150))
}

impl eframe::App for App {
    /// Minimized, eframe draws no frame and calls only this: a conversation the wake word started goes on by voice
    /// (C231). Shown, `ui` does all of it.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().minimized == Some(true)) {
            self.poll_chat();
            self.poll_tools(ctx);
            self.poll_talk_hidden(ctx);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let watched = self.watched_now();
        self.heartbeat.beat(watched);
        for notice in self.heartbeat.take_notices() {
            self.push_log(notice);
        }
        if self.runtime.hint.is_some() {
            // the answer comes from a thread, and an idle window draws nothing until it is asked to
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        }
        let mut new_lines = Vec::new();
        let mut new_traffic = Vec::new();
        self.session
            .poll(&mut |line| new_lines.push(line), &mut |evt| {
                new_traffic.push(evt)
            });
        for line in new_lines {
            self.note_log_line(&line);
            self.note_engine_card(&line);
            self.explain_mcp_line(&line, ui.ctx());
            self.push_log(line);
        }
        self.poll_mcp_checks();
        for evt in new_traffic {
            self.apply_traffic_event(evt);
        }
        self.poll_download();
        self.poll_preparing(ui.ctx());
        self.poll_adding(ui.ctx());
        self.poll_lookup();
        self.poll_runtime_manager();
        self.poll_companion(ui.ctx());
        self.poll_named_models(ui.ctx());
        self.poll_loaded(ui.ctx());
        self.poll_chat();
        self.poll_capabilities(ui.ctx());
        self.poll_talk(ui.ctx());
        self.poll_tools(ui.ctx());
        self.poll_remote(ui.ctx());
        self.poll_setup_run(ui.ctx());
        self.poll_phones();
        self.poll_jinson(ui.ctx());
        #[cfg(feature = "remote-setup")]
        self.poll_setup_traffic();

        self.poll_restart(ui.ctx());
        self.reports_frame();

        self.follow_the_run();

        self.show_window(ui);
        // a chat export whose chooser has answered
        self.finish_chat_export(ui.ctx());
        // the card over the microphone (the speech model, a microphone that does not work)
        self.show_talk_card(ui.ctx());
        // a conversation the wake word started, on top while the window is behind others (C231, M1)
        self.show_wake_panel(ui.ctx());
        // the ring of Help's Show me and the tour, over what the main window drew
        self.show_help_marks(ui.ctx());
        if self.delete_asked_in_window {
            self.show_confirm_delete_modal(ui.ctx());
        }

        self.show_settings_window(ui.ctx());
        self.show_about_window(ui.ctx());
        self.show_remotes_window(ui.ctx());
        self.show_model_details(ui.ctx());
        self.show_chat_options_window(ui.ctx());
        self.show_add_model_window(ui.ctx());
        self.show_connect_popover(ui.ctx());
        self.show_busy_dialog(ui.ctx());
        self.show_alternatives_dialog(ui.ctx());
        self.show_help_window(ui.ctx());
        self.show_foreign_program_modal(ui.ctx());
        self.show_port_taken_dialog(ui.ctx());
        self.show_configuration_modals(ui.ctx(), false);
        self.show_configurations_window(ui.ctx());
        self.show_report_window(ui.ctx());
    }

    fn on_exit(&mut self) {
        // what the window holds is written as it closes: a port typed or a model picked since the last Start was
        // otherwise lost
        self.save_settings();
        // the page goes first: it has no use without what it talks to
        self.stop_companion_blocking();
        self.session.stop_blocking();
    }
}
