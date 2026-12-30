//! The calls of an engine's `[models]` section, ready to make, and the names of models
//! (docs/phase3-test-plan.md, group M): which request lists what the engine has, which pulls a model
//! by name, which removes one, with the document's templates filled in. Pure like the planner: what
//! is made of a call, and the connection it goes over, are the application's.

use std::time::Duration;

use serde_json::Value as Json;

use crate::decode::Framing;
use crate::expr::template::Template;
use crate::plan::resolve::base_context;
use crate::plan::{HostFacts, Selection};
use crate::registry::engine::{CompiledLookup, CompiledStep};
use crate::registry::Engine;
use crate::stream::ProgressMap;
use crate::value::{map, Value};

/// One request to the engine, with the document's templates filled in.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelCall {
    pub method: String,
    pub path: String,
    pub body: Option<Json>,
    pub timeout: Duration,
    /// How the reply is read: one body, or a stream of events.
    pub framing: Framing,
}

/// The request that lists the models and where each part of one is in the reply.
#[derive(Clone, Debug, PartialEq)]
pub struct ListCall {
    pub call: ModelCall,
    /// The array of models in the reply, as a JSON pointer.
    pub items: String,
    pub id: String,
    pub display: Option<String>,
    pub size_bytes: Option<String>,
    pub digest: Option<String>,
    pub capabilities: Option<String>,
    /// Where the last reply is kept, so a list can be shown while the engine is not running.
    pub cache: Option<String>,
    /// Patterns over a whole name: the models the picker does not show.
    pub hide: Vec<String>,
}

/// The request that pulls a model and where its progress is in the events of the reply.
#[derive(Clone, Debug, PartialEq)]
pub struct PullCall {
    pub call: ModelCall,
    pub progress: ProgressMap,
}

/// Whether the engine's calls about its models need it running (a stopped engine can only show what
/// it listed last time). `false` for an engine with no `[models]`.
pub fn needs_server(engine: &Engine) -> bool {
    engine.models.as_ref().is_some_and(|m| m.needs_server)
}

/// The ways the engine's document says its models are looked up online, in its order. None for an
/// engine whose document says nothing about it.
pub fn lookups(engine: &Engine) -> &[CompiledLookup] {
    engine
        .models
        .as_ref()
        .map(|m| m.lookups.as_slice())
        .unwrap_or(&[])
}

/// The other sites the engine's document names for some of its repositories (`[[models.mirror]]`), in its order.
pub fn mirrors(engine: &Engine) -> &[crate::registry::engine::Mirror] {
    engine
        .models
        .as_ref()
        .map(|m| m.mirrors.as_slice())
        .unwrap_or(&[])
}

/// The mirror the person chose for the repository `repo` of Hugging Face, by the values of the engine's fields
/// (`<engine>.<field>`): the one whose field's value is its id and that has the repository. `None` when the person chose
/// none, or the one chosen does not have it: its files then come from Hugging Face.
pub fn chosen_mirror<'a>(
    engine: &'a Engine,
    values: &std::collections::BTreeMap<String, Value>,
    repo: &str,
) -> Option<&'a crate::registry::engine::Mirror> {
    mirrors(engine).iter().find(|m| {
        values
            .get(&format!("{}.{}", engine.id, m.field))
            .and_then(Value::as_str)
            == Some(m.id.as_str())
            && m.repos.iter().any(|r| r == repo)
    })
}

/// The mirror the person chose, whatever repositories it has: the site their models come from.
pub fn mirror_in_use<'a>(
    engine: &'a Engine,
    values: &std::collections::BTreeMap<String, Value>,
) -> Option<&'a crate::registry::engine::Mirror> {
    mirrors(engine).iter().find(|m| {
        values
            .get(&format!("{}.{}", engine.id, m.field))
            .and_then(Value::as_str)
            == Some(m.id.as_str())
    })
}

/// The look-up that is used now: that of the mirror the person chose, else the first that is of none.
pub fn lookup_in_use<'a>(
    engine: &'a Engine,
    values: &std::collections::BTreeMap<String, Value>,
) -> Option<&'a CompiledLookup> {
    let chosen = mirror_in_use(engine, values).map(|m| m.id.as_str());
    let all = lookups(engine);
    all.iter()
        .find(|l| chosen.is_some() && l.mirror.as_deref() == chosen)
        .or_else(|| all.iter().find(|l| l.mirror.is_none()))
}

/// How the engine's program says whether it runs a build a person found (`[models.check]`).
pub fn check(engine: &Engine) -> Option<&crate::registry::engine::Check> {
    engine.models.as_ref()?.check.as_ref()
}

/// The command that prepares the files of a configuration of the engine's list (`[models.prepare]`, C238 S3c), filled in
/// from the values of its fields (`<engine>.<field>`: the configuration's over the person's) on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct PrepareCommand {
    pub label: String,
    /// The arguments after the engine's executable.
    pub args: Vec<String>,
    /// The same with no mirror chosen: what a preparation is kept by, since the site its files come from makes no other
    /// model of them.
    pub kept_by: Vec<String>,
    /// The variables of the preparation itself; the engine's own environment is the launcher's to add.
    pub env: Vec<(String, String)>,
    pub unset: Vec<String>,
    /// `(variable, site, path)`: set to QuickAI's service for that site, then `path`, while it runs.
    pub hub: Vec<(String, String, String)>,
    /// `(path, text)`: files written before it runs.
    pub write: Vec<(String, String)>,
    pub progress: Option<crate::doc::engine::ThenProgress>,
    pub result: String,
    pub timeout: std::time::Duration,
}

impl PrepareCommand {
    /// What it is given of the person's values: its variables (`NAME=value`), then its arguments. Another value of a
    /// setting is another preparation; the site the files come from (*Download from*, *Search on*) is none.
    pub fn given(&self) -> Vec<String> {
        self.env
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .chain(self.kept_by.iter().cloned())
            .collect()
    }
}

/// A template filled in, when it comes out as something.
fn filled(t: &Template, context: &Value) -> Option<String> {
    t.render_string(context)
        .ok()
        .filter(|text| !text.trim().is_empty() && text != "null")
}

/// The arguments of a preparation, and those of a build of the person's own when every one of them comes out.
fn arguments(
    prepare: &crate::registry::engine::Prepare,
    fill: impl Fn(&Template) -> Option<String>,
) -> Option<Vec<String>> {
    let mut args = prepare.args.iter().map(&fill).collect::<Option<Vec<_>>>()?;
    args.extend(
        prepare
            .own
            .iter()
            .map(&fill)
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default(),
    );
    Some(args)
}

/// The preparation of a configuration's files, filled in; `None` for an engine whose models need none, and for a
/// configuration that does not say which model of the engine's list it is (an argument comes out empty: its file is one
/// the engine runs as it is, such as a run config Strata's setup wrote).
pub fn prepare_command(
    engine: &Engine,
    values: &std::collections::BTreeMap<String, Value>,
    facts: &HostFacts,
) -> Option<PrepareCommand> {
    let prepare = engine.models.as_ref()?.prepare.as_ref()?;
    let mut selection = Selection::new(&engine.id);
    selection.values = values.clone();
    let (_, context) = crate::plan::resolve::resolve_fields(engine, &selection, facts);
    let fill = |t: &Template| filled(t, &context);
    let args = arguments(prepare, fill)?;
    for mirror in mirrors(engine) {
        selection
            .values
            .remove(&format!("{}.{}", engine.id, mirror.field));
    }
    let (_, no_mirror) = crate::plan::resolve::resolve_fields(engine, &selection, facts);
    let kept_by = arguments(prepare, |t| filled(t, &no_mirror))?;
    let env = prepare
        .env
        .iter()
        .map(|(name, t)| Some((name.clone(), fill(t)?)))
        .collect::<Option<Vec<_>>>()?;
    let write = prepare
        .write
        .iter()
        .map(|(path, text)| Some((fill(path)?, text.render_string(&context).ok()?)))
        .collect::<Option<Vec<_>>>()?;
    Some(PrepareCommand {
        label: prepare.label.clone(),
        args,
        kept_by,
        env,
        unset: prepare.unset.clone(),
        hub: prepare.hub.clone(),
        write,
        progress: prepare.progress.clone(),
        result: prepare.result.clone(),
        timeout: prepare.timeout,
    })
}

/// The variables of the engine's `[launch.spawn] env` that have no condition and are filled in from the computer alone
/// (`${data}`), and the folders of its `mkdir`: what a step that runs the engine's program outside a run is given (an
/// install's `then`, a preparation), so that it keeps its things where the engine does.
pub fn spawn_env_alone(engine: &Engine, facts: &HostFacts) -> (Vec<(String, String)>, Vec<String>) {
    let context = base_context(&Selection::default(), facts);
    match &engine.spawn {
        Some(spawn) => (
            spawn
                .env
                .iter()
                .filter(|e| e.when.is_none())
                .filter_map(|e| {
                    let value = e.value.as_ref()?.render_string(&context).ok()?;
                    Some((e.name.clone(), value))
                })
                .collect(),
            spawn
                .mkdir
                .iter()
                .filter_map(|t| t.render_string(&context).ok())
                .collect(),
        ),
        None => (Vec::new(), Vec::new()),
    }
}

/// What the engine's document says is fetched together with a model's weights, in its order. None
/// for an engine whose document says nothing about it.
pub fn bundles(engine: &Engine) -> &[crate::lookup::bundle::Bundle] {
    engine
        .models
        .as_ref()
        .map(|m| m.bundles.as_slice())
        .unwrap_or(&[])
}

/// What a look-up of this engine reads what it found with: the types and size classes of the
/// vocabulary, the engine's bundles and the settings of the look-up itself.
pub fn lookup_rules(
    registry: &crate::registry::Registry,
    engine: &Engine,
    lookup: &CompiledLookup,
) -> crate::lookup::present::OwnedRules {
    crate::lookup::present::OwnedRules {
        types: registry.vocabulary().model_types().to_vec(),
        sizes: registry.vocabulary().size_classes().to_vec(),
        bundles: bundles(engine).to_vec(),
        settings: lookup.kind.read().clone(),
        places: places(engine),
    }
}

/// Where the files of a download are kept for this engine: the folder its weights go in and the
/// folder of each kind of companion, when the engine's document says (`[models.acquire] place`,
/// `[components.<kind>] place`). Empty for an engine that keeps all of them in one folder.
pub fn places(engine: &Engine) -> crate::lookup::present::Places {
    crate::lookup::present::Places {
        weights: engine
            .models
            .as_ref()
            .and_then(|m| m.files.as_ref())
            .and_then(|f| f.place.clone()),
        kinds: engine
            .components
            .iter()
            .filter_map(|c| Some((c.kind.clone(), c.place.clone()?)))
            .collect(),
    }
}

/// The folders of the models folder a file can be put in, for an engine that keeps its files by the
/// folder they are in (ComfyUI): the folder the weights go in, the folder of each kind of companion,
/// and the others the document names (`[models.acquire] places`), each once and in that order. Empty
/// for an engine that keeps all of them in one folder.
pub fn folders(engine: &Engine) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |name: &String| {
        if !out.contains(name) {
            out.push(name.clone());
        }
    };
    let acquire = engine.models.as_ref().and_then(|m| m.files.as_ref());
    if let Some(place) = acquire.and_then(|f| f.place.as_ref()) {
        add(place);
    }
    for place in engine.components.iter().filter_map(|c| c.place.as_ref()) {
        add(place);
    }
    for place in acquire.iter().flat_map(|f| f.places.iter()) {
        add(place);
    }
    out
}

/// The folder a file of this name belongs in, as the engine's document says it: that of the kind of
/// companion a part of one of its bundles finds the name to be (`Wan2.2_VAE.safetensors` is a `vae`, so
/// `vae`), else the folder the weights go in. `None` for an engine that keeps all of its files in one
/// folder. It is a guess from the name, and what a person who says where the file goes is believed over.
pub fn place_for(engine: &Engine, file_name: &str) -> Option<String> {
    let places = places(engine);
    let named = crate::lookup::candidate::RemoteFile::new(file_name, None);
    let kind = bundles(engine)
        .iter()
        .flat_map(|b| b.parts.iter())
        .find(|part| part.is(&named))
        .map(|part| part.kind.as_str());
    match kind {
        Some(kind) => places.kinds.get(kind).cloned().or(places.weights),
        None => places.weights,
    }
}

/// The ways the engine's document says it is started for a kind of model, in its order.
pub fn modes(engine: &Engine) -> &[crate::registry::engine::Mode] {
    engine
        .models
        .as_ref()
        .map(|m| m.modes.as_slice())
        .unwrap_or(&[])
}

/// The models the application recommends that this engine offers, as the entries the look-up panel
/// draws. The files come from the hub the engine's own look-up of Hugging Face names (so that a
/// person who points that at a mirror points these at it too); an engine with no such look-up offers
/// only the models it pulls by name.
pub fn recommended(
    registry: &crate::registry::Registry,
    engine: &Engine,
) -> Vec<crate::lookup::present::Entry> {
    let site = lookups(engine).iter().find_map(|l| match &l.kind {
        crate::registry::engine::LookupKind::HuggingFace { site, .. } => Some(site.as_str()),
        _ => None,
    });
    let mut entries = crate::lookup::catalog::entries(
        registry.catalog(),
        &crate::lookup::catalog::Context {
            engine: &engine.id,
            sizes: registry.vocabulary().size_classes(),
            bundles: bundles(engine),
            site,
        },
    );
    let places = places(engine);
    for entry in &mut entries {
        places.apply(entry);
    }
    entries
}

/// How to fetch the file `file` of the model `id` of the recommended list, from the entries `recommended`
/// made: the offer whose weights are that file, with what the list pairs with them (a bundle's offer, a
/// vision model with its projector, comes before the model alone). It is the one thing a configuration's
/// `catalog` and `file` name, and what the window's *Get* and the headless program both fetch, so that they
/// cannot fetch two different things for the same words. `None`: the list has no such file for this engine.
pub fn catalog_fetch(
    entries: &[crate::lookup::present::Entry],
    id: &str,
    file: &str,
) -> Option<crate::lookup::present::Fetch> {
    use crate::lookup::present::Fetch;
    let key = format!("catalog:{id}");
    entries.iter().filter(|e| e.key == key).find_map(|entry| {
        let mut found: Vec<&crate::lookup::present::Offer> = entry
            .offers
            .iter()
            .filter(|o| match &o.fetch {
                Fetch::Files(d) => d.weights().is_some_and(|w| w.store_as == file),
                Fetch::Reference(_) => false,
            })
            .collect();
        found.sort_by_key(|o| o.bundle.is_none());
        found.first().map(|o| o.fetch.clone())
    })
}

/// A place the engine's models are found, with its path filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSource {
    /// `scan_dir` (a folder the person can write to) or `bundle_dir` (one shipped with the application).
    pub kind: String,
    pub path: String,
    /// The endings of the files that are models, in lower case with the dot (`.gguf`); any when empty.
    pub ext: Vec<String>,
    pub writable: bool,
}

/// The places the engine's models are found, with the document's templates filled in from the values
/// the selection holds. Empty for an engine whose document names none: it keeps its models in the one
/// folder it always has.
pub fn file_sources(engine: &Engine, selection: &Selection, facts: &HostFacts) -> Vec<FileSource> {
    let Some(models) = engine.models.as_ref().filter(|m| !m.sources.is_empty()) else {
        return Vec::new();
    };
    let (_, context) = crate::plan::resolve::resolve_fields(engine, selection, facts);
    models
        .sources
        .iter()
        .filter_map(|source| {
            Some(FileSource {
                kind: source.kind.clone(),
                path: source.path.render(&context).ok()?.to_string(),
                ext: source.ext.clone(),
                writable: source.writable,
            })
        })
        .collect()
}

/// The models folder files are fetched into, for an engine whose document says
/// (`[models.acquire] dir`), with its fields filled in.
pub fn files_dir(engine: &Engine, selection: &Selection, facts: &HostFacts) -> Option<String> {
    let dir = engine.models.as_ref()?.files.as_ref()?.dir.as_ref()?;
    let (_, context) = crate::plan::resolve::resolve_fields(engine, selection, facts);
    dir.render(&context).ok().map(|v| v.to_string())
}

fn render(step: &CompiledStep, context: &Value) -> Result<ModelCall, String> {
    let path = step.path.render(context).map_err(|e| e.message)?;
    let body = step
        .body
        .as_ref()
        .map(|b| b.render(context))
        .transpose()
        .map_err(|e| e.to_string())?;
    Ok(ModelCall {
        method: step.method.clone(),
        path: path.to_string(),
        body,
        timeout: step.timeout,
        framing: step.stream,
    })
}

/// What the call is about, for the templates that name `${ref}`.
fn about(reference: &str) -> Value {
    map([("ref", Value::Str(reference.to_string()))])
}

/// The call that lists the engine's models. `None` when its document says nothing about it.
pub fn list_call(engine: &Engine, facts: &HostFacts) -> Option<Result<ListCall, String>> {
    let list = engine.models.as_ref()?.list.as_ref()?;
    let context = base_context(&Selection::default(), facts);
    Some((|| {
        let cache = list
            .cache
            .as_ref()
            .map(|t| t.render(&context).map(|v| v.to_string()))
            .transpose()
            .map_err(|e| e.message)?;
        Ok(ListCall {
            call: render(&list.call, &context)?,
            items: list.items.clone(),
            id: list.id.clone(),
            display: list.display.clone(),
            size_bytes: list.size_bytes.clone(),
            digest: list.digest.clone(),
            capabilities: list.capabilities.clone(),
            cache,
            hide: list.hide.clone(),
        })
    })())
}

/// The request that says what the engine has loaded, and where the parts of one are in the reply (`[models] loaded`,
/// C213): how much of each model is on the graphics cards, for an engine that places a model itself.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedCall {
    pub call: ModelCall,
    pub items: String,
    pub id: String,
    pub size_bytes: String,
    pub on_cards: String,
    pub context: Option<String>,
}

/// The call that asks what is loaded. `None` when the document says nothing about it.
pub fn loaded_call(engine: &Engine, facts: &HostFacts) -> Option<Result<LoadedCall, String>> {
    let loaded = engine.models.as_ref()?.loaded.as_ref()?;
    let context = base_context(&Selection::default(), facts);
    Some(render(&loaded.call, &context).map(|call| LoadedCall {
        call,
        items: loaded.items.clone(),
        id: loaded.id.clone(),
        size_bytes: loaded.size_bytes.clone(),
        on_cards: loaded.on_cards.clone(),
        context: loaded.context.clone(),
    }))
}

/// The call that pulls `reference`. `None` when the document says nothing about pulling.
pub fn pull_call(engine: &Engine, reference: &str) -> Option<Result<PullCall, String>> {
    let pull = engine.models.as_ref()?.pull.as_ref()?;
    Some(render(&pull.call, &about(reference)).map(|call| {
        let usual = ProgressMap::ollama_pull();
        let progress = match &pull.progress {
            Some(p) => ProgressMap {
                key: p.key.clone(),
                completed: p.completed.clone(),
                total: p.total.clone(),
                status: p.status.clone(),
                error: p.error.clone().unwrap_or(usual.error),
                done_status: p.done.clone().unwrap_or(usual.done_status),
            },
            None => usual,
        };
        PullCall { call, progress }
    }))
}

/// The call that removes `reference`. `None` when the document says nothing about removing.
pub fn remove_call(engine: &Engine, reference: &str) -> Option<Result<ModelCall, String>> {
    let remove = engine.models.as_ref()?.remove.as_ref()?;
    Some(render(remove, &about(reference)))
}

/// The name a model is listed under: the namespace every library model has (`library/`) and the tag
/// every model has (`latest`) are the same whether they are written or not, so `qwen3`,
/// `library/qwen3` and `qwen3:latest` are one model. A colon before the last slash belongs to a
/// host's port (`localhost:5000/team/m`), not to a tag.
pub fn canonical_name(name: &str) -> String {
    let name = name.trim();
    let (path, tag) = match name.rsplit_once(':') {
        Some((path, tag)) if !tag.contains('/') && !tag.is_empty() => (path, tag),
        _ => (name.trim_end_matches(':'), "latest"),
    };
    let path = path.strip_prefix("library/").unwrap_or(path);
    format!("{path}:{tag}")
}

/// Whether two names are the same model.
pub fn same_model(a: &str, b: &str) -> bool {
    canonical_name(a) == canonical_name(b)
}

/// Where in `listed` the model called `name` is, whichever way either is written.
pub fn find_listed<'a>(listed: impl IntoIterator<Item = &'a str>, name: &str) -> Option<usize> {
    listed.into_iter().position(|l| same_model(l, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_model_is_the_same_with_or_without_its_namespace_and_its_default_tag() {
        for (a, b) in [
            ("qwen3", "qwen3:latest"),
            ("library/qwen3", "qwen3"),
            ("library/qwen3:latest", "qwen3:latest"),
            ("  qwen3 ", "qwen3:latest"),
            (
                "hf.co/Qwen/Qwen3-4B-GGUF",
                "hf.co/Qwen/Qwen3-4B-GGUF:latest",
            ),
            ("localhost:5000/team/m", "localhost:5000/team/m:latest"),
        ] {
            assert!(same_model(a, b), "{a} and {b}");
            assert_eq!(canonical_name(a), canonical_name(b), "{a} and {b}");
        }
    }

    #[test]
    fn a_different_tag_or_name_is_a_different_model() {
        for (a, b) in [
            ("qwen3", "qwen3:4b"),
            ("qwen3:4b", "qwen3:8b"),
            ("qwen3", "qwen2"),
            ("Qwen3", "qwen3"),
            ("hf.co/a/b:Q4_K_M", "hf.co/a/b:Q8_0"),
            ("a/qwen3", "qwen3"),
            ("localhost:5000/m", "localhost:5001/m"),
        ] {
            assert!(!same_model(a, b), "{a} and {b}");
        }
    }

    #[test]
    fn a_name_is_found_among_the_listed_ones_by_what_it_means() {
        let listed = ["bonsai-q1:latest", "qwen3:4b"];
        assert_eq!(find_listed(listed, "bonsai-q1"), Some(0));
        assert_eq!(find_listed(listed, "library/qwen3:4b"), Some(1));
        assert_eq!(find_listed(listed, "qwen3"), None);
        assert_eq!(find_listed([], "qwen3"), None);
    }
}
