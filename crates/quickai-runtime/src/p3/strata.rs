//! Group E, from E60: Strata as the application ships it (C238), a document in `manifests/engines/strata.toml`: that it
//! loads clean and is the one the docs show, which computers it runs on and where it is greyed (decision D2), which
//! file of a release is its command line for each system, and what the planner makes of a run config.

use std::collections::BTreeMap;
use std::path::Path;

use quickai_core::plan::{plan, HostFacts, ModelInfo, Selection};
use quickai_core::registry::{Engine, Registry};

use crate::config::{build_registry, ConfigDirs};

const BINARY: &str = "/data/strata/terminal/v0.2.30-strata-control-0.1.79-linux-x86_64/bin/strata";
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
    // the files of the release v0.2.30, as GitHub listed them on 2026-12-13 (the engines' own packages are for the
    // command line to choose, never a build of QuickAI's)
    let names = [
        "install-manifest.txt",
        "install.ps1",
        "install.sh",
        "latest.json",
        "SHA256SUMS.txt",
        "Strata-0.2.30-linux-x86_64.AppImage",
        "Strata-0.2.30-linux-x86_64.AppImage.sig",
        "Strata-0.2.30-windows-x64-setup.exe",
        "strata-control-0.1.77-macos-arm64.tar.gz",
        "strata-control-0.1.79-linux-aarch64.tar.gz",
        "strata-control-0.1.79-linux-x86_64.tar.gz",
        "strata-control-0.1.79-windows-x86_64.zip",
        "strata-feed-linux-aarch64.json",
        "strata-feed.json",
        "strata-q4-lite-0.1.79-linux-aarch64-cuda-cuda13.tar.gz",
        "strata-q4-lite-0.1.79-linux-x86_64-cuda-cuda13.tar.gz",
        "strata-q4-lite-0.1.79-linux-x86_64-hip-rx9070.tar.gz",
        "strata-q4-lite-0.1.79-windows-x86_64-cuda-cuda12.tar.gz",
        "strata-q4-lite-0.1.79-windows-x86_64-sycl-port.tar.gz",
    ];
    let pins = &engine.doc.acquire.as_ref().unwrap().pins;
    for (os, arch, wanted) in [
        (
            "linux",
            "x86_64",
            "strata-control-0.1.79-linux-x86_64.tar.gz",
        ),
        (
            "linux",
            "aarch64",
            "strata-control-0.1.79-linux-aarch64.tar.gz",
        ),
        (
            "windows",
            "x86_64",
            "strata-control-0.1.79-windows-x86_64.zip",
        ),
        (
            "macos",
            "aarch64",
            "strata-control-0.1.77-macos-arm64.tar.gz",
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
