//! From what the user picked to a run plan: the glue between the interface's state and the planner.
//!
//! The interface keeps its settings as plain fields; a run is a `Selection` of those, facts about
//! this machine, and the engine's document. Nothing here decides *what* a command line looks like
//! (the document does) or *how* it is carried out (`runtime::Session` does).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use quickai_core::diag::Diagnostic;
use quickai_core::plan::{
    plan, HostFacts, ModelInfo, Parent, RunPlan, Selection, TRAFFIC_PROXY_KEY,
};
use quickai_core::registry::Registry;
use quickai_core::value::Value;

use crate::gpu::GpuVendor;
#[cfg(test)]
use crate::models::ModelEntry;
use crate::paths;
use crate::prims::locate::{locate, LocateEnv};
#[cfg(test)]
use crate::settings::DEFAULT_ENGINE;

/// What the settings controls hold for a run (the way the tests of the session describe llama.cpp's).
#[cfg(test)]
#[derive(Clone, Debug)]
pub struct RunSettings {
    pub port: u16,
    pub ctx_size: u32,
    pub n_gpu_layers: u32,
    pub extra_args: String,
    /// A custom executable the user chose, as they typed it.
    pub bin_override: Option<String>,
    pub traffic_proxy: bool,
}

/// What is known about the machine, gathered once when the application starts.
#[derive(Clone, Debug, Default)]
pub struct MachineFacts {
    pub ram_bytes: u64,
    /// Lower-case vendor names (`nvidia`, `amd`, `intel`, `apple`).
    pub gpu_vendors: Vec<String>,
    /// False when nothing could be detected.
    pub gpu_known: bool,
    /// The architectures of the AMD GPUs the driver reports (`gfx1031`); empty when none, or not asked.
    pub gpu_targets: Vec<String>,
    /// What the system calls each card (`crate::gpu::names`); empty when there is none, or it cannot be told.
    pub gpu_names: Vec<String>,
}

impl MachineFacts {
    pub fn detect(ram_bytes: u64, gpus: &[GpuVendor]) -> Self {
        MachineFacts {
            ram_bytes,
            gpu_vendors: gpus
                .iter()
                .map(|g| g.label().to_ascii_lowercase())
                .collect(),
            gpu_known: !gpus.is_empty(),
            // the driver is asked only on a machine that has an AMD GPU
            gpu_targets: if gpus.contains(&GpuVendor::Amd) {
                crate::gpu::amd_targets()
            } else {
                Vec::new()
            },
            // the tool is asked only on a machine that has a card, once a run
            gpu_names: if gpus.is_empty() {
                Vec::new()
            } else {
                crate::gpu::names()
            },
        }
    }
}

/// What the window asks the planner about: the engine, the model (if one is selected), the values of
/// the engine's fields as the window holds them, and whether the live-traffic proxy is wanted.
pub fn selection_from_values(
    engine: &str,
    model: Option<ModelInfo>,
    values: &BTreeMap<String, Value>,
    traffic_proxy: bool,
) -> Selection {
    let mut selection = Selection::new(engine);
    selection.model = model;
    selection.values = values.clone();
    selection
        .values
        .insert(TRAFFIC_PROXY_KEY.to_string(), Value::Bool(traffic_proxy));
    selection
}

/// What the record beside a model's weights adds to a selection: each companion file that is still
/// there (a projector), and the mode the engine is started in for it. What cannot be attached is
/// said in the sentences that come back, for the log: a companion that has gone (the model starts
/// without it) and a mode the engine's document does not have (the model starts as usual).
pub fn attach_record(
    mut selection: Selection,
    model: &crate::models::ModelEntry,
    engine: &quickai_core::registry::Engine,
) -> (Selection, Vec<String>) {
    let mut notes = Vec::new();
    for companion in &model.companions {
        if companion.exists() {
            selection =
                selection.with_component(&companion.kind, &companion.path.display().to_string());
        } else {
            notes.push(format!(
                "[quickai] {} is not in the models folder any more: starting without it.",
                companion.name
            ));
        }
    }
    if let Some(mode) = &model.mode {
        if quickai_core::models::modes(engine)
            .iter()
            .any(|m| &m.id == mode)
        {
            selection = selection.with_mode(mode);
        } else {
            notes.push(format!(
                "[quickai] {} is meant to be started in the mode `{mode}`, which {}'s document does not define: starting as usual.",
                model.filename, engine.id
            ));
        }
    }
    (selection, notes)
}

/// The selection the tests of the session have always built for llama.cpp from `RunSettings`.
#[cfg(test)]
pub fn selection(model: &ModelEntry, settings: &RunSettings) -> Selection {
    let mut selection = Selection::new(DEFAULT_ENGINE)
        .with_model(model.info())
        .set("llamacpp.port", settings.port)
        .set("llamacpp.ctx_size", settings.ctx_size)
        .set("llamacpp.n_gpu_layers", settings.n_gpu_layers)
        .set("llamacpp.extra_args", settings.extra_args.as_str())
        .set(TRAFFIC_PROXY_KEY, settings.traffic_proxy);
    if let Some(path) = &settings.bin_override {
        selection = selection.set("llamacpp.bin_override", path.as_str());
    }
    selection
}

pub fn host_facts(binary: &Path, machine: MachineFacts, internal_port: Option<u16>) -> HostFacts {
    let home = directories::BaseDirs::new()
        .map(|d| d.home_dir().to_path_buf())
        .unwrap_or_else(std::env::temp_dir);
    HostFacts {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        ram_bytes: machine.ram_bytes,
        cpus: std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
        gpu_known: machine.gpu_known,
        gpu_vendors: machine.gpu_vendors,
        gpu_targets: machine.gpu_targets,
        gpu_names: machine.gpu_names,
        binary: Some(binary.display().to_string()),
        data_dir: home.join(".quickai").display().to_string(),
        config_dir: directories::ProjectDirs::from("dev", "quickai", "quickai")
            .map(|d| d.config_dir().display().to_string())
            .unwrap_or_default(),
        exe_dir: std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.display().to_string()))
            .unwrap_or_default(),
        exe: std::env::current_exe()
            .map(|e| e.display().to_string())
            .unwrap_or_default(),
        home: home.display().to_string(),
        internal_port,
        ..Default::default()
    }
}

/// The run plan for starting `model` with `settings`: llama.cpp, as the session's tests describe it.
#[cfg(test)]
pub fn plan_run(
    registry: &Registry,
    model: &ModelEntry,
    settings: &RunSettings,
    binary: &Path,
    machine: MachineFacts,
    internal_port: Option<u16>,
) -> Result<RunPlan, Vec<Diagnostic>> {
    plan_selection(
        registry,
        &selection(model, settings),
        binary,
        machine,
        internal_port,
    )
}

/// What a companion's document may ask about the engine it goes with, when nothing says where that engine
/// is: the engine, on its default port. `None` for an engine, and for a companion of an engine this build
/// has no document for.
pub fn default_parent(registry: &Registry, engine: &str) -> Option<Parent> {
    let of = registry.engine(engine)?.doc.engine.companion_of.clone()?;
    let port = registry.engine(&of)?.doc.provides.default_port?;
    Some(Parent { id: of, port })
}

/// The run plan for any selection: the entry point for callers that set only some values and let the
/// fields' defaults fill in the rest (the headless `plan` command). A companion is planned for the
/// engine it goes with on its default port.
pub fn plan_selection(
    registry: &Registry,
    selection: &Selection,
    binary: &Path,
    machine: MachineFacts,
    internal_port: Option<u16>,
) -> Result<RunPlan, Vec<Diagnostic>> {
    plan_selection_in(registry, selection, binary, machine, internal_port, None)
}

/// `plan_selection` for the data directory the application works in (`None`: the real one, below the
/// home): where a program that was installed is looked for and where an engine keeps its files.
pub fn plan_selection_in(
    registry: &Registry,
    selection: &Selection,
    binary: &Path,
    machine: MachineFacts,
    internal_port: Option<u16>,
    data_dir: Option<&str>,
) -> Result<RunPlan, Vec<Diagnostic>> {
    let mut facts = host_facts(binary, machine, internal_port);
    if let Some(dir) = data_dir {
        facts.data_dir = dir.to_string();
    }
    facts.parent = default_parent(registry, &selection.engine);
    plan(registry, selection, &facts)
}

/// Where the engine's executable is: the user's choice if there is one, otherwise the first of the
/// document's other strategies that finds it. When nothing exists the last candidate is returned
/// anyway, so there is a path to name in "not found at ...".
pub fn locate_binary(registry: &Registry, engine_id: &str, bin_override: Option<&str>) -> PathBuf {
    locate_binary_in(registry, engine_id, bin_override, None)
}

/// `locate_binary` with the data directory the application works in (`None`: the real one, below the home):
/// a test's own, so that what it finds is what it put there and not what the machine it runs on has installed.
pub fn locate_binary_in(
    registry: &Registry,
    engine_id: &str,
    bin_override: Option<&str>,
    data_dir: Option<&str>,
) -> PathBuf {
    let Some(engine) = registry.engine(engine_id) else {
        return PathBuf::from(DEFAULT_PROGRAM);
    };
    let program = program_name(engine);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    let dev_root = paths::dev_repo_root();
    let setting = |field: &str| {
        (field == "bin_override")
            .then(|| bin_override.map(str::to_string))
            .flatten()
    };
    let mut facts = host_facts(Path::new(""), MachineFacts::default(), None);
    if let Some(dir) = data_dir {
        facts.data_dir = dir.to_string();
    }
    locate(
        &engine.locate,
        &LocateEnv {
            exe_dir: exe_dir.as_deref(),
            dev_root: &dev_root,
            setting: &setting,
            facts: &facts,
            var: &|name| std::env::var(name).ok(),
        },
    )
    .map(|found| found.path)
    .unwrap_or_else(|| PathBuf::from(program))
}

/// The program a missing engine is named by when nothing else says.
const DEFAULT_PROGRAM: &str = "llama-server";

/// What the engine's program is called, for "not found at ...": the name the document looks for on
/// the `PATH` or beside the application, else its server's name in lower case.
fn program_name(engine: &quickai_core::registry::Engine) -> String {
    use quickai_core::doc::engine::LocateStrategy;
    engine
        .doc
        .locate
        .strategies
        .iter()
        .find_map(|strategy| match strategy {
            LocateStrategy::PathSearch { name } => Some(name.clone()),
            LocateStrategy::NextToExe { file } => Some(file.clone()),
            _ => None,
        })
        .unwrap_or_else(|| {
            engine
                .doc
                .engine
                .server_name
                .clone()
                .unwrap_or_else(|| engine.doc.engine.name.clone())
                .to_ascii_lowercase()
                .replace(' ', "-")
        })
}

/// The executable ignoring any override: what "Reset to default" returns to.
#[cfg(test)]
pub fn default_binary(registry: &Registry, engine_id: &str) -> PathBuf {
    locate_binary(registry, engine_id, None)
}

/// `default_binary` for the data directory the application works in.
pub fn default_binary_in(registry: &Registry, engine_id: &str, data_dir: Option<&str>) -> PathBuf {
    locate_binary_in(registry, engine_id, None, data_dir)
}

/// Whether the engine serves any API whose traffic can be read (a conversation): only then is there
/// anything for the live-traffic proxy to show. A proxy in front of an engine whose traffic is not
/// read (ComfyUI's workflows) would only be a hop that its web page's connections have to survive, so
/// neither the window nor the headless `plan` puts one there.
pub fn engine_reads_traffic(registry: &Registry, engine_id: &str) -> bool {
    let Some(engine) = registry.engine(engine_id) else {
        return false;
    };
    let ids = match &engine.doc.traffic {
        Some(traffic) => &traffic.apis,
        None => &engine.doc.provides.apis,
    };
    !registry.decoders_for(ids).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{build_registry, ConfigDirs};

    fn model() -> ModelEntry {
        ModelEntry {
            filename: "m.gguf".into(),
            path: PathBuf::from("/models/m.gguf"),
            display: "M".into(),
            note: String::new(),
            bundled: false,
            size_bytes: 123,
            companions: Vec::new(),
            mode: None,
        }
    }

    fn settings() -> RunSettings {
        RunSettings {
            port: 8080,
            ctx_size: 4096,
            n_gpu_layers: 999,
            extra_args: "--threads 8".into(),
            bin_override: None,
            traffic_proxy: false,
        }
    }

    #[test]
    fn the_selection_carries_every_setting_under_the_engines_field_ids() {
        let s = selection(&model(), &settings());
        assert_eq!(s.engine, "llamacpp");
        assert_eq!(s.values["llamacpp.port"].as_i64(), Some(8080));
        assert_eq!(s.values["llamacpp.ctx_size"].as_i64(), Some(4096));
        assert_eq!(s.values["llamacpp.n_gpu_layers"].as_i64(), Some(999));
        assert_eq!(
            s.values["llamacpp.extra_args"].as_str(),
            Some("--threads 8")
        );
        assert_eq!(s.values[TRAFFIC_PROXY_KEY].as_bool(), Some(false));
        assert!(!s.values.contains_key("llamacpp.bin_override"));
        assert_eq!(s.model.as_ref().unwrap().size_bytes, 123);

        let mut with_override = settings();
        with_override.bin_override = Some("/opt/llama/llama-server".into());
        let s = selection(&model(), &with_override);
        assert_eq!(
            s.values["llamacpp.bin_override"].as_str(),
            Some("/opt/llama/llama-server")
        );
    }

    #[test]
    fn p3_j15_start_attaches_what_the_record_says_and_tells_what_it_could_not() {
        use crate::bundles::Companion;
        let registry = build_registry(&ConfigDirs::default());
        let engine = registry.engine(DEFAULT_ENGINE).unwrap();
        let dir = crate::testkit::scratch("j15");
        let projector = dir.join("o--r--mmproj-f16.gguf");
        std::fs::write(&projector, b"p").unwrap();
        let companion = |path: &Path| Companion {
            kind: "mmproj".into(),
            label: "projector".into(),
            name: "mmproj-f16.gguf".into(),
            path: path.to_path_buf(),
        };
        let mut m = model();
        m.companions = vec![companion(&projector)];
        m.mode = Some("embedding".into());
        let base = || selection(&model(), &settings());

        // the projector that is there and the mode the engine has are attached, and nothing is said
        let (s, notes) = attach_record(base(), &m, engine);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(
            s.components["mmproj"][0].path,
            projector.display().to_string()
        );
        assert_eq!(s.mode.as_deref(), Some("embedding"));

        // and the command line carries both, the mode's words after the projector's
        let binary = std::path::PathBuf::from("/opt/llama/llama-server");
        let plan = plan_selection(&registry, &s, &binary, MachineFacts::default(), None).unwrap();
        let args: Vec<String> = match &plan.units[0].start[0] {
            quickai_core::plan::Start::Spawn(spawn) => {
                spawn.args.iter().map(|a| a.value.clone()).collect()
            }
            other => panic!("{other:?}"),
        };
        let at = |word: &str| {
            args.iter()
                .position(|a| a == word)
                .unwrap_or_else(|| panic!("{word} in {args:?}"))
        };
        assert!(at("--mmproj") < at("--embeddings") && at("--embeddings") < at("--threads"));

        // a projector that has gone is said, and the model starts without it
        std::fs::remove_file(&projector).unwrap();
        let (s, notes) = attach_record(base(), &m, engine);
        assert!(s.components.is_empty());
        assert_eq!(
            notes,
            ["[quickai] mmproj-f16.gguf is not in the models folder any more: starting without it."]
        );
        assert_eq!(
            s.mode.as_deref(),
            Some("embedding"),
            "the mode does not depend on the file"
        );

        // a mode the engine does not have is said and not used
        m.mode = Some("telepathy".into());
        let (s, notes) = attach_record(base(), &m, engine);
        assert_eq!(s.mode, None);
        assert_eq!(notes.len(), 2);
        assert!(
            notes[1].contains("m.gguf is meant to be started in the mode `telepathy`")
                && notes[1].contains("llamacpp's document does not define"),
            "{notes:?}"
        );

        // a model with no record is the model it always was
        let plain = model();
        let (s, notes) = attach_record(base(), &plain, engine);
        assert!(notes.is_empty() && s.components.is_empty() && s.mode.is_none());
    }

    #[test]
    fn every_selection_key_is_a_field_of_the_embedded_engine() {
        let registry = build_registry(&ConfigDirs::default());
        let engine = registry.engine(DEFAULT_ENGINE).unwrap();
        let mut with_override = settings();
        with_override.bin_override = Some("/x".into());
        for key in selection(&model(), &with_override).values.keys() {
            if let Some(field) = key.strip_prefix("llamacpp.") {
                assert!(
                    engine.fields.iter().any(|f| f.id == field),
                    "{key} is not a field"
                );
            }
        }
    }

    #[test]
    fn a_user_chosen_binary_wins_even_when_missing_and_default_ignores_it() {
        let registry = build_registry(&ConfigDirs::default());
        assert_eq!(
            locate_binary(&registry, "llamacpp", Some("/nowhere/llama-server")),
            PathBuf::from("/nowhere/llama-server")
        );
        assert_eq!(
            locate_binary(&registry, "llamacpp", Some("  ")),
            default_binary(&registry, "llamacpp")
        );
        let default = default_binary(&registry, "llamacpp");
        let name = default.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("llama-server"), "{name}");
    }

    /// The window asks the planner with the values it holds (`selection_from_values`); the tests of the
    /// session have always asked with `RunSettings`. Both must give llama.cpp the same plan, whatever
    /// the settings, which is the guarantee that choosing an engine did not change llama.cpp's run.
    #[test]
    fn what_the_window_asks_the_planner_is_what_the_tests_of_the_session_always_asked() {
        use crate::settings::Settings;
        let registry = build_registry(&ConfigDirs::default());
        let engine = registry.engine("llamacpp").unwrap();
        let cases = [
            settings(),
            RunSettings {
                port: 9000,
                ctx_size: 2048,
                n_gpu_layers: 0,
                extra_args: String::new(),
                bin_override: None,
                traffic_proxy: false,
            },
            RunSettings {
                port: 8080,
                ctx_size: 131072,
                n_gpu_layers: 20,
                extra_args: "--threads 8 --flash-attn on --foo \"a b\"".into(),
                bin_override: Some("/opt/llama/llama-server".into()),
                traffic_proxy: true,
            },
        ];
        for run in cases {
            // the file as the window would have saved these settings, read back as the window holds them
            let file = Settings {
                port: run.port,
                ctx_size: run.ctx_size,
                n_gpu_layers: run.n_gpu_layers,
                extra_args: run.extra_args.clone(),
                llama_bin_override: run.bin_override.clone(),
                last_model_filename: Some("m.gguf".into()),
                models_dir_override: Some("/data/models".into()),
                ..Settings::default()
            };
            let held = file.engine_values(engine);
            let from_values =
                selection_from_values("llamacpp", Some(model().info()), &held, run.traffic_proxy);
            let binary = Path::new("/opt/quickai/llama-server");
            let internal = run.traffic_proxy.then_some(41234);
            let one = plan_selection(
                &registry,
                &from_values,
                binary,
                MachineFacts::default(),
                internal,
            );
            let other = plan_run(
                &registry,
                &model(),
                &run,
                binary,
                MachineFacts::default(),
                internal,
            );
            assert_eq!(
                serde_json::to_value(one.unwrap()).unwrap(),
                serde_json::to_value(other.unwrap()).unwrap(),
                "{run:?}"
            );
        }
    }

    #[test]
    fn a_plan_comes_out_for_the_embedded_engine() {
        let registry = build_registry(&ConfigDirs::default());
        let plan = plan_run(
            &registry,
            &model(),
            &settings(),
            Path::new("/opt/quickai/llama-server"),
            MachineFacts::default(),
            None,
        )
        .unwrap();
        assert_eq!(plan.engine, "llamacpp");
        assert_eq!(plan.public_port, Some(8080));
    }

    #[test]
    fn machine_facts_name_vendors_in_lower_case() {
        let facts = MachineFacts::detect(1024, &[GpuVendor::Nvidia, GpuVendor::Intel]);
        assert_eq!(facts.gpu_vendors, vec!["nvidia", "intel"]);
        assert!(facts.gpu_known);
        assert!(!MachineFacts::detect(1, &[]).gpu_known);
    }

    /// The MCP servers in use are written to a file for llama-server, which `--mcp-servers-config` names; one at an
    /// address is QuickAI started as `mcp-bridge`, with its headers in a variable; one switched off is left out.
    #[test]
    fn the_mcp_servers_in_use_are_a_file_the_command_line_names() {
        let registry = build_registry(&ConfigDirs::default());
        let list = r#"{"mcpServers": {"files": {"command": "npx", "args": ["-y", "server-filesystem", "/home/me"]}, "web": {"url": "https://example.com/mcp", "headers": {"Authorization": "Bearer k"}}, "off": {"command": "x", "disabled": true}}}"#;
        let s = selection(&model(), &settings()).set("llamacpp.mcp_servers", list);
        let plan = plan_selection_in(
            &registry,
            &s,
            Path::new("/opt/llama/llama-server"),
            MachineFacts::default(),
            None,
            Some("/data"),
        )
        .unwrap();
        let quickai_core::plan::Start::Spawn(spawn) = &plan.units[0].start[0] else {
            panic!("a spawn")
        };
        let args = spawn.arg_values();
        let at = args
            .iter()
            .position(|a| a == "--mcp-servers-config")
            .expect("the option");
        assert_eq!(args[at + 1], "/data/llamacpp/mcp-servers.json");
        let step = spawn
            .write
            .iter()
            .find(|w| w.text.is_some())
            .expect("the file");
        assert_eq!(step.to, "/data/llamacpp/mcp-servers.json");
        let config: serde_json::Value = serde_json::from_str(step.text.as_ref().unwrap()).unwrap();
        let servers = config["mcpServers"].as_object().unwrap();
        assert_eq!(servers.len(), 2);
        assert_eq!(servers["files"]["command"], "npx");
        assert_eq!(servers["web"]["args"][0], "mcp-bridge");
        assert!(servers["web"]["env"]["QUICKAI_MCP_HEADERS"]
            .as_str()
            .unwrap()
            .contains("Bearer k"));
        // the plan as it is shown never carries the file's text
        assert!(!serde_json::to_string(&plan).unwrap().contains("Bearer k"));

        // no server in use: no file and no option
        let s = selection(&model(), &settings()).set("llamacpp.mcp_servers", "");
        let plan = plan_selection(
            &registry,
            &s,
            Path::new("/x"),
            MachineFacts::default(),
            None,
        )
        .unwrap();
        let quickai_core::plan::Start::Spawn(spawn) = &plan.units[0].start[0] else {
            panic!("a spawn")
        };
        assert!(!spawn
            .arg_values()
            .iter()
            .any(|a| a == "--mcp-servers-config"));
        assert!(spawn.write.iter().all(|w| w.text.is_none()));
    }

    /// The person's own variables win: one for an option QuickAI passes takes its place (llama-server would let the
    /// command line win), and a library path of theirs goes in front of the build's own.
    #[test]
    fn the_persons_variables_win_over_quickais_options_and_go_before_its_library_path() {
        let registry = build_registry(&ConfigDirs::default());
        let s = selection(&model(), &settings()).set(
            "llamacpp.extra_env",
            "LLAMA_ARG_CTX_SIZE=8192\nLD_LIBRARY_PATH=/opt/rocm/lib",
        );
        let plan = plan_selection(
            &registry,
            &s,
            Path::new("/opt/llama/llama-server"),
            MachineFacts::default(),
            None,
        )
        .unwrap();
        let quickai_core::plan::Start::Spawn(spawn) = &plan.units[0].start[0] else {
            panic!("a spawn")
        };
        assert!(!spawn.arg_values().iter().any(|a| a == "--ctx-size"));
        assert!(spawn.notes.iter().any(|n| n.contains("LLAMA_ARG_CTX_SIZE")));
        let library = spawn
            .env
            .iter()
            .find(|e| e.name == "LD_LIBRARY_PATH")
            .expect("the library path");
        assert_eq!(
            library.mode,
            quickai_core::plan::EnvMode::Prepend {
                value: "/opt/rocm/lib:/opt/llama".into(),
                sep: ":".into()
            }
        );
    }

    /// CPU only means no device at all: a build with a device of its own still gives it work with no layers (an OpenVINO
    /// build then writes nonsense). A number of layers of the person's own wins over all of it.
    #[test]
    fn cpu_only_uses_no_device_unless_the_person_says_how_many_layers() {
        let registry = build_registry(&ConfigDirs::default());
        let args_of = |extra: &str, layers: u32| {
            let s = selection(&model(), &settings())
                .set("llamacpp.n_gpu_layers", layers)
                .set("llamacpp.extra_args", extra);
            let plan = plan_selection(
                &registry,
                &s,
                Path::new("/opt/llama/llama-server"),
                MachineFacts::default(),
                None,
            )
            .unwrap();
            let quickai_core::plan::Start::Spawn(spawn) = &plan.units[0].start[0] else {
                panic!("a spawn")
            };
            spawn.arg_values().join(" ")
        };
        assert!(args_of("", 0).contains("--n-gpu-layers 0 --device none"));
        assert!(!args_of("", 20).contains("--device"));

        let theirs = args_of("-ngl 99", 0);
        assert!(theirs.contains("-ngl 99"), "{theirs}");
        assert!(!theirs.contains("--device"), "{theirs}");
        assert!(!theirs.contains("--n-gpu-layers"), "{theirs}");
    }
}
