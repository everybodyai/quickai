//! Group E, from E60: Strata as the application ships it (C238), a document in `manifests/engines/strata.toml`: that it
//! loads clean and is the one the docs show, which computers it runs on and where it is greyed (decision D2), which
//! file of a release is its command line for each system, and what the planner makes of a run config.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use quickai_core::plan::{plan, HostFacts, ModelInfo, Selection};
use quickai_core::registry::{Engine, Registry};

use crate::config::{build_registry, ConfigDirs};

const BINARY: &str = "/data/strata/terminal/v0.2.46-strata-control-0.1.98-linux-x86_64/bin/strata";
const GB: u64 = 1024 * 1024 * 1024;

fn registry() -> Registry {
    build_registry(&ConfigDirs::default())
}

fn strata(registry: &Registry) -> &Engine {
    registry
        .engine("strata")
        .expect("there is no `strata` engine among the embedded documents")
}

/// A computer of `os` and `arch` with the cards `vendors`, the AMD architectures `targets` and the card names `names`.
fn computer(os: &str, arch: &str, vendors: &[&str], targets: &[&str], names: &[&str]) -> HostFacts {
    let texts = |list: &[&str]| list.iter().map(|t| t.to_string()).collect::<Vec<_>>();
    HostFacts {
        os: os.into(),
        arch: arch.into(),
        ram_bytes: 128 * GB,
        cpus: 16,
        gpu_known: !vendors.is_empty(),
        gpu_vendors: texts(vendors),
        gpu_targets: texts(targets),
        gpu_names: texts(names),
        binary: Some(BINARY.into()),
        data_dir: "/data".into(),
        config_dir: "/config".into(),
        home: "/home/u".into(),
        ..Default::default()
    }
}

#[test]
fn p3_e60_the_embedded_strata_document_loads_clean_and_is_the_example_document() {
    let registry = registry();
    let problems: Vec<_> = registry
        .diagnostics
        .iter()
        .filter(|d| d.file.as_deref().is_some_and(|f| f.contains("strata")))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
    let engine = strata(&registry);
    assert_eq!(engine.doc.engine.name, "Strata");
    assert_eq!(engine.doc.engine.license.as_deref(), Some("MIT"));
    assert!(!engine.doc.engine.bundled, "downloaded on request only");
    assert_eq!(
        engine.doc.provides.apis,
        ["openai.chat", "anthropic.messages"],
        "both of Strata's APIs, Anthropic's for Claude Code and similar tools (decision D5)"
    );
    let read = |path: &str| {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
            .unwrap_or_else(|e| panic!("{path}: {e}"))
            .replace("\r\n", "\n")
    };
    assert_eq!(
        read("manifests/engines/strata.toml"),
        read("../../docs/examples/engines/strata.toml"),
        "the document the application ships and the one `docs/examples` shows are one text"
    );
}

#[test]
fn p3_e61_strata_runs_only_where_there_is_a_graphics_card_it_supports() {
    let registry = registry();
    let engine = strata(&registry);
    let runs = [
        ("an RTX card on Linux", computer("linux", "x86_64", &["nvidia"], &[], &[])),
        ("an RTX card on Windows", computer("windows", "x86_64", &["nvidia"], &[], &[])),
        ("a DGX Spark", computer("linux", "aarch64", &["nvidia"], &[], &[])),
        ("an RX 6800 on Linux", computer("linux", "x86_64", &["amd"], &["gfx1030"], &[])),
        ("an RX 7900 on Linux", computer("linux", "x86_64", &["amd"], &["gfx1100"], &[])),
        ("an RX 9070 on Linux", computer("linux", "x86_64", &["amd"], &["gfx1201"], &[])),
        (
            "an AMD card on Windows, whose architecture the system does not say",
            computer("windows", "x86_64", &["amd"], &[], &[]),
        ),
        (
            "an Arc card on Linux",
            computer(
                "linux",
                "x86_64",
                &["intel"],
                &[],
                &["03:00.0 \"VGA compatible controller\" \"Intel Corporation\" \"DG2 [Arc A770]\""],
            ),
        ),
        ("a Mac with Apple silicon", computer("macos", "aarch64", &["apple"], &[], &[])),
    ];
    for (what, facts) in &runs {
        assert_eq!(engine.cannot_run_on(facts), None, "{what}");
    }
    let greyed = [
        ("no card at all", computer("linux", "x86_64", &[], &[], &[])),
        (
            "Intel's graphics in the processor",
            computer(
                "linux",
                "x86_64",
                &["intel"],
                &[],
                &["00:02.0 \"VGA compatible controller\" \"Intel Corporation\" \"CometLake-S GT2 [UHD Graphics 630]\""],
            ),
        ),
        (
            "an Arc card on Windows (Strata's Intel engine is for Linux)",
            computer("windows", "x86_64", &["intel"], &[], &["Intel(R) Arc(TM) A770 Graphics"]),
        ),
        (
            "an older AMD card (Vega, gfx906)",
            computer("linux", "x86_64", &["amd"], &["gfx906"], &[]),
        ),
        ("a Mac with an Intel processor", computer("macos", "x86_64", &["intel"], &[], &[])),
        (
            "an NVIDIA card in a Windows computer on ARM",
            computer("windows", "aarch64", &["nvidia"], &[], &[]),
        ),
    ];
    for (what, facts) in &greyed {
        assert_eq!(
            engine.cannot_run_on(facts).as_deref(),
            Some("Needs a graphics card it supports"),
            "{what}"
        );
    }
    assert!(
        engine
            .doc
            .engine
            .cannot_run_help
            .as_deref()
            .is_some_and(|h| h.contains("processor alone")),
        "the page says why there is no way round the card"
    );
    // the other engines run everywhere
    for other in registry.engines().filter(|e| e.id != "strata") {
        assert_eq!(
            other.cannot_run_on(&computer("linux", "x86_64", &[], &[], &[])),
            None
        );
    }
}

#[test]
fn p3_e62_the_command_line_of_each_system_is_chosen_from_the_release_and_pinned() {
    let registry = registry();
    let engine = strata(&registry);
    // the files of the release v0.2.46, as GitHub listed them on 2026-12-30 (the engines' own packages are for the
    // command line to choose, never a build of QuickAI's)
    let names = [
        "install-manifest.txt",
        "install.ps1",
        "install.sh",
        "latest.json",
        "SHA256SUMS.txt",
        "Strata-0.2.46-linux-x86_64.AppImage",
        "Strata-0.2.46-linux-x86_64.AppImage.sig",
        "Strata-0.2.46-windows-x64-setup.exe",
        "strata-control-0.1.98-macos-arm64.tar.gz",
        "strata-control-0.1.98-linux-aarch64.tar.gz",
        "strata-control-0.1.98-linux-x86_64.tar.gz",
        "strata-control-0.1.98-windows-x86_64.zip",
        "strata-dsv41-0.1.98-linux-x86_64-hip-rx6000.tar.gz",
        "strata-engine-0.1.98-linux-x86_64-hip-rx6000.tar.gz",
        "strata-feed-linux-aarch64.json",
        "strata-feed.json",
        "strata-glimmer-0.1.98-linux-x86_64-hip-rx6000.tar.gz",
        "strata-hy4-0.1.98-linux-x86_64-hip-rx6000.tar.gz",
        "strata-nemochonk-0.1.98-linux-x86_64-hip-rx6000.tar.gz",
        "strata-q4-lite-0.1.98-linux-aarch64-cuda-cuda13.tar.gz",
        "strata-q4-lite-0.1.98-linux-x86_64-cuda-cuda13.tar.gz",
        "strata-q4-lite-0.1.98-linux-x86_64-hip-rx9070.tar.gz",
        "strata-q4-lite-0.1.98-windows-x86_64-cuda-cuda12.tar.gz",
        "strata-q4-lite-0.1.98-windows-x86_64-sycl-port.tar.gz",
    ];
    let pins = &engine.doc.acquire.as_ref().unwrap().pins;
    for (os, arch, wanted) in [
        (
            "linux",
            "x86_64",
            "strata-control-0.1.98-linux-x86_64.tar.gz",
        ),
        (
            "linux",
            "aarch64",
            "strata-control-0.1.98-linux-aarch64.tar.gz",
        ),
        (
            "windows",
            "x86_64",
            "strata-control-0.1.98-windows-x86_64.zip",
        ),
        (
            "macos",
            "aarch64",
            "strata-control-0.1.98-macos-arm64.tar.gz",
        ),
    ] {
        let found: Vec<&str> = quickai_core::acquire::matching_assets(
            engine,
            &names,
            &computer(os, arch, &["nvidia"], &[], &[]),
        )
        .into_iter()
        .map(|i| names[i])
        .collect();
        assert_eq!(found, [wanted], "{os} {arch}");
        assert!(
            pins.get(wanted)
                .is_some_and(|p| p.starts_with("sha256:") && p.len() == 71),
            "{wanted} has a pin"
        );
    }
}

#[test]
fn p3_e63_a_run_config_is_served_on_loopback_with_everything_of_strata_below_its_root() {
    let registry = registry();
    strata(&registry);
    let model = ModelInfo {
        id: "strata-Qwen3.8-Flash-Next-IQ2_XS".into(),
        display: "Qwen3.8-Flash-Next IQ2_XS".into(),
        path: "/data/strata/install/strata-Qwen3.8-Flash-Next-IQ2_XS.json".into(),
        size_bytes: 0,
    };
    let facts = computer("linux", "x86_64", &["nvidia"], &[], &[]);
    let p = match plan(
        &registry,
        &Selection::new("strata").with_model(model),
        &facts,
    ) {
        Ok(p) => serde_json::to_value(&p).unwrap(),
        Err(e) => panic!("the planner refused: {e:#?}"),
    };
    let start = p["units"][0]["start"].as_array().unwrap();
    assert_eq!(
        start.len(),
        1,
        "Strata is always started, never attached to"
    );
    let spawn = &start[0];
    assert_eq!(spawn["how"], "spawn");
    assert_eq!(spawn["program"]["value"], BINARY);
    let args: Vec<&str> = spawn["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["value"].as_str().unwrap())
        .collect();
    let port = p["public_port"].as_u64().unwrap().to_string();
    assert_eq!(port, "8095");
    assert_eq!(
        args,
        [
            "serve",
            "--profile",
            "/data/strata/install/strata-Qwen3.8-Flash-Next-IQ2_XS.json",
            "--host",
            "127.0.0.1",
            "--port",
            port.as_str(),
            "--output",
            "jsonl"
        ]
    );
    let env: BTreeMap<String, String> = spawn["env"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["mode"]["op"] == "set")
        .map(|e| {
            (
                e["name"].as_str().unwrap().to_string(),
                e["mode"]["value"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    for (name, value) in [
        ("HOME", "/data/strata/home"),
        ("XDG_CONFIG_HOME", "/data/strata/config"),
        ("XDG_DATA_HOME", "/data/strata/data"),
        ("XDG_STATE_HOME", "/data/strata/state"),
        ("STRATA_COMPONENTS_DIR", "/data/strata/components"),
        (
            "STRATA_SETTINGS_FILE",
            "/data/strata/config/strata/settings.json",
        ),
        ("STRATA_INSTALL_DIR", "/data/strata/install"),
        ("STRATA_NO_ACQUIRE", "1"),
        ("STRATA_UPDATE_CHECK", "0"),
    ] {
        assert_eq!(env.get(name).map(String::as_str), Some(value), "{name}");
    }
    for (name, value) in &env {
        assert!(
            !value.starts_with("/home/u"),
            "{name} points into the person's home: {value}"
        );
    }
    assert_eq!(p["units"][0]["ready"]["path"], "/v1/models");
}

// ---- the engine through Strata's own command line (S2) ------------------------------------------------------------

/// A Strata command line in an archive, as each system has it: `bin/strata`, a shell script, or on Windows
/// `bin/strata.cmd`, a batch file, which is what Strata's own archive for Windows carries. `--version` answers, and
/// `update` is `sh` (`cmd` on Windows).
fn fake_terminal(sh: &str, cmd: &str) -> Vec<u8> {
    use crate::testkit::archives::{tar_gz, Entry};
    let (name, script) = if cfg!(windows) {
        let script = format!(
            "@echo off\nif \"%~1\"==\"--version\" (echo strata-control 0.1.98& exit /b 0)\nif not \"%~1\"==\"update\" (echo unexpected: %* 1>&2& exit /b 2)\n{cmd}"
        );
        ("bin/strata.cmd", script.replace('\n', "\r\n"))
    } else {
        let script = format!(
            "#!/bin/sh\ncase \"$1\" in\n  --version) echo 'strata-control 0.1.98'; exit 0 ;;\n  update) ;;\n  *) echo \"unexpected: $*\" >&2; exit 2 ;;\nesac\n{sh}"
        );
        ("bin/strata", script)
    };
    tar_gz(&[
        Entry::exe(name, script.as_bytes()),
        Entry::file("README.md", b"the Strata Terminal"),
    ])
}

/// A computer that can run Strata, whose QuickAI keeps its things in `data`.
fn computer_at(data: &Path) -> HostFacts {
    HostFacts {
        data_dir: data.to_string_lossy().into_owned(),
        ..computer(
            "linux",
            "x86_64",
            &["nvidia"],
            &[],
            &["NVIDIA GeForce RTX 5090"],
        )
    }
}

/// What an install said: its lines for the log, the line under the bar, and how far along it said it was.
#[derive(Default)]
struct Heard {
    status: Vec<String>,
    detail: Vec<String>,
    fraction: Vec<f32>,
}

fn install_heard(
    spec: &crate::prims::install::InstallSpec,
    url: &str,
    on_detail: impl Fn(&str),
) -> (Result<std::path::PathBuf, String>, Heard) {
    use crate::jobs::JobEvent;
    use crate::prims::install::{install_blocking, InstallRequest};
    let heard = std::sync::Mutex::new(Heard::default());
    let outcome = install_blocking(spec, &InstallRequest::bare(url, "v0.2.46"), &|event| {
        let mut heard = heard.lock().unwrap();
        match event {
            JobEvent::Status(line) => heard.status.push(line),
            JobEvent::Detail(line) => {
                on_detail(&line);
                heard.detail.push(line);
            }
            JobEvent::Fraction(f) => heard.fraction.push(f),
            _ => {}
        }
    });
    (outcome, heard.into_inner().unwrap())
}

/// What is directly under `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn p3_e65_the_engine_is_installed_by_strata_itself_in_its_own_folders_before_the_build_counts() {
    use crate::prims::install::{launcher_file_name, planned_steps, InstallRequest, InstallSpec};
    use crate::testkit::files::FileServer;

    let registry = registry();
    let data = crate::testkit::scratch("e65");
    let facts = computer_at(&data);
    let spec = InstallSpec::from_engine(strata(&registry), &facts).expect("Strata installs");
    // as the document writes them: `${data}/strata/home`
    let at = |rest: &str| format!("{}/strata/{rest}", data.display());

    // what the document asks for: one step, Strata's update of the engine alone, with the folders it runs with
    assert_eq!(spec.root, data.join("strata").join("terminal"));
    assert_eq!(spec.binary, launcher_file_name("strata"));
    let [step] = spec.then.as_slice() else {
        panic!("not one step after unpacking: {:?}", spec.then)
    };
    assert_eq!(
        step.args,
        ["update", "--yes", "--no-control", "--output", "jsonl"]
    );
    let env: BTreeMap<&str, &str> = step
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    for (name, value) in [
        ("HOME", at("home")),
        ("XDG_CONFIG_HOME", at("config")),
        ("XDG_CACHE_HOME", at("cache")),
        ("APPDATA", at("config")),
        ("LOCALAPPDATA", at("data")),
        ("STRATA_COMPONENTS_DIR", at("components")),
        ("STRATA_SETTINGS_FILE", at("config/strata/settings.json")),
        ("STRATA_INSTALL_DIR", at("install")),
        ("STRATA_UPDATE_CHECK", "0".into()),
    ] {
        assert_eq!(env.get(name).copied(), Some(value.as_str()), "{name}");
    }
    // serving never downloads; the install of the engine is the one time it must
    assert!(!env.contains_key("STRATA_NO_ACQUIRE"), "{env:?}");
    assert_eq!(step.unset, ["STRATA_NO_ACQUIRE"]);
    assert!(step.mkdir.contains(&at("components")), "{:?}", step.mkdir);
    assert_eq!(step.timeout, Duration::from_secs(3600));
    // the install page lists the build and then the engine
    let planned = planned_steps(&spec, &InstallRequest::bare("", "v0.2.46"));
    let planned: Vec<(&str, &str)> = planned
        .iter()
        .map(|s| (s.id.as_str(), s.label.as_str()))
        .collect();
    assert_eq!(
        planned,
        [
            ("archive", "the build v0.2.46"),
            ("then:engine", "The engine for this graphics card"),
        ]
    );

    // a Terminal whose update says how far along it is: the build is kept, and what it wrote is in Strata's folders
    let server = FileServer::start();
    server.add(
        "/ok.tar.gz",
        fake_terminal(
            r##"[ -z "$STRATA_NO_ACQUIRE" ] || { echo '{"ok":false,"error":{"message":"downloads are off"}}'; exit 6; }
echo '{"schema_version":1,"event":"phase","phase":"verify","message":"Checking the signature"}'
echo '{"schema_version":1,"event":"progress","percent":50}'
echo 'a line that is not JSON' >&2
echo "$HOME|$PYTHONUNBUFFERED|$*" > "$STRATA_COMPONENTS_DIR/engine" || exit 9
echo '{"schema_version":1,"event":"progress","percent":100}'
echo '{"schema_version":1,"ok":true}'
"##,
            r##"if defined STRATA_NO_ACQUIRE (echo {"ok":false,"error":{"message":"downloads are off"}}& exit /b 6)
echo {"schema_version":1,"event":"phase","phase":"verify","message":"Checking the signature"}
echo {"schema_version":1,"event":"progress","percent":50}
echo a line that is not JSON 1>&2
>"%STRATA_COMPONENTS_DIR%\engine" echo %HOME%^|%PYTHONUNBUFFERED%^|%*
if errorlevel 1 exit /b 9
echo {"schema_version":1,"event":"progress","percent":100}
echo {"schema_version":1,"ok":true}
"##,
        ),
    );
    let (outcome, heard) = install_heard(&spec, &server.url("/ok.tar.gz"), |_| {});
    let binary = outcome.expect("a Terminal whose engine installs is installed");
    assert!(
        binary.starts_with(data.join("strata").join("terminal").join("v0.2.46")),
        "{binary:?}"
    );
    assert_eq!(
        std::fs::read_to_string(data.join("strata").join("components").join("engine"))
            .expect("the engine is in Strata's folders")
            .trim_end(),
        format!("{}|1|update --yes --no-control --output jsonl", at("home"))
    );
    assert_eq!(
        heard.detail,
        [
            "Step 1 of 2 · the build v0.2.46",
            "Step 2 of 2 · The engine for this graphics card",
            "Step 2 of 2 · The engine for this graphics card · Checking the signature",
        ]
    );
    assert_eq!(heard.fraction, [0.0, 0.5, 1.0]);
    assert!(
        heard.status.iter().any(|l| l == "a line that is not JSON"),
        "{:?}",
        heard.status
    );
    assert_eq!(names_in(&spec.root), ["v0.2.46"]);
}

#[test]
fn p3_e66_when_strata_cannot_install_its_engine_the_build_is_not_installed_and_its_words_are_shown()
{
    use crate::prims::install::InstallSpec;
    use crate::testkit::files::FileServer;

    let registry = registry();
    let server = FileServer::start();
    server.add(
        "/refused.tar.gz",
        fake_terminal(
            r##"echo '{"schema_version":1,"event":"phase","message":"Downloading the engine"}'
echo 'Traceback (most recent call last)' >&2
echo '{"schema_version":1,"ok":false,"error":{"code":"engine.verify","message":"The signature of the engine does not match the feed"}}'
exit 6
"##,
            r##"echo {"schema_version":1,"event":"phase","message":"Downloading the engine"}
echo Traceback (most recent call last) 1>&2
echo {"schema_version":1,"ok":false,"error":{"code":"engine.verify","message":"The signature of the engine does not match the feed"}}
exit /b 6
"##,
        ),
    );
    server.add(
        "/quiet.tar.gz",
        fake_terminal(
            "echo 'No space left on device' >&2\nexit 1\n",
            "echo No space left on device 1>&2\nexit /b 1\n",
        ),
    );
    // a batch file that never ends on its own, with no program of Windows' that might not be there
    server.add(
        "/hangs.tar.gz",
        fake_terminal("exec sleep 30\n", ":spin\ngoto spin\n"),
    );

    let spec_at = |name: &str| {
        let data = crate::testkit::scratch(name);
        let spec = InstallSpec::from_engine(strata(&registry), &computer_at(&data)).unwrap();
        (data, spec)
    };

    // Strata's own error, from its last line of JSON
    let (_data, spec) = spec_at("e66-refused");
    let (outcome, _) = install_heard(&spec, &server.url("/refused.tar.gz"), |_| {});
    let message = outcome.expect_err("a Terminal whose engine failed was installed");
    assert!(
        message.starts_with("The engine for this graphics card failed")
            && message.ends_with(": The signature of the engine does not match the feed"),
        "{message}"
    );
    assert!(
        names_in(&spec.root).is_empty(),
        "left {:?}",
        names_in(&spec.root)
    );

    // no JSON: the last of what it printed
    let (_data, spec) = spec_at("e66-quiet");
    let message = install_heard(&spec, &server.url("/quiet.tar.gz"), |_| {})
        .0
        .expect_err("installed");
    assert!(message.contains("No space left on device"), "{message}");
    assert!(
        names_in(&spec.root).is_empty(),
        "left {:?}",
        names_in(&spec.root)
    );

    // one that never ends is stopped at its time
    let (_data, mut spec) = spec_at("e66-hangs");
    spec.then[0].timeout = Duration::from_secs(1);
    let began = std::time::Instant::now();
    let message = install_heard(&spec, &server.url("/hangs.tar.gz"), |_| {})
        .0
        .expect_err("installed");
    assert!(
        message.contains("did not finish within 1 seconds"),
        "{message}"
    );
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "took {:?}",
        began.elapsed()
    );
    assert!(
        names_in(&spec.root).is_empty(),
        "left {:?}",
        names_in(&spec.root)
    );

    // Cancel while it runs stops it at once
    let (_data, spec) = spec_at("e66-cancel");
    let cancel = spec.cancel.clone();
    let began = std::time::Instant::now();
    let message = install_heard(&spec, &server.url("/hangs.tar.gz"), |line| {
        if line.starts_with("Step 2 of 2") {
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    })
    .0
    .expect_err("installed");
    assert_eq!(message, crate::prims::install::CANCELLED, "{message}");
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "took {:?}",
        began.elapsed()
    );
    assert!(
        names_in(&spec.root).is_empty(),
        "left {:?}",
        names_in(&spec.root)
    );
}

#[test]
fn p3_e67_a_step_after_unpacking_that_is_not_one_is_refused_with_its_place() {
    let shipped = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("manifests/engines/strata.toml"),
    )
    .unwrap()
    .replace("\r\n", "\n");
    let step = shipped
        .lines()
        .find(|l| l.trim_start().starts_with("{ id = \"engine\""))
        .expect("the step of the shipped document");
    let broken = shipped.replacen("\nid = \"strata\"\n", "\nid = \"stratabad\"\n", 1).replacen(
        step,
        concat!(
            "  { id = \"the engine\", label = \"A\", exec = [\"update\"] },\n",
            "  { id = \"twice\", label = \"B\", exec = [\"${binary}\"], timeout = \"soon\" },\n",
            "  { id = \"twice\", label = \"C\", exec = [\"${binary}\"], progress = { percent = \"percent\" } },",
        ),
        1,
    );
    let root = crate::testkit::scratch("e67");
    let config = root.join("config");
    std::fs::create_dir_all(config.join("engines")).unwrap();
    std::fs::write(config.join("engines/stratabad.toml"), broken).unwrap();
    let registry = build_registry(&ConfigDirs {
        user: Some(config),
        data: Some(root.join("data")),
        ..ConfigDirs::default()
    });
    let said: Vec<String> = registry
        .diagnostics
        .iter()
        .filter(|d| d.file.as_deref().is_some_and(|f| f.contains("stratabad")))
        .map(|d| {
            format!(
                "{}: {} {}",
                d.path,
                d.message,
                d.hint.as_deref().unwrap_or("")
            )
        })
        .collect();
    for (place, why) in [
        ("then[0].id", "`the engine` is not an id"),
        ("then[0].exec", "starts with it"),
        ("then[1].timeout", "`soon` is not a duration"),
        ("then[2].id", "the step `twice` is there twice"),
        (
            "then[2].progress.percent",
            "`percent` is not a JSON pointer",
        ),
    ] {
        assert!(
            said.iter().any(|s| s.contains(place) && s.contains(why)),
            "wanted `{why}` at {place} in {said:#?}"
        );
    }
    assert!(
        registry.engine("stratabad").is_none(),
        "a document with errors was loaded"
    );
}

// ---- Strata's packs as configurations (S3b) ------------------------------------------------------------------------

/// The family folder the packs of Qwen4-35B-A3B go in, the name Strata gives it.
const FAMILY: &str = "qwen4-35b-a3b";

/// The name of the file a model of a configuration is.
fn file_of(m: &quickai_core::profile::ModelPick) -> &str {
    match &m.source {
        quickai_core::profile::ModelSource::File { name } => name,
        other => panic!("not a file: {other:?}"),
    }
}

fn hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// E68: each of Strata's packs is a built-in configuration of the engine, made by `scripts/strata/packs.py` from the
/// tested release: its files from Hugging Face at a commit, each with its size and SHA-256, all in the folder Strata
/// keeps them in (the family's for Qwen4 35B A3B; each size's own for Qwen3.6 35B A3B and Ornith 1.5 35B A3B, the
/// families with an engine path of their own, S6). They are Strata's list of models and not among the configurations
/// a person keeps.
#[test]
fn p3_e68_strata_packs_are_built_in_configurations_of_their_engine_list() {
    let registry = registry();
    let problems: Vec<_> = registry
        .diagnostics
        .iter()
        .filter(|d| {
            d.file
                .as_deref()
                .is_some_and(|f| f.contains("profiles/strata"))
        })
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
    let packs = crate::configurations::listed(&registry, "strata");
    assert_eq!(
        packs.len(),
        70,
        "Qwen4 35B A3B: 3 of Strata's builds and 13 GGUF builds; Inkling 2 Mini: 3 and 2; Hy4.1 Flash: 5; \
         Muse Glimmer 1.5 30B: 8; Mistral 5 Nano: 6; \
         Qwen3.8 Flash Next: 20; Swift 1.5: 3; Qwen3.6 35B A3B: 3; Ornith 1.5 35B A3B: 4"
    );
    // each family: the start of its ids, the folder of a pack (from its size), its licence, the longest context it
    // takes when that is less than the list of lengths offers
    const QWEN: &str = "Qwen Community License 1.0";
    const FLASH: Option<i64> = Some(524288);
    let family_of = |family: &str, pack: &str| -> (&str, String, &str, Option<i64>) {
        match family {
            FAMILY => (
                "strata-qwen4-35b-a3b-",
                FAMILY.to_string(),
                "Apache-2.0",
                None,
            ),
            "inkling-2-mini" => (
                "strata-inkling-2-mini-",
                family.to_string(),
                "Apache-2.0",
                None,
            ),
            "hy4-flash" => (
                "strata-hy4-1-flash-",
                family.to_string(),
                "Tencent Hy License 1.0",
                None,
            ),
            "glimmer" => (
                "strata-muse-glimmer-1-5-30b-",
                family.to_string(),
                "Apache-2.0",
                None,
            ),
            "nemochonk" => (
                "strata-mistral-5-nano-",
                family.to_string(),
                "Mistral 5 Ecosystem Open-Weight License",
                None,
            ),
            "qwen36" => (
                "strata-qwen3-6-35b-a3b-",
                format!("qwen36-{pack}"),
                "Apache-2.0",
                Some(262144),
            ),
            "ornith" => (
                "strata-ornith-1-5-35b-a3b-",
                format!("ornith-1.5-35b-a3b-{pack}"),
                "MIT",
                Some(262144),
            ),
            "qwen" => ("strata-qwen3-8-flash-next-", pack.to_string(), QWEN, FLASH),
            "coder" => (
                "strata-qwen3-8-flash-next-coder-",
                format!("coder-{pack}"),
                QWEN,
                FLASH,
            ),
            "unsloth" => (
                "strata-qwen3-8-flash-next-unsloth-",
                format!("unsloth-{pack}"),
                QWEN,
                FLASH,
            ),
            "gyro" => (
                "strata-qwen3-8-flash-next-gyro-",
                format!("gyro-{pack}"),
                QWEN,
                FLASH,
            ),
            "swift" => (
                "strata-swift-1-5-",
                format!("swift-{pack}"),
                "Swift Open License 1.0",
                FLASH,
            ),
            // a ready-made pack, in a folder named after its repository, as that lays it out
            "nvfp4" if pack == "NVFP4" => (
                "strata-qwen3-8-flash-next-nvfp4-",
                "Maximilian228--Qwen3.8-Flash-Next-NVFP4-GPTQ-Strata".to_string(),
                QWEN,
                FLASH,
            ),
            "nvfp4" => (
                "strata-qwen3-8-flash-next-nvfp4-",
                "Maximilian228--Qwen3.8-Flash-Next-NVIDIA-NVFP4-Strata".to_string(),
                "NVIDIA Open Model License, Qwen Community License 1.0",
                FLASH,
            ),
            other => panic!("a family E68 does not know: {other}"),
        }
    };
    let folders = quickai_core::models::folders(strata(&registry));
    assert_eq!(folders, [FAMILY], "the family's folder is one of Strata's");

    // the release the engine document tests and pins (`[acquire] tested`)
    let tested = include_str!("../../manifests/engines/strata.toml")
        .lines()
        .find_map(|line| line.strip_prefix("tested = { tag = \""))
        .and_then(|rest| rest.split('"').next())
        .expect("the tested release")
        .to_string();
    let text_of = |file: &str| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("manifests")
            .join(file.strip_prefix("embedded:").expect("built in"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    };
    let mut names = Vec::new();
    for pack in &packs {
        let c = &pack.configuration;
        assert_eq!(
            pack.origin,
            crate::configurations::Origin::BuiltIn,
            "{}",
            pack.id
        );
        assert_eq!(pack.list.as_deref(), Some("strata"), "{}", pack.id);
        assert_eq!(c.engine, "strata");
        let family = c
            .values
            .get("strata.family")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let pack_word = c
            .values
            .get("strata.pack")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let (prefix, folder, licence, longest) = family_of(family, pack_word);
        assert!(pack.id.starts_with(prefix), "{}", pack.id);
        let text = text_of(&pack.file);
        assert!(
            text.starts_with(&format!(
                "# Generated by scripts/strata/packs.py from Strata {tested} ("
            )),
            "{} is made from the release the engine document tests: {}",
            pack.file,
            text.lines().next().unwrap_or_default()
        );
        assert!(
            !pack_word.is_empty(),
            "{}: the pack Strata prepares",
            pack.id
        );
        let note = c.meta.note.as_deref().unwrap_or_default();
        assert!(
            note.contains(&format!("Licence: {licence}.")),
            "{}: {note}",
            pack.id
        );
        assert!(!note.contains("n't"), "formal wording: {note}");
        assert_eq!(
            c.values.get("strata.longest").and_then(|v| v.as_i64()),
            longest,
            "{}: the longest context",
            pack.id
        );
        assert_eq!(
            c.models.first().map(|m| m.role.as_str()),
            Some("main"),
            "{}",
            pack.id
        );
        assert!((2..=7).contains(&c.models.len()), "{}", pack.id);
        // the memory it takes as Strata counts it, at the context Strata starts with
        let fit = c
            .meta
            .fit
            .unwrap_or_else(|| panic!("{}: no [meta] fit", pack.id));
        assert_eq!(fit.context, Some(131072), "{}", pack.id);
        assert!(
            (8.0..=128.0).contains(&fit.card_gb) && (6.0..=128.0).contains(&fit.memory_gb),
            "{}: {fit:?}",
            pack.id
        );
        let files_gb =
            c.models.iter().filter_map(|m| m.size).sum::<u64>() as f64 / (1u64 << 30) as f64;
        assert!(
            fit.card_gb < files_gb + 8.0,
            "{}: a card of {} GB for {files_gb:.1} GB of files",
            pack.id,
            fit.card_gb
        );
        for m in &c.models {
            let from = m.from.as_deref().unwrap_or_default();
            assert!(from.starts_with("huggingface:"), "{}: {from}", pack.id);
            assert!(
                !from.contains("modelscope"),
                "decision D4: QuickAI does not fetch from ModelScope by itself"
            );
            assert!(
                hex(m.revision.as_deref().unwrap_or_default(), 40),
                "{}: a commit, not a branch",
                pack.id
            );
            // in the folder of the pack (a ready-made one has a folder further in), or, for the picture reader that the
            // sizes of Qwen3.8 Flash Next and of Swift share, in the models folder itself
            match m.into.as_deref() {
                Some(into) => assert!(
                    into == folder || (family == "nvfp4" && into == format!("{folder}/pack")),
                    "{}: {into}",
                    pack.id
                ),
                None => assert!(longest == FLASH && m.role == "vision", "{}", pack.id),
            }
            // (the first part of a build in many parts can hold only its description)
            assert!(
                m.size.is_some_and(|s| s > 1 << 20)
                    && (m.role != "vision" || m.size > Some(100 << 20)),
                "{}",
                pack.id
            );
            assert!(
                hex(m.sha256.as_deref().unwrap_or_default(), 64),
                "{}",
                pack.id
            );
        }
        names.push(pack.name.clone());
    }
    names.sort();
    names.dedup();
    assert_eq!(names.len(), packs.len(), "every pack has a name of its own");

    // not among the configurations a person keeps, and still found by its id
    let kept = crate::configurations::entries(&registry);
    assert!(
        kept.iter().all(|e| e.list.is_none()),
        "{:?}",
        kept.iter().map(|e| &e.id).collect::<Vec<_>>()
    );
    assert!(kept
        .iter()
        .any(|e| e.id == crate::configurations::DEFAULT_ID));
    let one = crate::configurations::entry(&registry, &packs[0].id).expect("found by its id");
    assert_eq!(one.list.as_deref(), Some("strata"));
    assert_eq!(
        crate::configurations::all_listed(&registry).len(),
        packs.len(),
        "Strata is the only engine with a list of configurations"
    );
}

/// Strata's release the document tests, at a stand-in for GitHub's list of releases: its packages by the names and
/// SHA-256 the document pins. The document of the world at `root` is the built-in one with that address, so a check asks
/// nothing of GitHub, which answers 60 requests an hour without a login.
fn stand_in_github(root: &Path) -> crate::testkit::fake_github::FakeGithub {
    let document = include_str!("../../manifests/engines/strata.toml");
    let registry = registry();
    let acquire = strata(&registry).doc.acquire.as_ref().unwrap();
    let tag = acquire
        .tested
        .as_ref()
        .expect("the tested release")
        .tag
        .clone();
    let assets: Vec<serde_json::Value> = acquire
        .pins
        .iter()
        .map(|(name, digest)| {
            serde_json::json!({
                "name": name, "size": 4_000_000, "digest": digest,
                "browser_download_url": format!("https://github.com/Niko1221/Strata/releases/download/{tag}/{name}"),
            })
        })
        .collect();
    let github = crate::testkit::fake_github::FakeGithub::with_releases(serde_json::json!([{
        "tag_name": tag, "name": tag, "draft": false, "prerelease": false,
        "published_at": "2026-12-12T09:00:00Z", "assets": assets,
    }]));
    let feed = "feed = { use = \"github_release\", ";
    assert_eq!(document.matches(feed).count(), 1);
    let engines = root.join("config/engines");
    std::fs::create_dir_all(&engines).unwrap();
    std::fs::write(
        engines.join("strata.toml"),
        document.replace(feed, &format!("{feed}api = \"{}\", ", github.base())),
    )
    .unwrap();
    github
}

/// A check of the pack `id` on a Linux computer with an NVIDIA card, with Hugging Face at a closed address of this
/// computer: what it plans, and what it did.
fn check_pack(
    root: &Path,
    id: &str,
    sets: &[String],
) -> (crate::provision::Outcome, Vec<crate::provision::Event>) {
    use crate::provision::{FetchWord, Options, Request};
    let _github = stand_in_github(root);
    let request = Request {
        dirs: ConfigDirs {
            user: Some(root.join("config")),
            data: Some(root.join("data")),
            ..ConfigDirs::default()
        },
        target: id.to_string(),
        options: Options {
            dry_run: true,
            gpus: Some(vec![crate::gpu::GpuVendor::Nvidia]),
            sets: sets.to_vec(),
            fetch: vec![FetchWord {
                key: "huggingface_endpoint".into(),
                value: quickai_core::profile::environment::Secret::new("http://127.0.0.1:9"),
                origin: "--hf-endpoint".into(),
            }],
            ..Options::default()
        },
    };
    let events = std::sync::Mutex::new(Vec::new());
    let outcome = crate::provision::up(
        &request,
        &mut |e| events.lock().unwrap().push(e),
        &Default::default(),
    );
    let events = events.into_inner().unwrap();
    // the plan is the same whether this computer's disk has the room or not; a check says when it has not
    let planned = match &outcome {
        crate::provision::Outcome::Planned => true,
        crate::provision::Outcome::Failed(failure) => {
            matches!(failure.lack, Some(crate::provision::Lack::Room { .. }))
        }
        _ => false,
    };
    assert!(planned, "{outcome:?}\n{events:#?}");
    (outcome, events)
}

fn fetched(events: &[crate::provision::Event]) -> Vec<crate::provision::FileInfo> {
    events
        .iter()
        .find_map(|e| match e {
            crate::provision::Event::Plan { steps } => Some(steps.clone()),
            _ => None,
        })
        .expect("a plan was made")
        .into_iter()
        .filter(|s| s.kind == "fetch")
        .flat_map(|s| s.files)
        .collect()
}

/// E69: a check of a pack plans each of its files from its commit on Hugging Face (or the address said for it) into
/// the family's folder of Strata's models folder, with its size and SHA-256, and changes nothing.
#[test]
fn p3_e69_a_pack_is_planned_into_the_family_folder_from_its_commit() {
    let root = crate::testkit::scratch("e69");
    let registry = registry();
    let id = format!("strata-{FAMILY}-balanced");
    let pack = crate::configurations::entry(&registry, &id).expect("the Balanced pack");
    let (_, events) = check_pack(&root, &id, &[]);
    let files = fetched(&events);
    assert_eq!(files.len(), pack.configuration.models.len(), "{files:#?}");
    let folder = root.join("data/strata/models").join(FAMILY);
    for (file, m) in files.iter().zip(&pack.configuration.models) {
        let name = file_of(m);
        let repo = m
            .from
            .as_deref()
            .unwrap()
            .trim_start_matches("huggingface:");
        assert_eq!(file.name, name);
        assert_eq!(file.how, "fetch");
        assert_eq!(
            file.from,
            format!(
                "http://127.0.0.1:9/{repo}/resolve/{}/{}",
                m.revision.as_deref().unwrap(),
                m.path.as_deref().unwrap_or(name)
            )
        );
        assert_eq!(
            Path::new(&file.to),
            folder.join(name),
            "as Strata keeps them"
        );
        assert_eq!(file.bytes, m.size);
        assert_eq!(file.sha256, m.sha256);
    }
    assert!(!root.join("data").exists(), "a check writes nothing");
}

/// E70: the models folder of a person's own Strata app can be named, and what it already has is used where it is:
/// only what is missing is fetched, into that folder, so Strata used on its own and through QuickAI share the files.
#[test]
fn p3_e70_the_models_of_your_own_strata_are_used_where_they_are() {
    let root = crate::testkit::scratch("e70");
    let own = root.join("own-strata/models");
    std::fs::create_dir_all(own.join(FAMILY)).unwrap();
    let id = format!("strata-{FAMILY}-compact");
    let registry = registry();
    let pack = crate::configurations::entry(&registry, &id).expect("the Compact pack");
    let main = file_of(&pack.configuration.models[0]).to_string();
    std::fs::write(own.join(FAMILY).join(&main), b"there already").unwrap();
    let (_, events) = check_pack(
        &root,
        &id,
        &[format!("strata.models_dir={}", own.display())],
    );
    let files = fetched(&events);
    assert_eq!(
        files.len(),
        pack.configuration.models.len() - 1,
        "{files:#?}"
    );
    assert!(
        files.iter().all(|f| f.name != main),
        "the file that is there is not fetched"
    );
    for file in &files {
        assert_eq!(Path::new(&file.to), own.join(FAMILY).join(&file.name));
    }
    assert_eq!(
        std::fs::read(own.join(FAMILY).join(&main)).unwrap(),
        b"there already",
        "and it is left as it was"
    );
}

/// E72: ModelScope is a choice of the person's and nothing else (decision D4): by default every file of a pack comes from
/// Hugging Face; chosen (`--set strata.download_source=modelscope`, or the page's *Download from*), the files of the
/// repositories ModelScope has come from it and the others still from Hugging Face; a configuration cannot choose it; and
/// a file from it is fetched without the login to Hugging Face and kept only when it is the pinned one.
#[test]
fn p3_e72_modelscope_is_used_only_when_the_person_chooses_it() {
    use quickai_core::value::Value;
    let registry = registry();
    let engine = strata(&registry);
    let mirrors = quickai_core::models::mirrors(engine);
    assert_eq!(mirrors.len(), 1);
    assert_eq!(mirrors[0].host(), "www.modelscope.cn");
    assert_eq!(
        mirrors[0].repos,
        [
            "unsloth/Qwen4-35B-A3B-GGUF",
            "Qwen/Qwen4-35B-A3B",
            "Qwen/Qwen3.8-Flash-Next",
            "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
            "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-Coder-GGUF",
            "ukisai/Swift-1.5-Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
            "unsloth/Qwen3.8-Flash-Next-GGUF",
            "AngelSlim/Hy4.1-flash-GGUF",
            "unsloth/Qwen3.6-35B-A3B-MTP-GGUF",
            "ornith-ai/Ornith-1.5-35B-A3B-GGUF",
            "unsloth/Muse-Glimmer-1.5-30B-GGUF",
            "ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF",
            "strata-engine/Inkling-2-Mini-Strata",
            "unsloth/Inkling-2-Mini-GGUF",
            "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
            "strata-engine/Qwen4-35B-A3B-Strata",
            "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
            "strata-engine/NemoChonk-Nano-95B-A7B-Preview-Strata",
            "strata-engine/Hy4.1-Flash-Strata",
        ],
        "the repositories Strata itself takes from ModelScope"
    );
    let field = engine
        .doc
        .fields
        .iter()
        .find(|f| f.id == "download_source")
        .expect("the choice");
    assert_eq!(field.share(), Some(quickai_core::doc::engine::Share::Never));

    // planned: by default, all of a pack from Hugging Face (here at the closed address the check names)
    let root = crate::testkit::scratch("e72");
    let id = "strata-muse-glimmer-1-5-30b-ud-q4-k-xl".to_string();
    let pack = crate::configurations::entry(&registry, &id).expect("the pack");
    let (_, events) = check_pack(&root, &id, &[]);
    let files = fetched(&events);
    assert_eq!(files.len(), 3);
    assert!(
        files
            .iter()
            .all(|f| f.from.starts_with("http://127.0.0.1:9/")),
        "{files:#?}"
    );
    // chosen: Unsloth's weights from ModelScope's current files, ISTA-DASLab's picture reader and draft model still from
    // Hugging Face, each still held to its pinned size and SHA-256
    let (_, events) = check_pack(&root, &id, &["strata.download_source=modelscope".into()]);
    let files = fetched(&events);
    for (file, m) in files.iter().zip(&pack.configuration.models) {
        let repo = m
            .from
            .as_deref()
            .unwrap()
            .trim_start_matches("huggingface:");
        let path = m.path.as_deref().unwrap_or(file_of(m));
        if repo.starts_with("unsloth/") {
            assert_eq!(
                file.from,
                format!("https://www.modelscope.cn/models/{repo}/resolve/master/{path}")
            );
        } else {
            assert_eq!(
                file.from,
                format!(
                    "http://127.0.0.1:9/{repo}/resolve/{}/{path}",
                    m.revision.as_deref().unwrap()
                )
            );
        }
        assert_eq!(
            (file.bytes, file.sha256.as_deref()),
            (m.size, m.sha256.as_deref())
        );
    }
    // a pack of repositories that are taken from Hugging Face only comes from there, whatever is chosen
    let (_, events) = check_pack(
        &root,
        "strata-hy4-1-flash-gsq-rco-iq2-xxs",
        &["strata.download_source=modelscope".into()],
    );
    assert!(fetched(&events)
        .iter()
        .all(|f| f.from.starts_with("http://127.0.0.1:9/")));
    // the window's Get: the same addresses, and the places they come from each said once
    let chose = |v: &str| -> BTreeMap<String, Value> {
        [("strata.download_source".to_string(), Value::from(v))].into()
    };
    let by_default =
        crate::provision::configuration_download(engine, &pack.configuration, &BTreeMap::new())
            .unwrap();
    assert!(by_default
        .files
        .iter()
        .all(|p| p.url.starts_with("https://huggingface.co/")));
    assert_eq!(
        by_default,
        crate::provision::configuration_download(
            engine,
            &pack.configuration,
            &chose("huggingface")
        )
        .unwrap()
    );
    let mirrored =
        crate::provision::configuration_download(engine, &pack.configuration, &chose("modelscope"))
            .unwrap();
    assert_eq!(
        mirrored
            .files
            .iter()
            .filter(|p| p.url.starts_with("https://www.modelscope.cn/"))
            .count(),
        1
    );
    assert_eq!(
        mirrored.source,
        "ModelScope (unsloth/Muse-Glimmer-1.5-30B-GGUF) and huggingface:ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF"
    );

    // a configuration that says it is left without it, and is told so
    let text = "schema = 1\nkind = \"profile\"\nid = \"given\"\nname = \"Given\"\nengine = \"strata\"\n[values.strata]\ndownload_source = \"modelscope\"\n";
    let opened =
        quickai_core::profile::check::open_text(&registry, text, env!("CARGO_PKG_VERSION"))
            .unwrap();
    assert!(
        opened.notes.iter().any(|n| n.id == "private_setting"),
        "{:?}",
        opened.notes
    );
    assert!(!opened
        .configuration
        .values
        .contains_key("strata.download_source"));

    // fetched from a mirror on this computer, which has the same repository under the same name
    use crate::testkit::range_server::{RangeServer, Served};
    use sha2::{Digest, Sha256};
    let hub = RangeServer::start();
    let config = root.join("config");
    std::fs::create_dir_all(config.join("engines")).unwrap();
    std::fs::write(
        config.join("engines/strata.toml"),
        format!(
            "schema = 1\nkind = \"engine\"\nid = \"strata\"\n[[models.mirror]]\nid = \"modelscope\"\nurl = \"{}models/{{repo}}/resolve/master/{{path}}\"\n",
            hub.url("")
        ),
    )
    .unwrap();
    let local = build_registry(&ConfigDirs {
        user: Some(config.clone()),
        ..ConfigDirs::default()
    });
    let engine = strata(&local);
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let sha = |bytes: &[u8]| -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let text = format!(
        "schema = 1\nkind = \"profile\"\nid = \"tiny\"\nname = \"Tiny\"\nengine = \"strata\"\n\
         [[model]]\nrole = \"main\"\nfile = \"tiny.gguf\"\nfrom = \"huggingface:unsloth/Qwen4-35B-A3B-GGUF\"\npath = \"UD-X/tiny.gguf\"\nrevision = \"{rev}\"\ninto = \"{FAMILY}\"\nsize = {}\nsha256 = \"{}\"\n\
         [[model]]\nrole = \"vision\"\nfile = \"tiny.strata\"\nfrom = \"huggingface:strata-engine/Inkling-2-Mini-DFlash2\"\nrevision = \"{rev}\"\ninto = \"{FAMILY}\"\nsize = 10\n",
        data.len(),
        sha(&data),
        rev = "a".repeat(40),
    );
    let tiny = quickai_core::profile::check::open_text(&local, &text, env!("CARGO_PKG_VERSION"))
        .unwrap()
        .configuration;
    let mut download =
        crate::provision::configuration_download(engine, &tiny, &chose("modelscope")).unwrap();
    assert_eq!(
        download.files[0].url,
        hub.url("models/unsloth/Qwen4-35B-A3B-GGUF/resolve/master/UD-X/tiny.gguf")
    );
    assert!(download.files[1]
        .url
        .starts_with("https://huggingface.co/strata-engine/"));
    download.files.truncate(1);
    let fetch = |download: quickai_core::lookup::present::Download, dir: &Path| {
        let with = crate::downloader::FetchWith {
            logins: vec![(
                "huggingface.co".into(),
                quickai_core::profile::environment::Secret::new("hf_secret"),
            )],
            ..crate::downloader::FetchWith::default()
        };
        let mut job = crate::downloader::spawn_files_with(download, dir.to_path_buf(), with, || {});
        let began = std::time::Instant::now();
        loop {
            if let Some(outcome) = job.poll() {
                return outcome;
            }
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "the download did not end"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    hub.add(
        "models/unsloth/Qwen4-35B-A3B-GGUF/resolve/master/UD-X/tiny.gguf",
        Served::new(data.clone()),
    );
    let models = root.join("models");
    assert_eq!(fetch(download.clone(), &models).as_deref(), Ok("tiny.gguf"));
    assert_eq!(
        std::fs::read(models.join(FAMILY).join("tiny.gguf")).unwrap(),
        data
    );
    let seen = hub.seen();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|s| !s.login),
        "the login to Hugging Face went to the mirror: {seen:?}"
    );
    // a file that has changed on the mirror is not the pinned one, and is not kept
    let mut changed = data.clone();
    changed[1000] ^= 1;
    hub.add(
        "models/unsloth/Qwen4-35B-A3B-GGUF/resolve/master/UD-X/tiny.gguf",
        Served::new(changed),
    );
    let elsewhere = root.join("models-2");
    assert!(fetch(download, &elsewhere).is_err());
    assert!(!elsewhere.join(FAMILY).join("tiny.gguf").exists());
}

/// The stand-in for Strata's setup behind `strata install` (C238 S3c): it says what it was given, asks QuickAI's service
/// for files as Strata's setup does (the size of a file of the pack, a range of it, the tokenizer of Strata's builds at the
/// base `STRATA_QWEN4_SOURCE` names, a file at ModelScope's address), then prints the lines of JSON Strata's setup prints
/// and writes a run config in its install folder.
#[cfg(unix)]
fn setup_stand_in(dir: &Path) -> std::path::PathBuf {
    let bin = dir.join("terminal/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = dir.join("said");
    std::fs::create_dir_all(&log).unwrap();
    let script = format!(
        r#"#!/bin/sh
case "$1" in
  --version) echo 'strata-control 0.1.98'; exit 0 ;;
  install) shift ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
log='{log}'
echo "$@" > "$log/args"
env | grep -E '^(HF_ENDPOINT|MODELSCOPE_ENDPOINT|STRATA_QWEN4_SOURCE|STRATA_FEED_MODELS|STRATA_NO_ACQUIRE|STRATA_INSTALL_DIR|HOME)=' | sort > "$log/env"
[ -f "$STRATA_INSTALL_DIR/setup.py" ] || {{ echo '{{"schema_version":1,"event":"error","message":"this folder has no installer (setup.py)","exit_code":5}}'; exit 5; }}
echo '{{"schema_version":1,"event":"step","n":1,"title":"Checking the model files"}}'
curl -sfI "$HF_ENDPOINT/unsloth/Qwen4-35B-A3B-GGUF/resolve/85a51187d937d87d799be9a10fa30732ee31432c/mmproj-BF16.gguf" > "$log/head" || exit 3
curl -sf -r 0-3 "$HF_ENDPOINT/unsloth/Qwen4-35B-A3B-GGUF/resolve/85a51187d937d87d799be9a10fa30732ee31432c/mmproj-BF16.gguf" -o "$log/range" || exit 4
curl -sf "$STRATA_QWEN4_SOURCE/tokenizer/tokenizer.json" -o "$log/tokenizer.json" || exit 5
curl -sf "$MODELSCOPE_ENDPOINT/models/Qwen/Qwen4-35B-A3B/resolve/master/model.safetensors.index.json" -o "$log/index.json" || exit 6
echo '{{"schema_version":1,"event":"step","n":2,"title":"Building the view of the trunk"}}'
echo '{{"schema_version":1,"event":"progress","label":"trunk40.gguf","done_bytes":50,"total_bytes":100}}'
echo 'a line for people, on the side' >&2
echo '{{"schema_version":1,"event":"warning","message":"a warning that is not a failure"}}'
config="$STRATA_INSTALL_DIR/strata-qwen4-35b-a3b-ud-q4_k_xl.json"
echo '{{"exe":"component:strata-engine"}}' > "$config"
echo "{{\"schema_version\":1,\"event\":\"done\",\"exit_code\":0,\"run_config\":\"$config\"}}"
"#,
        log = log.display()
    );
    let path = bin.join("strata");
    std::fs::write(&path, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// E74 (C238 S3c): a pack whose files are all here is prepared by Strata's setup (`strata install --family --model … --yes
/// --no-start --output jsonl`), with its download addresses at QuickAI's service: the files QuickAI has are given from
/// where they are, the ones the pack does not list are fetched by QuickAI (from Hugging Face, ModelScope not being
/// chosen), Strata's lines say how far along it is, and the run config it names is kept with the command. The plan of a
/// run has the step until then, and none after: the run config is the model. A changed value prepares again.
#[cfg(unix)]
#[test]
fn p3_e74_a_pack_is_prepared_by_strata_s_setup_with_quickai_s_service_of_files() {
    use crate::jobs::JobEvent;
    use crate::prepare::hub::{Hub, HubFile, Upstream};
    use crate::testkit::range_server::{RangeServer, Served};
    use quickai_core::value::Value;
    if std::process::Command::new("curl")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("no curl here: the stand-in needs it");
        return;
    }
    let root = crate::testkit::scratch("e74");
    let registry = registry();
    let engine = strata(&registry);
    let id = format!("strata-{FAMILY}-ud-q4-k-xl");
    let pack = crate::configurations::entry(&registry, &id).expect("the pack");
    let models = root.join("models");
    let data = root.join("data");

    // the command, from the pack's values over the person's
    let mut facts = computer("linux", "x86_64", &["nvidia"], &[], &[]);
    facts.data_dir = data.display().to_string();
    let mut values: BTreeMap<String, Value> = pack.configuration.values.clone();
    values.insert(
        "strata.models_dir".into(),
        Value::from(models.display().to_string()),
    );
    let command =
        quickai_core::models::prepare_command(engine, &values, &facts).expect("a pack is prepared");
    let models_dir = models.display().to_string();
    let data_dir = format!("{}/strata/data", data.display());
    assert_eq!(
        command.args,
        [
            "install",
            "--family",
            FAMILY,
            "--model",
            "UD-Q4_K_XL",
            "--yes",
            "--no-start",
            "--output",
            "jsonl",
            "--models-dir",
            &models_dir,
            "--data-dir",
            &data_dir,
            "--source",
            "huggingface",
            "--context",
            "131072",
            "--vision",
            "yes",
            "--mtp",
            "on",
            "--vram-reserve-mib",
            "700",
        ]
    );
    assert_eq!(command.unset, ["STRATA_NO_ACQUIRE"]);
    // ModelScope chosen: Strata's setup is told so
    let mut chose = values.clone();
    chose.insert("strata.download_source".into(), Value::from("modelscope"));
    let other = quickai_core::models::prepare_command(engine, &chose, &facts).unwrap();
    assert!(other
        .args
        .windows(2)
        .any(|w| w == ["--source", "modelscope"]));
    // and what it makes of the files is the same: another context is another preparation, another site is none
    assert_eq!(other.given(), command.given());
    chose.insert("strata.context".into(), Value::from("32768"));
    let other = quickai_core::models::prepare_command(engine, &chose, &facts).unwrap();
    // a configuration of Strata's that names no pack (a run config of the person's own) is not prepared
    let mut own = values.clone();
    own.remove("strata.pack");
    assert!(quickai_core::models::prepare_command(engine, &own, &facts).is_none());

    // the pack's files, here; Hugging Face is the tests' service, which has the files the pack does not list
    let folder = models.join(FAMILY);
    std::fs::create_dir_all(&folder).unwrap();
    let files: Vec<HubFile> = pack
        .configuration
        .models
        .iter()
        .map(|m| {
            let name = file_of(m);
            std::fs::write(folder.join(name), b"0123456789").unwrap();
            HubFile {
                repo: m
                    .from
                    .as_deref()
                    .unwrap()
                    .trim_start_matches("huggingface:")
                    .into(),
                path: m.path.clone().unwrap_or_else(|| name.to_string()),
                local: folder.join(name),
            }
        })
        .collect();
    let hf = RangeServer::start();
    hf.add(
        "strata-engine/Qwen4-35B-A3B-Strata/resolve/main/tokenizer/tokenizer.json",
        Served::new(b"{\"model\":{}}".to_vec()),
    );
    hf.add(
        "Qwen/Qwen4-35B-A3B/resolve/main/model.safetensors.index.json",
        Served::new(b"{\"weight_map\":{}}".to_vec()),
    );
    let hub = Hub::start(
        files,
        Upstream {
            hugging_face: hf.url("").trim_end_matches('/').to_string(),
            mirrors: quickai_core::models::mirrors(engine).to_vec(),
            chosen: None,
            with: crate::downloader::FetchWith::default(),
            cache: data.join("prepared/strata/fetched"),
        },
    )
    .unwrap();
    let binary = setup_stand_in(&root);
    facts.binary = Some(binary.display().to_string());
    let (engine_env, mkdir) = quickai_core::models::spawn_env_alone(engine, &facts);
    let events = std::sync::Mutex::new(Vec::new());
    let run = crate::prepare::Run {
        engine: "strata",
        configuration: &id,
        binary: &binary,
        command: &command,
        engine_env: &engine_env,
        mkdir: &mkdir,
        data_dir: &data,
        hub: Some(&hub),
    };
    let send = |e: JobEvent<std::path::PathBuf>| events.lock().unwrap().push(e);
    let result = crate::prepare::run(&run, &send, &std::sync::atomic::AtomicBool::new(false))
        .unwrap_or_else(|e| {
            let said: Vec<String> = events
                .lock()
                .unwrap()
                .iter()
                .filter_map(|e| match e {
                    JobEvent::Status(s) => Some(s.clone()),
                    _ => None,
                })
                .collect();
            panic!("{e}\n{said:#?}")
        });
    let install = data.join("strata/install");
    assert_eq!(result, install.join("strata-qwen4-35b-a3b-ud-q4_k_xl.json"));
    assert!(
        install.join("setup.py").is_file(),
        "what `strata install` runs, beside the run configs"
    );
    let said = root.join("said");
    let env = std::fs::read_to_string(said.join("env")).unwrap();
    assert!(env.contains("HF_ENDPOINT=http://127.0.0.1:"), "{env}");
    assert!(env.contains("/huggingface\n"), "{env}");
    assert!(
        env.contains("/strata-engine/Qwen4-35B-A3B-Strata/resolve/main\n"),
        "{env}"
    );
    assert!(
        env.contains("MODELSCOPE_ENDPOINT=http://127.0.0.1:"),
        "{env}"
    );
    assert!(env.contains("STRATA_FEED_MODELS=0"), "{env}");
    assert!(
        !env.contains("STRATA_NO_ACQUIRE"),
        "it would refuse the preparation: {env}"
    );
    assert!(
        env.contains(&format!("HOME={}/strata/home", data.display())),
        "in Strata's folders: {env}"
    );
    assert_eq!(std::fs::read(said.join("range")).unwrap(), b"0123");
    assert_eq!(
        std::fs::read(said.join("tokenizer.json")).unwrap(),
        b"{\"model\":{}}"
    );
    // what QuickAI has was not fetched; what it had not was, once each, from Hugging Face
    let asked: Vec<String> = hf.seen().iter().map(|s| s.path.clone()).collect();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked.iter().all(|p| !p.contains(".gguf")), "{asked:?}");
    let events = events.into_inner().unwrap();
    assert!(events
        .iter()
        .any(|e| matches!(e, JobEvent::Fraction(f) if (*f - 0.5).abs() < 0.01)));
    assert!(events.iter().any(|e| matches!(e, JobEvent::Detail(d) if d == "Strata prepares the files · Building the view of the trunk")));
    assert!(events
        .iter()
        .any(|e| matches!(e, JobEvent::Status(s) if s.starts_with("QuickAI: Gave unsloth/"))));
    drop(hub);

    // kept: the same command finds it, another does not
    assert_eq!(
        crate::prepare::prepared(&data, "strata", &id, &command.given()),
        Some(result.clone())
    );
    assert_eq!(
        crate::prepare::prepared(&data, "strata", &id, &other.given()),
        None
    );
    assert_eq!(
        crate::prepare::prepared_once(&data, "strata", &id),
        Some(result.clone())
    );

    // the plan of a run: until it is prepared, a step after the downloads; then none, and the run config is what runs
    let plan_root = crate::testkit::scratch("e74-plan");
    let (_, events) = check_pack(&plan_root, &id, &[]);
    let kinds: Vec<String> = plan_steps(&events).iter().map(|s| s.kind.clone()).collect();
    assert_eq!(
        kinds,
        ["install", "fetch", "fetch", "fetch", "prepare", "start"]
    );
    let step = plan_steps(&events)
        .into_iter()
        .find(|s| s.kind == "prepare")
        .unwrap();
    assert_eq!(step.text, format!("Strata prepares the files ({id})"));
    assert!(!plan_root.join("data").exists(), "a check writes nothing");
    // prepared with what the run would give it: no step, and nothing else changes
    let plan_data = plan_root.join("data");
    let mut there = values.clone();
    there.insert(
        "strata.models_dir".into(),
        Value::from(plan_data.join("strata/models").display().to_string()),
    );
    facts.data_dir = plan_data.display().to_string();
    let given = quickai_core::models::prepare_command(engine, &there, &facts)
        .unwrap()
        .given();
    let config = plan_data.join("strata/install/strata-qwen4-35b-a3b-ud-q4_k_xl.json");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "{}").unwrap();
    let record = crate::prepare::record_path(&plan_data, "strata", &id);
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(
        &record,
        serde_json::to_string(&crate::prepare::Record {
            given: given.clone(),
            result: config.clone(),
            sha256: Some(format!(
                "{:x}",
                <sha2::Sha256 as sha2::Digest>::digest(b"{}")
            )),
        })
        .unwrap(),
    )
    .unwrap();
    let (_, events) = check_pack(&plan_root, &id, &[]);
    let kinds: Vec<String> = plan_steps(&events).iter().map(|s| s.kind.clone()).collect();
    assert_eq!(kinds, ["install", "fetch", "fetch", "fetch", "start"]);
    // another configuration of the pack was prepared into the same run config since: prepared again
    std::fs::write(&config, "{\"other\": true}").unwrap();
    let (_, events) = check_pack(&plan_root, &id, &[]);
    assert!(plan_steps(&events).iter().any(|s| s.kind == "prepare"));
    std::fs::write(&config, "{}").unwrap();
    // another context than it was prepared with: prepared again
    std::fs::write(
        &record,
        serde_json::to_string(&crate::prepare::Record {
            given: vec!["install".into()],
            result: config,
            sha256: None,
        })
        .unwrap(),
    )
    .unwrap();
    let (_, events) = check_pack(&plan_root, &id, &[]);
    assert!(plan_steps(&events).iter().any(|s| s.kind == "prepare"));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&plan_root);
}

/// E76 (C238 S4): How it runs for Strata is what its setup is given. The context is one of Strata's lengths, the
/// pictures one of its readers, the draft layer and the room left on the card two switches; each is a word of
/// `strata install`, so that a change prepares the model again; and the document says how Strata shares a model out,
/// for the panel to say in place of the choice of cards.
#[test]
fn p3_e76_how_it_runs_for_strata_is_what_its_setup_is_given() {
    use quickai_core::value::Value;
    let registry = registry();
    let engine = strata(&registry);
    let id = format!("strata-{FAMILY}-compact");
    let pack = crate::configurations::entry(&registry, &id).expect("the pack");
    let facts = computer("linux", "x86_64", &["nvidia"], &[], &[]);
    let values: BTreeMap<String, Value> = pack.configuration.values.clone();
    let after = |command: &quickai_core::models::PrepareCommand, flag: &str| -> String {
        let at = command.args.iter().position(|a| a == flag).expect(flag);
        command.args[at + 1].clone()
    };
    // Strata's own defaults, except the draft layer, which is asked for by name (Auto leaves it unbuilt)
    let plain = quickai_core::models::prepare_command(engine, &values, &facts).unwrap();
    assert_eq!(after(&plain, "--context"), "131072");
    assert_eq!(after(&plain, "--vision"), "yes");
    assert_eq!(after(&plain, "--mtp"), "on");
    assert_eq!(after(&plain, "--vram-reserve-mib"), "700");
    // the person's choices on How it runs
    let mut chosen = values.clone();
    chosen.insert("strata.context".into(), Value::from("262144"));
    chosen.insert("strata.pictures".into(), Value::from("no"));
    chosen.insert("strata.guess".into(), Value::Bool(false));
    chosen.insert("strata.leave_room".into(), Value::Bool(true));
    // a length above the longest the model takes is the longest it takes (the list of lengths greys the longer ones)
    let mut short = values.clone();
    short.insert("strata.context".into(), Value::from("1048576"));
    let whole = quickai_core::models::prepare_command(engine, &short, &facts).unwrap();
    assert_eq!(after(&whole, "--context"), "1048576", "Qwen4 takes it all");
    short.insert("strata.longest".into(), Value::Int(262144));
    let held = quickai_core::models::prepare_command(engine, &short, &facts).unwrap();
    assert_eq!(after(&held, "--context"), "262144");
    let changed = quickai_core::models::prepare_command(engine, &chosen, &facts).unwrap();
    assert_eq!(after(&changed, "--context"), "262144");
    assert_eq!(after(&changed, "--vision"), "no");
    assert_eq!(after(&changed, "--mtp"), "off");
    assert_eq!(after(&changed, "--vram-reserve-mib"), "3072");
    assert_ne!(plain.args, changed.args, "another command: prepared again");

    // the fields: Context is a choice of lengths, shown by their words; the rest are Extras
    let field = |id: &str| {
        engine
            .doc
            .fields
            .iter()
            .find(|f| f.id == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    let context = field("context");
    assert_eq!(context.ui.widget.as_deref(), Some("lengths"));
    assert_eq!(context.ui.section.as_deref(), Some("primary"));
    assert_eq!(context.ui.longest.as_deref(), Some("longest"));
    assert_eq!(
        context.options,
        ["8192", "32768", "65536", "131072", "262144", "524288", "1048576"]
    );
    assert_eq!(
        context.ui.labels,
        ["8K", "32K", "64K", "128K", "256K", "512K", "1M"]
    );
    assert_eq!(
        field("pictures").ui.labels,
        ["Auto", "Card", "Processor", "Off"]
    );
    for id in ["pictures", "guess", "leave_room"] {
        assert_eq!(field(id).ui.section.as_deref(), Some("extras"), "{id}");
    }
    // a configuration carries them, so that a computer QuickAI sets up runs the pack as it runs here
    for id in ["context", "pictures", "guess", "leave_room"] {
        assert_eq!(
            field(id).share,
            Some(quickai_core::doc::engine::Share::Yes),
            "{id}"
        );
    }
    assert!(engine
        .doc
        .engine
        .graphics_note
        .as_deref()
        .is_some_and(|n| n.starts_with("Strata shares the model out by itself")));
}

/// E83 (C240): where the pictures of Inkling 2 Mini are read follows the choice of *Pictures* and the card. Strata's
/// server drops the option its setup writes, so the choice goes to the engine as a variable: Card and Processor as chosen,
/// and Auto is the card on a computer with an AMD card, whose engine would read a picture with one thread of the
/// processor. Elsewhere Auto says nothing, and Strata's own rule decides. A picture the card reads keeps Strata's limit of
/// 0.8 megapixels, since one that finds no room there goes to the processor; a Mac, whose memory is shared, has none.
#[test]
fn p3_e83_the_pictures_of_inkling_are_read_where_the_choice_and_the_card_say() {
    use quickai_core::value::Value;
    let registry = registry();
    let engine = strata(&registry);
    let model = ModelInfo {
        id: "strata-inkling-2-mini-sq-15".into(),
        display: "strata-inkling-2-mini-sq-15".into(),
        path: "/data/strata/install/strata-inkling-2-mini-sq-15.json".into(),
        size_bytes: 0,
    };
    let started = |facts: &HostFacts, pictures: Option<&str>| -> (Option<String>, Option<String>) {
        let mut selection = Selection::new("strata").with_model(model.clone());
        if let Some(choice) = pictures {
            selection = selection.set("strata.pictures", choice);
        }
        let p = plan(&registry, &selection, facts)
            .unwrap_or_else(|e| panic!("the planner refused: {e:#?}"));
        let p = serde_json::to_value(&p).unwrap();
        let set = |name: &str| {
            let values: Vec<String> = p["units"][0]["start"][0]["env"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["name"] == name)
                .map(|e| e["mode"]["value"].as_str().unwrap().to_string())
                .collect();
            assert!(values.len() < 2, "{name} is said twice: {values:?}");
            values.into_iter().next()
        };
        (
            set("STRATA_INK_VISION_READER"),
            set("STRATA_INKLING_IMAGE_MAX_MP"),
        )
    };
    let said = |reader: Option<&str>, size: Option<&str>| {
        (reader.map(String::from), size.map(String::from))
    };
    let amd = computer("linux", "x86_64", &["amd"], &["gfx1201"], &[]);
    let amd_beside_intel = computer("linux", "x86_64", &["amd", "intel"], &["gfx1201"], &[]);
    let nvidia = computer("linux", "x86_64", &["nvidia"], &[], &[]);
    // the graphics of an AMD processor beside an NVIDIA card: Strata runs on the NVIDIA card
    let nvidia_beside_amd = computer("linux", "x86_64", &["amd", "nvidia"], &[], &[]);
    let mac = computer("macos", "aarch64", &["apple"], &[], &[]);
    for (facts, pictures, wanted) in [
        (&amd, None, said(Some("gpu"), Some("0.8"))),
        (&amd, Some("yes"), said(Some("gpu"), Some("0.8"))),
        (&amd_beside_intel, None, said(Some("gpu"), Some("0.8"))),
        (&amd, Some("gpu"), said(Some("gpu"), Some("0.8"))),
        (&amd, Some("cpu"), said(Some("cpu"), None)),
        (&amd, Some("no"), said(None, None)),
        (&nvidia, None, said(None, None)),
        (&nvidia_beside_amd, None, said(None, None)),
        (&nvidia, Some("gpu"), said(Some("gpu"), Some("0.8"))),
        (&nvidia, Some("cpu"), said(Some("cpu"), None)),
        (&mac, None, said(None, None)),
        (&mac, Some("gpu"), said(Some("gpu"), None)),
    ] {
        assert_eq!(
            started(facts, pictures),
            wanted,
            "{:?} {pictures:?}",
            facts.gpu_vendors
        );
    }

    // Strata's setup is told the same, so that the run config agrees once Strata's server passes the option on; only for
    // this family, whose reader is in the engine
    let vision = |facts: &HostFacts, family: &str, pictures: &str| -> String {
        let mut values: BTreeMap<String, Value> = BTreeMap::new();
        values.insert("strata.family".into(), Value::from(family));
        values.insert("strata.pack".into(), Value::from("SQ-15"));
        values.insert("strata.pictures".into(), Value::from(pictures));
        let command = quickai_core::models::prepare_command(engine, &values, facts).unwrap();
        let at = command.args.iter().position(|a| a == "--vision").unwrap();
        command.args[at + 1].clone()
    };
    assert_eq!(vision(&amd, "inkling-2-mini", "yes"), "gpu");
    assert_eq!(vision(&amd, "inkling-2-mini", "cpu"), "cpu");
    assert_eq!(vision(&amd, "inkling-2-mini", "no"), "no");
    assert_eq!(vision(&amd, FAMILY, "yes"), "yes");
    assert_eq!(vision(&nvidia, "inkling-2-mini", "yes"), "yes");
}

/// E81: Strata keeps the conversations of Inkling 2 Mini on the drive unless its run config says not to, so the setup
/// file QuickAI writes says it there once Strata's setup has written the run config: none by default, up to 8 GB when the
/// person turns *Keep conversations on disk* on. It is another preparation, it is asked about when a file from elsewhere
/// turns it on, the run config of another family is left as Strata wrote it, and a setup that fails stays a failure.
#[cfg(unix)]
#[test]
fn p3_e81_the_conversations_of_inkling_are_kept_on_the_drive_only_when_the_person_says_so() {
    use quickai_core::value::Value;
    if std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipped: no python3");
        return;
    }
    let root = crate::testkit::scratch("e81");
    let registry = registry();
    let engine = strata(&registry);
    let field = engine
        .doc
        .fields
        .iter()
        .find(|f| f.id == "keep_conversations")
        .expect("the switch");
    assert_eq!(
        field.share(),
        Some(quickai_core::doc::engine::Share::Review)
    );
    let mut facts = computer("linux", "x86_64", &["nvidia"], &[], &[]);
    facts.data_dir = root.join("data").display().to_string();

    // the Terminal whose Python runs the setup, with a setup that writes the run config as Strata's does
    let terminal = root.join("terminal");
    std::fs::create_dir_all(terminal.join("python/bin")).unwrap();
    std::fs::write(terminal.join("VERSION"), "0.1.98").unwrap();
    // the setup takes its own modules from the folder it is in, as Strata's does (a person's run of 2026-12-13 ended there)
    std::fs::create_dir_all(terminal.join("strata_control")).unwrap();
    std::fs::write(terminal.join("strata_control/acquisition.py"), "").unwrap();
    std::fs::write(
        terminal.join("setup.py"),
        "import json, os, sys\nfrom strata_control import acquisition\nif __name__ == '__main__':\n    w = dict(zip(sys.argv, sys.argv[1:]))\n    name = 'strata-%s-%s.json' % (w['--family'], w['--model'].lower())\n    json.dump({'model_name': 'x'}, open(os.path.join(os.environ['STRATA_INSTALL_DIR'], name), 'w'))\n    sys.exit(int(os.environ.get('ENDS', '0')))\n",
    )
    .unwrap();
    let install = root.join("data/strata/install");
    let run = |id: &str,
               keep: Option<bool>,
               ends: &str|
     -> (bool, serde_json::Value, Vec<String>) {
        let pack = crate::configurations::entry(&registry, id).expect("the pack");
        let mut values = pack.configuration.values.clone();
        if let Some(keep) = keep {
            values.insert("strata.keep_conversations".into(), Value::Bool(keep));
        }
        let command = quickai_core::models::prepare_command(engine, &values, &facts).unwrap();
        for (path, text) in &command.write {
            let path = Path::new(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        // as the Terminal's own Python runs it: its executable is below the Terminal's folder
        let driver = format!(
            "import runpy, sys\nsys.executable = {:?}\nsys.argv = sys.argv[1:]\nrunpy.run_path(sys.argv[0], run_name='__main__')\n",
            terminal.join("python/bin/python3").display().to_string()
        );
        let done = std::process::Command::new("python3")
            .args(["-I", "-c", &driver])
            .arg(install.join("setup.py"))
            .args(&command.args[1..])
            .envs(command.env.iter().cloned())
            .env("STRATA_INSTALL_DIR", &install)
            .env("ENDS", ends)
            .output()
            .unwrap();
        let name = format!(
            "strata-{}-{}.json",
            values["strata.family"].as_str().unwrap(),
            values["strata.pack"].as_str().unwrap().to_lowercase()
        );
        let written = std::fs::read_to_string(install.join(&name))
            .unwrap_or_else(|e| panic!("{name}: {e}\n{}", String::from_utf8_lossy(&done.stderr)));
        (
            done.status.success(),
            serde_json::from_str(&written).unwrap(),
            command.given(),
        )
    };
    let inkling = "strata-inkling-2-mini-gsq-rco-iq3-s";
    let (ended, config, plain) = run(inkling, None, "0");
    assert!(ended);
    assert_eq!(config["conversation_cache_gb"], 0, "{config}");
    assert_eq!(config["model_name"], "x", "what Strata wrote stays");
    let (_, config, kept) = run(inkling, Some(true), "0");
    assert_eq!(config["conversation_cache_gb"], 8);
    assert_ne!(plain, kept, "another preparation");
    // Strata's setup failed: so does this, and its run config is not touched
    let (ended, config, _) = run(inkling, None, "3");
    assert!(!ended);
    assert!(config.get("conversation_cache_gb").is_none());
    let (ended, config, _) = run("strata-qwen4-35b-a3b-compact", None, "0");
    assert!(ended && config.get("conversation_cache_gb").is_none());
    let _ = std::fs::remove_dir_all(&root);
}

/// A check of `target` (a configuration's id or file) on a computer with these cards, whatever comes of it.
fn check_on(
    root: &Path,
    target: &str,
    gpus: Vec<crate::gpu::GpuVendor>,
) -> (crate::provision::Outcome, Vec<crate::provision::Event>) {
    use crate::provision::{FetchWord, Options, Request};
    let _github = stand_in_github(root);
    let request = Request {
        dirs: ConfigDirs {
            user: Some(root.join("config")),
            data: Some(root.join("data")),
            ..ConfigDirs::default()
        },
        target: target.to_string(),
        options: Options {
            dry_run: true,
            gpus: Some(gpus),
            fetch: vec![FetchWord {
                key: "huggingface_endpoint".into(),
                value: quickai_core::profile::environment::Secret::new("http://127.0.0.1:9"),
                origin: "--hf-endpoint".into(),
            }],
            ..Options::default()
        },
    };
    let events = std::sync::Mutex::new(Vec::new());
    let outcome = crate::provision::up(
        &request,
        &mut |e| events.lock().unwrap().push(e),
        &Default::default(),
    );
    (outcome, events.into_inner().unwrap())
}

/// E79 (C238 S5): a pack the window sends to a computer it sets up is planned there as the pack it is. Its files are
/// vouched for by Strata's list on that computer, file for file (the same name, repository, path, commit, size and
/// SHA-256), so they are fetched with no question and then prepared by Strata's setup there, with the How it runs
/// values the file carries; a file of it that differs from the list is asked about, as any file from outside is; and on
/// a computer without a card Strata supports, nothing is installed: the run stops with Strata's own reason.
#[test]
fn p3_e79_a_pack_sent_to_another_computer_is_planned_there_as_the_pack() {
    use crate::gpu::GpuVendor;
    use crate::provision::{FailureKind, Outcome};
    let root = crate::testkit::scratch("e79");
    let id = format!("strata-{FAMILY}-compact");
    let pack = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("manifests/profiles/strata/{id}.toml")),
    )
    .unwrap();
    // what the window sends: the pack's files, with the values of How it runs
    let sent = root.join("sent.toml");
    let text = pack.replace(
        "[values.strata]\n",
        "[values.strata]\ncontext = \"262144\"\nguess = false\n",
    );
    assert_ne!(text, pack);
    std::fs::write(&sent, &text).unwrap();
    let (outcome, events) = check_on(&root, &sent.display().to_string(), vec![GpuVendor::Nvidia]);
    let planned = match &outcome {
        Outcome::Planned => true,
        Outcome::Failed(f) => matches!(f.lack, Some(crate::provision::Lack::Room { .. })),
        _ => false,
    };
    assert!(planned, "{outcome:?}");
    let kinds: Vec<String> = plan_steps(&events).iter().map(|s| s.kind.clone()).collect();
    assert_eq!(
        kinds,
        ["install", "fetch", "fetch", "fetch", "fetch", "prepare", "start"]
    );
    let prepare = plan_steps(&events)
        .into_iter()
        .find(|s| s.kind == "prepare")
        .unwrap();
    assert!(prepare.text.contains(&id), "{}", prepare.text);

    // one file that is not as Strata's list has it: asked about
    let tampered = root.join("tampered.toml");
    std::fs::write(
        &tampered,
        text.replacen(
            "sha256 = \"8719b8a8062958b26345759020c6f72317ef1a1acd83df2387ca032cf226cbf7\"",
            "sha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"",
            1,
        ),
    )
    .unwrap();
    let (outcome, _) = check_on(
        &root,
        &tampered.display().to_string(),
        vec![GpuVendor::Nvidia],
    );
    match outcome {
        Outcome::Failed(f) => assert_eq!(f.kind, FailureKind::Asks, "{}", f.message),
        other => panic!("{other:?}"),
    }

    // no card Strata supports: it stops before anything, with why (a Mac of Apple silicon is a card of its own)
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return;
    }
    let (outcome, events) = check_on(&root, &sent.display().to_string(), Vec::new());
    match outcome {
        Outcome::Failed(f) => {
            assert_eq!(f.kind, FailureKind::Computer);
            assert!(
                f.message.starts_with(
                    "Strata cannot run on this computer: it needs a graphics card it supports."
                ),
                "{}",
                f.message
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(!events
        .iter()
        .any(|e| matches!(e, crate::provision::Event::Plan { .. })));
    let _ = std::fs::remove_dir_all(&root);
}

/// E80: a pack of every family is planned on a computer QuickAI sets up as it is here: each file goes where Strata's
/// setup looks for it (a folder of its size, the folders of a ready-made pack, or the models folder itself for a picture
/// reader the sizes share), and Strata then prepares it. The folders are those of the built-in list, so a computer with
/// no window holds a configuration to the same ones; a folder that is not among them is refused.
#[test]
fn p3_e80_a_pack_of_every_family_is_planned_where_strata_keeps_its_files() {
    let registry = registry();
    let mut seen: Vec<String> = Vec::new();
    for pack in crate::configurations::listed(&registry, "strata") {
        let family = pack.configuration.values["strata.family"]
            .as_str()
            .unwrap()
            .to_string();
        if seen.contains(&family) {
            continue;
        }
        let root = crate::testkit::scratch(&format!("e80-{family}"));
        let (_, events) = check_pack(&root, &pack.id, &[]);
        let files = fetched(&events);
        let models = root.join("data/strata/models");
        let wanted: Vec<std::path::PathBuf> = pack
            .configuration
            .models
            .iter()
            .map(|m| match &m.into {
                Some(into) => models.join(into).join(file_of(m)),
                None => models.join(file_of(m)),
            })
            .collect();
        let planned: Vec<std::path::PathBuf> = files.iter().map(|f| (&f.to).into()).collect();
        assert_eq!(planned, wanted, "{}", pack.id);
        assert!(
            plan_steps(&events).iter().any(|s| s.kind == "prepare"),
            "{}",
            pack.id
        );
        let _ = std::fs::remove_dir_all(&root);
        seen.push(family);
    }
    seen.sort();
    assert_eq!(
        seen,
        [
            "coder",
            "glimmer",
            "gyro",
            "hy4-flash",
            "inkling-2-mini",
            "nemochonk",
            "nvfp4",
            "ornith",
            "qwen",
            "qwen36",
            FAMILY,
            "swift",
            "unsloth"
        ]
    );

    // a folder Strata's list does not use
    let root = crate::testkit::scratch("e80-elsewhere");
    let id = "strata-qwen3-6-35b-a3b-ud-q4-k-xl";
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("manifests/profiles/strata/{id}.toml")),
    )
    .unwrap();
    let sent = root.join("sent.toml");
    std::fs::write(
        &sent,
        text.replace("into = \"qwen36-UD-Q4_K_XL\"", "into = \"somewhere-else\""),
    )
    .unwrap();
    let (outcome, _) = check_on(
        &root,
        &sent.display().to_string(),
        vec![crate::gpu::GpuVendor::Nvidia],
    );
    match outcome {
        crate::provision::Outcome::Failed(f) => assert!(
            f.message
                .contains("is to go in the folder `somewhere-else`"),
            "{}",
            f.message
        ),
        other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_dir_all(&root);
}

fn plan_steps(events: &[crate::provision::Event]) -> Vec<crate::provision::StepInfo> {
    events
        .iter()
        .find_map(|e| match e {
            crate::provision::Event::Plan { steps } => Some(steps.clone()),
            _ => None,
        })
        .expect("a plan was made")
}
