//! The reference pages for engine and vocabulary documents are generated from the types, and these
//! tests keep them honest (docs/implementation-plan.md, WP2.7 and WP3.6): each checked-in page is
//! the generated one, every table lists exactly the fields of the type behind it, every field type
//! is listed, and the keys of the shapes that are enum variants (or that a table of its own does not
//! cover) are ones the typed schema accepts.

use std::path::{Path, PathBuf};

use quickai_core::doc::catalog::CatalogDoc;
use quickai_core::doc::engine::EngineDoc;
use quickai_core::doc::profile::ProfileDoc;
use quickai_core::doc::read_body;
use quickai_core::doc::reference::{
    render, render_catalog, render_profile, render_vocab, type_name, CATALOG_GROUPS, GROUPS,
    PROFILE_GROUPS, TYPES, VOCAB_GROUPS,
};
use quickai_core::doc::vocab::VocabDoc;

const ENGINE_RS: &str = include_str!("../src/doc/engine.rs");
const VOCAB_RS: &str = include_str!("../src/doc/vocab.rs");
const CATALOG_RS: &str = include_str!("../src/doc/catalog.rs");
const PROFILE_RS: &str = include_str!("../src/doc/profile.rs");

fn page_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("docs")
        .join("reference")
        .join(name)
}

#[test]
fn the_checked_in_page_is_the_generated_one() {
    check_golden("engine-fields.md", render());
}

#[test]
fn the_checked_in_vocabulary_page_is_the_generated_one() {
    check_golden("vocab-fields.md", render_vocab());
}

#[test]
fn the_checked_in_catalog_page_is_the_generated_one() {
    check_golden("catalog-fields.md", render_catalog());
}

#[test]
fn p3_a06_the_checked_in_configuration_page_is_the_generated_one() {
    check_golden("profile-fields.md", render_profile());
}

fn check_golden(name: &str, generated: String) {
    let path = page_path(name);
    if std::env::var_os("QUICKAI_UPDATE_GOLDEN").is_some_and(|v| !v.is_empty() && v != "0") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &generated).unwrap();
        return;
    }
    let on_disk = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| {
            panic!(
                "{} is unreadable ({e}); generate it with QUICKAI_UPDATE_GOLDEN=1",
                path.display()
            )
        })
        .replace("\r\n", "\n");
    assert!(
        on_disk == generated,
        "{} is out of date; run `QUICKAI_UPDATE_GOLDEN=1 cargo test -p quickai-core --test reference` and read the diff",
        path.display()
    );
}

/// The keys of `struct <name>` in `source` as a document spells them (a `rename = "..."` in a
/// `#[serde(...)]` wins), read from the source of the types.
fn struct_keys(source: &str, name: &str) -> Vec<String> {
    let start = source
        .lines()
        .position(|l| l.starts_with(&format!("pub struct {name} {{")))
        .unwrap_or_else(|| panic!("no `pub struct {name}` in the types"));
    let mut keys = Vec::new();
    let mut rename: Option<String> = None;
    let mut flattened = false;
    for line in source.lines().skip(start + 1) {
        if line == "}" {
            break;
        }
        let trimmed = line.trim();
        if trimmed.starts_with("#[serde(") && trimmed.contains("flatten") {
            // the keys of a flattened field are another type's: the field is no key of its own
            flattened = true;
        } else if trimmed.starts_with("#[serde(") && trimmed.contains("rename = \"") {
            rename = trimmed
                .split("rename = \"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .map(str::to_string);
        } else if let Some(rest) = trimmed.strip_prefix("pub ") {
            let field = rest.split(':').next().unwrap().trim().to_string();
            let key = rename.take().unwrap_or(field);
            if !std::mem::take(&mut flattened) {
                keys.push(key);
            }
        }
    }
    keys
}

#[test]
fn p3_e19_every_table_lists_exactly_the_fields_of_its_type_in_both_directions() {
    for (types, groups) in [
        (ENGINE_RS, GROUPS),
        (VOCAB_RS, VOCAB_GROUPS),
        (CATALOG_RS, CATALOG_GROUPS),
        (PROFILE_RS, PROFILE_GROUPS),
    ] {
        for group in groups {
            let Some(source) = group.source else { continue };
            let mut documented: Vec<String> = group
                .attributes
                .iter()
                .map(|a| a.name.to_string())
                .collect();
            let mut actual = struct_keys(types, source);
            documented.sort();
            actual.sort();
            assert_eq!(
                documented, actual,
                "the table `{}` and `struct {source}` disagree: add or remove a row in doc/reference.rs",
                group.heading
            );
        }
    }
}

#[test]
fn the_vocabulary_page_has_a_table_for_every_type_of_the_document() {
    let types: Vec<&str> = VOCAB_RS
        .lines()
        .filter_map(|l| l.strip_prefix("pub struct "))
        .filter_map(|rest| rest.split(' ').next())
        .collect();
    let described: Vec<&str> = VOCAB_GROUPS.iter().filter_map(|g| g.source).collect();
    for ty in &types {
        // the document itself is its two tables
        if *ty == "VocabDoc" {
            continue;
        }
        assert!(
            described.contains(ty),
            "`struct {ty}` of doc/vocab.rs has no table in VOCAB_GROUPS"
        );
    }
    for group in VOCAB_GROUPS {
        assert!(group.source.is_some(), "{}", group.heading);
    }
}

/// A vocabulary document that says every key there is.
const EVERY_VOCAB_KEY: &str = r#"
[[modality]]
id = "image"
label = "Images"

[[api]]
id = "acme.chat"
paths = ["/chat"]
capabilities = ["chat"]

[api.decode]
framing = ["sse", "ndjson", "json"]
delta = ["/d"]
final = ["/f"]
error = ["/e"]
tools = "/tools"
calls = ["/calls"]
call_more = ["/more"]

[api.decode.chat]
messages = "/messages"
role = "/role"
content = "/content"
skip_roles = ["system"]
tool_roles = ["tool"]
images = "/images"

[api.decode.chat.parts]
type = "/type"
text = "/text"

[[api.examples]]
label = "Chat with an image"
when = "has(model.modalities.input, 'image')"
curl = "curl http://localhost/chat"
python = "print('chat')"
javascript = "console.log('chat')"

[[api]]
id = "acme.complete"
paths = ["/complete"]

[api.decode]
framing = ["json"]
prompt = "/prompt"

[[api]]
id = "acme.tools"
paths = ["/tools"]

[api.decode]
framing = ["json"]
messages = true

[[model_type]]
id = "vision"
label = "Vision"
help = "Reads pictures as well as text."
order = 30
default = false

[model_type.match]
capabilities = ["vision"]
pipelines = ["image-text-to-text"]
tags = ["multimodal"]
words = ["vl"]
companions = ["mmproj"]

[[model_type]]
id = "chat"
default = true

[[size_class]]
id = "small"
label = "Small (< 4 GB)"
help = "Runs on most machines."
below = "4GiB"

[[size_class]]
id = "large"

[[task]]
id = "pictures"
label = "Read pictures"
help = "Say what is in a picture."
order = 40

[task.match]
types = ["vision"]
input = ["image"]
features = ["sees"]

[[finding]]
id = "too_new"
text = "Made by a newer QuickAI: it needs {needs}, and this is {this}."

[profile]
deny_env = ["NODE_OPTIONS", "PERL5*"]
"#;

#[test]
fn every_key_the_vocabulary_page_lists_is_one_the_schema_accepts() {
    let table: toml::Table = toml::from_str(EVERY_VOCAB_KEY).unwrap();
    let typed =
        read_body::<VocabDoc>(&table).unwrap_or_else(|e| panic!("{}: {}", e.path, e.message));
    assert!(
        typed.unknown.is_empty(),
        "keys the schema does not know: {:?}",
        typed.unknown
    );
    for group in VOCAB_GROUPS {
        for attribute in group.attributes {
            // a key is said as `key = ...` or, for a table, as a header ending in `.key]`
            let (as_value, as_table) = (
                format!("{} =", attribute.name),
                format!(".{}]", attribute.name),
            );
            assert!(
                EVERY_VOCAB_KEY.contains(&as_value) || EVERY_VOCAB_KEY.contains(&as_table),
                "`{}` of `{}` is not exercised by the document above",
                attribute.name,
                group.heading
            );
        }
    }
    // and what a key that is not on the page does
    let table: toml::Table = toml::from_str("[[api]]\nid = \"x\"\npahts = []\n").unwrap();
    let typed = read_body::<VocabDoc>(&table).unwrap();
    assert_eq!(typed.unknown.len(), 1, "{:?}", typed.unknown);
}

/// A catalog document that says every key there is.
const EVERY_CATALOG_KEY: &str = r#"
title = "Chat"
verified = "2026-10-07"

[[model]]
id = "alpha-4b"
name = "Alpha 4B"
by = "Acme"
type = "chat"
note = "A small chat model."
tagline = "Small, and it thinks."
license = "Apache-2.0"
params = "4B"
context = 131072
input = ["text", "image"]
features = ["thinking", "tools"]
tasks = ["reason"]
start = true
bundled = false
hidden = false

[model.run.llamacpp]
repo = "acme/Alpha-4B-GGUF"
rev = "0123456789abcdef0123456789abcdef01234567"
mode = "embedding"
place = "checkpoints"
files = [ { file = "Alpha-4B-Q4_K_M.gguf", size = 2500000000, sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", label = "Q4_K_M", best = true, store_as = "alpha-org-Alpha-4B-Q4_K_M.gguf" } ]

[model.run.llamacpp.companions]
mmproj = { file = "mmproj-Alpha-4B-F16.gguf", size = 800000000, sha256 = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc" }

[model.run.ollama]
ref = "alpha:4b"
size = 3300000000

[model.sampling]
source = "https://huggingface.co/acme/Alpha-4B"
thinking = { temperature = 1.0, top_p = 0.95, top_k = 20, min_p = 0.0, presence_penalty = 1.5, repeat_penalty = 1.0 }
answering = { temperature = 0.7, top_p = 0.8 }
"#;

#[test]
fn every_key_the_catalog_page_lists_is_one_the_schema_accepts() {
    let table: toml::Table = toml::from_str(EVERY_CATALOG_KEY).unwrap();
    let typed =
        read_body::<CatalogDoc>(&table).unwrap_or_else(|e| panic!("{}: {}", e.path, e.message));
    assert!(
        typed.unknown.is_empty(),
        "keys the schema does not know: {:?}",
        typed.unknown
    );
    for group in CATALOG_GROUPS {
        for attribute in group.attributes {
            // a key is said as `key = ...`, as a header ending in `.key]`, as the header `[[key]]` of a list, or inside a header (`[model.run.x]`)
            let (as_value, as_table, as_list, as_inner) = (
                format!("{} =", attribute.name),
                format!(".{}]", attribute.name),
                format!("[[{}]]", attribute.name),
                format!(".{}.", attribute.name),
            );
            assert!(
                EVERY_CATALOG_KEY.contains(&as_value)
                    || EVERY_CATALOG_KEY.contains(&as_table)
                    || EVERY_CATALOG_KEY.contains(&as_list)
                    || EVERY_CATALOG_KEY.contains(&as_inner),
                "`{}` of `{}` is not exercised by the document above",
                attribute.name,
                group.heading
            );
        }
    }
    // and a key that is not on the page is reported, not read
    let table: toml::Table = toml::from_str("[[model]]\nid = \"x\"\nfeatures_ = []\n").unwrap();
    let typed = read_body::<CatalogDoc>(&table).unwrap();
    assert_eq!(typed.unknown.len(), 1, "{:?}", typed.unknown);
}

#[test]
fn the_catalog_page_has_a_table_for_every_type_of_the_document() {
    let types: Vec<&str> = CATALOG_RS
        .lines()
        .filter_map(|l| l.strip_prefix("pub struct "))
        .filter_map(|rest| rest.split(' ').next())
        .collect();
    let described: Vec<&str> = CATALOG_GROUPS.iter().filter_map(|g| g.source).collect();
    for ty in &types {
        assert!(
            described.contains(ty),
            "`struct {ty}` of doc/catalog.rs has no table in CATALOG_GROUPS"
        );
    }
}

fn snake(camel: &str) -> String {
    let mut out = String::new();
    for (i, c) in camel.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

#[test]
fn every_field_type_is_listed_once() {
    let start = ENGINE_RS
        .lines()
        .position(|l| l.starts_with("pub enum FieldType {"))
        .expect("pub enum FieldType");
    let mut actual: Vec<String> = ENGINE_RS
        .lines()
        .skip(start + 1)
        .take_while(|l| *l != "}")
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with('#'))
        .map(|l| snake(l.trim_end_matches(',')))
        .collect();
    let mut listed: Vec<String> = TYPES.iter().map(|(ty, _, _)| type_name(*ty)).collect();
    actual.sort();
    listed.sort();
    assert_eq!(listed, actual, "FieldType and the TYPES table disagree");
    let mut unique = listed.clone();
    unique.dedup();
    assert_eq!(unique.len(), listed.len(), "a type is listed twice");
}

#[test]
fn the_keys_of_the_variant_shapes_are_ones_the_schema_accepts() {
    let keywords = r#"
[engine]
name = "x"
[locate]
strategies = [ { use = "setting", field = "f" }, { use = "next_to_exe", file = "f" }, { use = "dev_tree", path = "p" }, { use = "installed", root = "${data}/x", pick = "newest", binary = { linux = "bin/x", windows = "x.exe" } }, { use = "path_search", name = "x" }, { use = "known_paths", linux = ["/usr/bin/x"], macos = ["/opt/x"], windows = ["%LOCALAPPDATA%\\x.exe"] } ]
[runtime]
version = { exec = ["${binary}", "--version"], regex = 'version is (\S+)', as = "version" }
[acquire]
root = "${data}/x"
filter_hint = "h"
feed = { use = "github_release", repo = "a/b", per_page = 10, show = 5, prereleases = true, api = "https://api.example.com", digest = true, archive = "https://mirror.example.com" }
assets = { by = "keywords", ext = [".zip"], exclude = ["x"], os = { linux = ["l"] }, arch = { x86_64 = ["x"] }, label = "${tag}" }
install = { use = "archive", binary = { name = "x", search_depth = 4, script = true }, chmod = true, verify = "digest", smoke = ["${binary}", "--version"], skip = [ { when = "gpu.known", glob = "lib/cuda_*" } ], then = [ { id = "engine", label = "The engine", exec = ["${binary}", "update"], progress = { percent = "/percent", message = "/message", error = "/error/message" }, timeout = "600s", unset = ["X_NO_ACQUIRE"] } ] }
backends = [ { match = "a", label = "A", needs_gpu = "amd" } ]
"#;
    let names = r#"
[engine]
name = "x"
[acquire]
assets = { by = "names", rules = [ { when = "os == 'linux'", name = "n" } ], label = "${tag}" }
"#;
    let python = r#"
[engine]
name = "x"
[acquire]
root = "${data}/x"
feed = { use = "github_release", repo = "a/b" }
assets = { by = "source", label = "${tag}" }
install = { use = "python_app", binary = { name = "x" }, entry = "main.py", python = { versions = ["3.13", "3.12"] }, verify = "digest", smoke = ["${binary}", "--quick-test-for-ci"], smoke_timeout = "300s", space = "30GiB", pip = [ { id = "torch", label = "PyTorch", when = "has(gpu.vendors, 'amd')", packages = ["torch"], requirements = "requirements.txt", index = "https://download.example.com/whl/rocm", weight = 10 }, { id = "manager", label = "Manager", option = "manager", requirements = "manager_requirements.txt" } ], options = [ { id = "manager", label = "Install the Manager", badge = "highly recommended", help = "What it is.", default = true, launch_args = ["--enable-manager-legacy-ui"] } ], nodes = [ { id = "gguf", label = "GGUF", when = "true", url = "https://example.com/a.tar.gz", sha256 = "sha256:0000000000000000000000000000000000000000000000000000000000000000", into = "custom_nodes/gguf", requirements = "requirements.txt", license = "MIT" } ] }
"#;
    let wheel = r#"
[engine]
name = "x"
companion_of = "y"
[launch.spawn]
program = "x"
cwd = "${data}/x/data"
[acquire]
root = "${data}/x"
feed = { use = "pypi", package = "x-app", show = 5, prereleases = false, api = "https://pypi.example.com" }
assets = { by = "wheel", label = "${tag}" }
install = { use = "python_app", binary = { name = "x" }, console_script = "x-app", python = { versions = ["3.12"] }, verify = "digest", smoke = ["${binary}", "--help"], pip = [ { id = "app", label = "the application", wheel = true, weight = 4 } ] }
"#;
    let lookups = r#"
[engine]
name = "x"
[models]
lookup = [
  { id = "library", use = "ollama_library", site = "https://ollama.example", bytes_per_parameter = 0.6, show_variants = 16, types = ["chat"] },
  { id = "hub", use = "huggingface_gguf", site = "https://hub.example", popular = 30, keyword = 20, similar = 20, pipelines = ["text-to-video"], words = ["encoder"], prefer = ["Q4_K_M"], skip = ["*-of-*"], show_variants = 4, types = ["chat", "vision"], alone = ["mmproj"], names = ["qwen"], sets = true },
  { id = "scope", use = "modelscope_gguf", site = "https://scope.example", mirror = "scope" },
]
acquire = { use = "file", dir = "${data}/x", place = "p", places = ["q"] }
bundle = [ { id = "vision", label = "with projector", help = "h", parts = [ { kind = "mmproj", label = "projector", match = ["mmproj*.gguf"], prefer = ["F16"] } ] } ]
mode = [ { id = "embedding", label = "embedding server", help = "h", arg = ["--embeddings"] } ]
[components.mmproj]
order = 80
bind = { arg = ["--mmproj", "${component.path}"] }
"#;
    let prerequisites = r#"
[engine]
name = "x"
[[prerequisite]]
id = "c_compiler"
label = "a C compiler"
when = "os == 'linux'"
check = { use = "program", any_of = ["gcc", "clang"], env = "CC" }
fix = { apt = ["build-essential"], dnf = ["gcc"], zypper = ["gcc"], pacman = ["base-devel"], apk = ["build-base"] }
hint = "Install gcc or clang."
[[prerequisite]]
id = "python_headers"
label = "the headers of Python"
check = { use = "python_header", file = "Python.h" }
[[prerequisite]]
id = "python_venv"
label = "the venv module"
check = { use = "python_module", module = "ensurepip" }
[[prerequisite]]
id = "nvidia_driver"
label = "an NVIDIA driver"
check = { use = "nvidia_driver", at_least = "580" }
[[prerequisite]]
id = "triton"
label = "a kernel of Triton"
check = { use = "python_script", asset = "x/selftest.py", timeout = "180s" }
"#;
    for text in [keywords, names, python, wheel, lookups, prerequisites] {
        let table: toml::Table = toml::from_str(text).unwrap();
        let typed =
            read_body::<EngineDoc>(&table).unwrap_or_else(|e| panic!("{}: {}", e.path, e.message));
        assert!(
            typed.unknown.is_empty(),
            "keys the schema does not know: {:?}",
            typed.unknown
        );
    }
    // and the page documents every one of them
    for group in GROUPS.iter().filter(|g| g.source.is_none()) {
        for attribute in group.attributes {
            let key = format!("{} =", attribute.name);
            assert!(
                keywords.contains(&key)
                    || names.contains(&key)
                    || python.contains(&key)
                    || wheel.contains(&key)
                    || lookups.contains(&key)
                    || prerequisites.contains(&key),
                "`{}` of `{}` is not exercised by the variant document above",
                attribute.name,
                group.heading
            );
        }
    }
}

/// A configuration that says every key there is.
const EVERY_PROFILE_KEY: &str = r#"
name = "Vision chat"
engine = "ollama"

[meta]
note = "Qwen3-VL 8B on Ollama."
made_with = "QuickAI 0.1.0"
made_on = { os = "linux", arch = "x86_64", gpu = ["amd"], memory_gb = 32 }
added = "huggingface:acme/Alpha-4B-GGUF"
fit = { card_gb = 26.6, memory_gb = 16.8, context = 131072 }

[runtime]
build = "v0.40.0"
version = "0.40.0"

[runtime.openwebui]
build = "0.11.4"
version = "0.11.4"

[[model]]
role = "chat"
name = "Qwen3-VL 8B"
catalog = "qwen3-vl-8b"
file = "Qwen3-VL-8B-Q4_K_M.gguf"
size = 6140000000
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"
from = "huggingface:acme/Tiny-GGUF"

[[model]]
role = "vae"
file = "x_vae.safetensors"
from = "huggingface:acme/Tiny-Repackaged"
path = "split_files/vae/x_vae.safetensors"
revision = "main"
into = "vae"

[[model]]
file = "y.safetensors"
url = "https://example.org/files/y.safetensors"

[[needs]]
token = "huggingface"
setting = "x.y"
env = "WEBUI_SECRET_KEY"
system = "c_compiler"
for = "openwebui"
secret = true
why = "The repository is behind a login."

[values.ollama]
ctx_size = 16384

[app]
traffic_proxy = false
"#;

#[test]
fn every_key_the_configuration_page_lists_is_one_the_schema_accepts() {
    let table: toml::Table = toml::from_str(EVERY_PROFILE_KEY).unwrap();
    let typed =
        read_body::<ProfileDoc>(&table).unwrap_or_else(|e| panic!("{}: {}", e.path, e.message));
    assert!(
        typed.unknown.is_empty(),
        "keys the schema does not know: {:?}",
        typed.unknown
    );
    for group in PROFILE_GROUPS {
        for attribute in group.attributes {
            let (as_value, as_table) = (
                format!("{} =", attribute.name),
                format!("[{}]", attribute.name),
            );
            let as_values = attribute.name == "values" && EVERY_PROFILE_KEY.contains("[values.");
            let as_model = attribute.name == "model" && EVERY_PROFILE_KEY.contains("[[model]]");
            assert!(
                EVERY_PROFILE_KEY.contains(&as_value)
                    || EVERY_PROFILE_KEY.contains(&as_table)
                    || as_values
                    || as_model,
                "`{}` of `{}` is not exercised by the document above",
                attribute.name,
                group.heading
            );
        }
    }
    let table: toml::Table = toml::from_str("engine = \"x\"\nenjine = 1\n").unwrap();
    let typed = read_body::<ProfileDoc>(&table).unwrap();
    assert_eq!(typed.unknown.len(), 1, "{:?}", typed.unknown);
}

#[test]
fn the_configuration_page_has_a_table_for_every_type_of_the_document() {
    let types: Vec<&str> = PROFILE_RS
        .lines()
        .filter_map(|l| l.strip_prefix("pub struct "))
        .filter_map(|rest| rest.split(' ').next())
        .collect();
    let described: Vec<&str> = PROFILE_GROUPS.iter().filter_map(|g| g.source).collect();
    for ty in &types {
        assert!(
            described.contains(ty),
            "`struct {ty}` of doc/profile.rs has no table in PROFILE_GROUPS"
        );
    }
}
