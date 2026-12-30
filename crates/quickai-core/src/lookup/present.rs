//! From what a look-up found to what the window shows: the type of a model, the buttons that fetch
//! it and the bundles it can be fetched in (docs/lookup-and-bundles.md, sections 1 to 3). Pure: the
//! same candidate and rules always give the same entry.

use super::bundle::{self, Bundle, Part};
use super::candidate::{Candidate, Origin, RemoteFile};
use super::quant;
use super::site::Api;
use super::size::{format_bytes, parse_parameters};
use super::types::{classify, size_class, Facts, SizeClassDef, TypeDef};

/// How a look-up reads what it found, from its document (`[[models.lookup]]`).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The quantizations to offer first, best first (`Q4_K_M`).
    pub prefer: Vec<String>,
    /// A file whose name or path one of these patterns matches (`*-of-*`, as for a bundle's `match`) is
    /// not weights: shards, draft models, importance matrices.
    pub skip: Vec<String>,
    /// The most buttons a model gets in a row.
    pub show_variants: usize,
    /// Bytes per parameter of what a name pulls, to say how big a size tag is when the library does not.
    pub bytes_per_parameter: f64,
    /// The types this engine runs, by id; a model of another type is shown as `other`. Empty: all.
    pub types: Vec<String>,
    /// The kinds of companion file (a bundle's parts: `vae`, `text_encoder`) that are also offered by
    /// themselves, each file of the kind a button of its own in a row of its own, and kept in the folder
    /// of its kind. For an engine whose files are used by name from a workflow, where a VAE or a text
    /// encoder is as much a thing to fetch as the model that uses it. Empty: a companion is fetched
    /// only with the weights it goes with.
    pub alone: Vec<String>,
    /// A model in parts (`x-00001-of-00003.gguf` and the rest) is offered as one, all its parts in one download; without
    /// it `skip` leaves the parts out.
    pub sets: bool,
    /// The models the engine runs, for an engine that runs only a few: a repository is shown when its name, or a model it
    /// says it was made from, has one of these in it (`qwen3.6-35b`). Empty: every repository.
    pub names: Vec<String>,
    /// Repositories of which only these files are offered, by their paths: those an engine's own list of models has, of
    /// a model it runs in no other build. Filled in by the application from that list, never by a document.
    pub only: std::collections::BTreeMap<String, Vec<String>>,
}

/// A name as `Settings::names` compares it: lower case, with one `-` for everything that is neither a letter, a digit
/// nor a `.`.
fn plain_name(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out
}

impl Settings {
    /// Whether the repository `id` with these tags is one of a model the engine runs.
    pub fn runs(&self, id: &str, tags: &[String]) -> bool {
        self.names.is_empty() || self.only.contains_key(id) || self.named(id, tags)
    }

    /// Whether the name of `id`, or of a model its tags say it was made from, has one of `names`.
    pub fn named(&self, id: &str, tags: &[String]) -> bool {
        let last = |text: &str| plain_name(text.rsplit(['/', ':']).next().unwrap_or(text));
        let has = |name: String| self.names.iter().any(|n| name.contains(&plain_name(n)));
        has(last(id))
            || tags
                .iter()
                .filter(|t| t.starts_with("base_model:"))
                .any(|t| has(last(t)))
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            prefer: Vec::new(),
            skip: Vec::new(),
            show_variants: 4,
            bytes_per_parameter: 0.6,
            types: Vec::new(),
            alone: Vec::new(),
            sets: false,
            names: Vec::new(),
            only: Default::default(),
        }
    }
}

/// What the entries are made with.
#[derive(Clone, Copy, Debug)]
pub struct Rules<'a> {
    pub types: &'a [TypeDef],
    pub sizes: &'a [SizeClassDef],
    pub bundles: &'a [Bundle],
    pub settings: &'a Settings,
}

/// What the entries are made with, owned: a look-up that runs on a thread of its own takes it along.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedRules {
    pub types: Vec<TypeDef>,
    pub sizes: Vec<SizeClassDef>,
    pub bundles: Vec<Bundle>,
    pub settings: Settings,
    /// Where the files of what is found are kept, for an engine that finds files by their folder.
    pub places: Places,
}

/// Where the files of a download are kept, for an engine that finds them by the folder they are in
/// (ComfyUI: the weights of a diffusion model in `diffusion_models`, its text encoder in
/// `text_encoders`) and not by an argument. Folders of the models folder, each one plain name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// The folder the weights go in, unless the model says another.
    pub weights: Option<String>,
    /// The folder each kind of companion goes in.
    pub kinds: std::collections::BTreeMap<String, String>,
}

impl Places {
    /// Gives every piece that has no folder of its own the folder its kind has here, and has a button
    /// that fetches into folders say which.
    pub fn apply(&self, entry: &mut Entry) {
        for offer in &mut entry.offers {
            let Fetch::Files(download) = &mut offer.fetch else {
                continue;
            };
            for piece in &mut download.files {
                if piece.place.is_none() {
                    piece.place = match &piece.kind {
                        None => self.weights.clone(),
                        Some(kind) => self.kinds.get(kind).cloned(),
                    };
                }
            }
            let mut folders: Vec<String> = Vec::new();
            for place in download.files.iter().filter_map(|p| p.place.as_ref()) {
                if !folders.contains(place) {
                    folders.push(place.clone());
                }
            }
            if !folders.is_empty() {
                offer.hover = format!("{} {}", sentence_end(&offer.hover), kept_in(&folders));
            }
        }
    }
}

/// `text` as a sentence that ends with a full stop.
fn sentence_end(text: &str) -> String {
    let text = text.trim_end();
    if text.ends_with('.') {
        text.to_string()
    } else {
        format!("{text}.")
    }
}

/// "It is kept in the vae folder.", "It is kept in the diffusion_models, text_encoders and vae folders."
fn kept_in(folders: &[String]) -> String {
    match folders {
        [one] => format!("It is kept in the {one} folder."),
        [rest @ .., last] => format!("It is kept in the {} and {last} folders.", rest.join(", ")),
        [] => String::new(),
    }
}

impl OwnedRules {
    pub fn rules(&self) -> Rules<'_> {
        Rules {
            types: &self.types,
            sizes: &self.sizes,
            bundles: &self.bundles,
            settings: &self.settings,
        }
    }

    /// The entry of a candidate.
    pub fn present(&self, candidate: &Candidate) -> Entry {
        let mut entry = present(candidate, &self.rules());
        self.places.apply(&mut entry);
        entry
    }
}

/// One result, as the window shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub name: String,
    pub description: String,
    pub downloads: Option<u64>,
    pub likes: Option<u64>,
    /// Words the card shows beside the name: what an Ollama card says the model can do, the pipeline
    /// of a repository.
    pub tags: Vec<String>,
    /// The id of its type; `None` when there are no types.
    pub model_type: Option<String>,
    /// Every way to fetch it: the plain ones, then each bundle's.
    pub offers: Vec<Offer>,
    /// What a curated list knows of it (its maker, its licence, what it reads); a look-up knows none
    /// of that.
    pub card: Option<Box<Card>>,
}

/// What the recommended list says of a model besides what a look-up says (docs/catalog.md).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub by: String,
    pub license: String,
    pub params: String,
    /// The tokens of context it was made for.
    pub context: Option<u64>,
    /// What it reads, as modality ids (`text`, `image`, `audio`).
    pub input: Vec<String>,
    /// What else is worth knowing, as short words.
    pub features: Vec<String>,
    /// What it is in a few words; empty when the list says none.
    pub tagline: String,
    /// Ids of the tasks it does (`chat`, `code`): what the list's first page asks a person for.
    pub tasks: Vec<String>,
    /// It is one of the models "Start here" shows.
    pub start: bool,
    /// The packages ship it.
    pub bundled: bool,
}

/// One button.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// The bundle it belongs to; `None` is the model alone.
    pub bundle: Option<String>,
    /// The words of the button: `Q4_K_M · 2.4 GB`, `4b · ~2.4 GB`, `latest`.
    pub label: String,
    /// What it will do, said in full.
    pub hover: String,
    /// What it fetches, in bytes, when that is known or can be told.
    pub bytes: Option<u64>,
    /// The size is a guess (a count of parameters times a typical weight).
    pub estimated: bool,
    /// The id of its size class.
    pub class: Option<String>,
    /// The one the look-up would pick for someone who does not know.
    pub recommended: bool,
    pub fetch: Fetch,
}

impl Offer {
    /// The file this button fetches when it is a file of a kind of component and nothing else (a VAE, a
    /// text encoder: a button of a row of its own), and not the weights or a bundle.
    pub fn only(&self) -> Option<&Piece> {
        match &self.fetch {
            Fetch::Files(download) if download.bundle.is_none() && download.files.len() == 1 => {
                download.files.first().filter(|piece| piece.kind.is_some())
            }
            _ => None,
        }
    }
}

/// What a button does.
#[derive(Clone, Debug, PartialEq)]
pub enum Fetch {
    /// The engine pulls it by name (`qwen3:4b`).
    Reference(String),
    /// QuickAI downloads files.
    Files(Download),
}

/// Files to fetch: the weights first, then the parts of a bundle. Written as JSON, it is what the window sends
/// another computer to fetch there (`quickai-headless get`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Download {
    pub files: Vec<Piece>,
    /// The bundle they are, or `None` for the weights alone.
    #[serde(default)]
    pub bundle: Option<String>,
    /// Where they come from, for the record that pairs them: `huggingface:owner/repo`.
    #[serde(default)]
    pub source: String,
    /// The engine's `[[models.mode]]` the model is started in (`embedding`), which the record beside
    /// the weights remembers.
    #[serde(default)]
    pub mode: Option<String>,
}

/// One file of a download.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Piece {
    /// The kind of component it is; `None` is the weights.
    #[serde(default)]
    pub kind: Option<String>,
    /// What the window calls it: `model`, or the part's own word (`projector`).
    pub label: String,
    pub url: String,
    /// The name it is kept under in the models folder.
    pub store_as: String,
    /// The name it has in the repository.
    pub name: String,
    #[serde(default)]
    pub size: Option<u64>,
    /// What the bytes that arrive must hash to (lower case hexadecimal), when the source says.
    #[serde(default)]
    pub sha256: Option<String>,
    /// The folder of the models folder it is kept in, for an engine that finds its files by the folder
    /// they are in; `None` is the models folder itself.
    #[serde(default)]
    pub place: Option<String>,
}

impl Download {
    /// The bytes of all the files, when every one is known.
    pub fn total(&self) -> Option<u64> {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The weights.
    pub fn weights(&self) -> Option<&Piece> {
        self.files.iter().find(|f| f.kind.is_none())
    }

    /// The file the download is named after: the weights, or, for a download of one companion file by
    /// itself (a VAE), that file.
    pub fn primary(&self) -> Option<&Piece> {
        self.weights().or_else(|| self.files.first())
    }
}

/// Whether `text` can name a folder of the models folder: one plain name of letters, digits, `_`, `-` and `.`, that
/// neither starts nor ends with `.`, so that nothing climbs out of the models folder or goes into a folder inside
/// another, and Windows keeps the name as it is. Capitals and dots are for the folders of an engine of its own layout
/// (Strata's `qwen36-UD-Q4_K_XL`, `ornith-1.5-35b-a3b-Q4_K_M`, C238).
pub fn is_place(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && !text.starts_with('.')
        && !text.ends_with('.')
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
}

/// Whether `text` can name where a file of a configuration goes in the models folder: a folder of it (`is_place`), or one
/// at most two folders further in, the names separated by `/`. Strata keeps the packs of some makers as their repository
/// lays them out (`Maximilian228--Qwen3.8-Flash-Next-NVFP4-GPTQ-Strata/pack`, C238). Each name is a plain one, so nothing
/// climbs out of the models folder.
pub fn is_place_path(text: &str) -> bool {
    let names: Vec<&str> = text.split('/').collect();
    names.len() <= 3 && names.iter().all(|name| is_place(name))
}

/// A name safe to keep a file under in a folder: letters, digits, `.`, `-` and `_`, no leading dot.
pub fn safe_file_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let cleaned = cleaned.trim_start_matches('.').to_string();
    if cleaned.is_empty() {
        "download.gguf".to_string()
    } else {
        cleaned
    }
}

/// The name a companion is kept under: its repository first, because the same file name
/// (`mmproj-F16.gguf`) is in nearly every repository and is the projector of a different model.
pub fn companion_file_name(repo: &str, name: &str) -> String {
    safe_file_name(&format!(
        "{}--{}",
        repo.replace('/', "--"),
        safe_file_name(name)
    ))
}

/// Makes the entry of a candidate.
pub fn present(candidate: &Candidate, rules: &Rules<'_>) -> Entry {
    let (offers, companions, tags) = match &candidate.origin {
        Origin::Library { name, sizes } => (
            library_offers(name, sizes, rules),
            Vec::new(),
            candidate.capabilities.clone(),
        ),
        Origin::Hub {
            api,
            site,
            repo,
            revision,
            files,
        } => {
            let (offers, kinds) = hub_offers(*api, site, repo, revision, files, rules);
            (offers, kinds, candidate.pipeline.iter().cloned().collect())
        }
    };
    let facts = Facts {
        capabilities: &candidate.capabilities,
        pipeline: candidate.pipeline.as_deref(),
        tags: &candidate.tags,
        name: &candidate.name,
        companions: &companions,
    };
    let mut model_type = classify(rules.types, &facts).map(|t| t.id.clone());
    if let Some(found) = &model_type {
        let runs = rules.settings.types.is_empty() || rules.settings.types.contains(found);
        if !runs && rules.types.iter().any(|t| t.id == "other") {
            model_type = Some("other".to_string());
        }
    }
    Entry {
        key: candidate.key.clone(),
        name: candidate.name.clone(),
        description: candidate.description.clone(),
        downloads: candidate.downloads,
        likes: candidate.likes,
        tags,
        model_type,
        offers,
        card: None,
    }
}

pub(crate) fn class_of(sizes: &[SizeClassDef], bytes: Option<u64>) -> Option<String> {
    bytes
        .and_then(|b| size_class(sizes, b))
        .map(|c| c.id.clone())
}

fn library_offers(name: &str, sizes: &[String], rules: &Rules<'_>) -> Vec<Offer> {
    let settings = rules.settings;
    if sizes.is_empty() {
        return vec![Offer {
            bundle: None,
            label: "latest".to_string(),
            hover: format!("Pull {name} (the default size)"),
            bytes: None,
            estimated: false,
            class: None,
            recommended: false,
            fetch: Fetch::Reference(name.to_string()),
        }];
    }
    let mut offers: Vec<Offer> = sizes
        .iter()
        .map(|size| {
            let bytes = parse_parameters(size)
                .map(|parameters| (parameters * settings.bytes_per_parameter).round() as u64);
            let reference = format!("{name}:{size}");
            let (label, hover) = match bytes {
                Some(b) => (
                    format!("{size} · ~{}", format_bytes(b)),
                    format!(
                        "Pull {reference} (about {} at the size it is usually pulled in; the exact size is known once it is pulled)",
                        format_bytes(b)
                    ),
                ),
                None => (size.clone(), format!("Pull {reference}")),
            };
            Offer {
                bundle: None,
                label,
                hover,
                bytes,
                estimated: bytes.is_some(),
                class: class_of(rules.sizes, bytes),
                recommended: false,
                fetch: Fetch::Reference(reference),
            }
        })
        .collect();
    // smallest first; a size that cannot be told stays where the card put it, after the others
    offers.sort_by_key(|o| o.bytes.unwrap_or(u64::MAX));
    offers.truncate(settings.show_variants.max(1));
    offers
}

/// One kind of weights file of a repository: the quantization it is, when the name says.
struct Variant<'a> {
    label: String,
    file: &'a RemoteFile,
    rank: usize,
}

/// The number of a part of a split model and of all its parts, and the name without them: `x-00002-of-00003.gguf` is
/// `x.gguf`, 2 of 3.
pub fn part_of(path: &str) -> Option<(String, usize, usize)> {
    let stem = path
        .len()
        .checked_sub(5)
        .filter(|at| path.is_char_boundary(*at) && path[*at..].eq_ignore_ascii_case(".gguf"))
        .map(|at| &path[..at])?;
    let (rest, of) = stem.rsplit_once("-of-")?;
    let (whole, number) = rest.rsplit_once('-')?;
    let five = |t: &str| {
        (t.len() == 5 && t.bytes().all(|b| b.is_ascii_digit()))
            .then(|| t.parse::<usize>().ok())
            .flatten()
    };
    let (number, of) = (five(number)?, five(of)?);
    (!whole.is_empty() && number >= 1 && number <= of)
        .then(|| (format!("{whole}.gguf"), number, of))
}

/// The weights of a repository, each with the files it is: one, or all the parts of a split model in their order, under
/// the name they share and at the size they are together. A set with a part missing is left out, since nothing can run it.
fn whole_sets(files: Vec<&RemoteFile>) -> Vec<(RemoteFile, Vec<&RemoteFile>)> {
    let mut out: Vec<(RemoteFile, Vec<&RemoteFile>)> = Vec::new();
    let mut sets: std::collections::BTreeMap<
        (String, usize),
        std::collections::BTreeMap<usize, &RemoteFile>,
    > = Default::default();
    for file in files {
        match part_of(&file.path) {
            Some((whole, number, of)) => {
                sets.entry((whole, of)).or_default().insert(number, file);
            }
            None => out.push((file.clone(), vec![file])),
        }
    }
    for ((whole, of), parts) in sets {
        if parts.len() == of {
            let size = parts.values().map(|f| f.size).sum();
            out.push((RemoteFile::new(&whole, size), parts.into_values().collect()));
        }
    }
    out
}

fn hub_offers(
    api: Api,
    site: &str,
    repo: &str,
    revision: &str,
    files: &[RemoteFile],
    rules: &Rules<'_>,
) -> (Vec<Offer>, Vec<String>) {
    let settings = rules.settings;
    let kinds = bundle::kinds_found(rules.bundles, files);
    let skipped = |f: &RemoteFile| super::glob::matches_any(&settings.skip, &f.path);
    let weights: Vec<&RemoteFile> = files
        .iter()
        .filter(|f| f.path.to_lowercase().ends_with(".gguf"))
        .filter(|f| !bundle::is_companion(rules.bundles, f))
        .filter(|f| !skipped(f))
        .collect();
    let sets = if settings.sets {
        whole_sets(weights)
    } else {
        weights.into_iter().map(|f| (f.clone(), vec![f])).collect()
    };
    let sets: Vec<(RemoteFile, Vec<&RemoteFile>)> = sets
        .into_iter()
        .filter(|(_, parts)| {
            settings
                .only
                .get(repo)
                .is_none_or(|known| parts.iter().all(|p| known.contains(&p.path)))
        })
        .collect();
    let weights: Vec<&RemoteFile> = sets.iter().map(|(whole, _)| whole).collect();

    let source = format!("{}:{repo}", api.word());
    let piece = |part: Option<&Part>, file: &RemoteFile| Piece {
        kind: part.map(|p| p.kind.clone()),
        label: part.map_or_else(|| "model".to_string(), |p| p.label.clone()),
        url: api.file_url(site, repo, revision, &file.path),
        store_as: match part {
            None => safe_file_name(file.name()),
            Some(_) => companion_file_name(repo, file.name()),
        },
        name: file.name().to_string(),
        size: file.size,
        sha256: file.sha256.clone(),
        place: None,
    };
    // the pieces of the weights: one, or the parts of a split model, each called by its number
    let pieces_of = |whole: &RemoteFile| -> Vec<Piece> {
        let parts = sets
            .iter()
            .find(|(w, _)| w.path == whole.path)
            .map(|(_, parts)| parts.as_slice())
            .unwrap_or_default();
        parts
            .iter()
            .enumerate()
            .map(|(n, file)| {
                let mut one = piece(None, file);
                if parts.len() > 1 {
                    one.label = format!("part {} of {}", n + 1, parts.len());
                }
                one
            })
            .collect()
    };

    let mut offers = Vec::new();
    if !weights.is_empty() {
        // a label is the quantization the name says; a file that says none, or says what another does, is
        // told by its name without what all the names begin with (`APEX-Compact` for `Laguna-XS-2.1-APEX-Compact`)
        let labels: Vec<Option<String>> = weights.iter().map(|f| quant::label(f.name())).collect();
        let stems: Vec<&str> = weights.iter().map(|f| stem_of(f.name())).collect();
        let common = common_prefix(&stems);
        let mut variants: Vec<Variant<'_>> = weights
            .iter()
            .zip(&labels)
            .zip(&stems)
            .map(|((file, label), stem)| {
                let clash = label.is_some() && labels.iter().filter(|l| *l == label).count() > 1;
                Variant {
                    label: match label {
                        Some(l) if !clash => l.clone(),
                        _ => stem[common..].to_string(),
                    },
                    file,
                    rank: quant::rank(file.name(), &settings.prefer),
                }
            })
            .collect();
        // the ones to show: those the preferences like, then the smallest of the rest
        variants.sort_by_key(|v| (v.rank, v.file.size.unwrap_or(u64::MAX), v.file.path.clone()));
        variants.truncate(settings.show_variants.max(1));
        let best = variants
            .iter()
            .map(|v| v.rank)
            .min()
            .filter(|r| *r != usize::MAX);
        variants.sort_by_key(|v| (v.file.size.unwrap_or(u64::MAX), v.file.path.clone()));

        for variant in &variants {
            let download = Download {
                files: pieces_of(variant.file),
                bundle: None,
                source: source.clone(),
                mode: None,
            };
            let bytes = variant.file.size;
            let recommended = best == Some(variant.rank);
            offers.push(Offer {
                bundle: None,
                label: with_size(&variant.label, bytes),
                hover: preferred(
                    checked(
                        match bytes {
                            Some(b) => {
                                format!("Download {} ({})", variant.file.name(), format_bytes(b))
                            }
                            None => format!("Download {}", variant.file.name()),
                        },
                        &download,
                    ),
                    recommended,
                ),
                bytes,
                estimated: false,
                class: class_of(rules.sizes, bytes),
                recommended,
                fetch: Fetch::Files(download),
            });
        }
        for b in rules.bundles {
            let Some(found) = bundle::gather(b, files) else {
                continue;
            };
            for variant in &variants {
                let mut pieces = pieces_of(variant.file);
                let mut words = Vec::new();
                for (part, file) in &found {
                    pieces.push(piece(Some(part), file));
                    words.push(format!("the {} {}", part.label, file.name()));
                }
                let download = Download {
                    files: pieces,
                    bundle: Some(b.id.clone()),
                    source: source.clone(),
                    mode: None,
                };
                let bytes = download.total();
                let recommended = best == Some(variant.rank);
                offers.push(Offer {
                    bundle: Some(b.id.clone()),
                    label: with_size(&variant.label, bytes),
                    hover: preferred(
                        checked(
                            format!(
                                "Download {} and {}{}",
                                variant.file.name(),
                                words.join(" and "),
                                bytes
                                    .map(|b| format!(" ({} in all)", format_bytes(b)))
                                    .unwrap_or_default()
                            ),
                            &download,
                        ),
                        recommended,
                    ),
                    bytes,
                    estimated: false,
                    class: class_of(rules.sizes, bytes),
                    recommended,
                    fetch: Fetch::Files(download),
                });
            }
        }
    }
    offers.extend(alone_offers(files, rules, &source, &piece));
    (offers, kinds)
}

/// The files of the kinds the look-up offers by themselves (`Settings::alone`): for each kind, the
/// files of the repository that a part of that kind finds, as buttons of a row of their own, the ones
/// the preferences like and then the smallest, shown smallest first. Each is one file of its kind and
/// is kept under the name it has in the repository, in the folder the engine keeps its kind in.
fn alone_offers(
    files: &[RemoteFile],
    rules: &Rules<'_>,
    source: &str,
    piece: &dyn Fn(Option<&Part>, &RemoteFile) -> Piece,
) -> Vec<Offer> {
    let settings = rules.settings;
    let mut offers = Vec::new();
    for kind in &settings.alone {
        // how a file of this kind is found is a part of a bundle of the engine; the first that says
        let Some(part) = rules
            .bundles
            .iter()
            .flat_map(|b| b.parts.iter())
            .find(|p| &p.kind == kind)
        else {
            continue;
        };
        let of_kind: Vec<&RemoteFile> = files
            .iter()
            .filter(|f| part.is(f))
            .filter(|f| is_model_file(f.name()))
            .filter(|f| !super::glob::matches_any(&settings.skip, &f.path))
            .collect();
        if of_kind.is_empty() {
            continue;
        }
        let labels: Vec<Option<String>> = of_kind.iter().map(|f| quant::label(f.name())).collect();
        let mut variants: Vec<Variant<'_>> = of_kind
            .iter()
            .zip(&labels)
            .map(|(file, label)| {
                let clash = label.is_some() && labels.iter().filter(|l| *l == label).count() > 1;
                Variant {
                    label: match label {
                        Some(l) if !clash => l.clone(),
                        _ => stem_of(file.name()).to_string(),
                    },
                    file,
                    rank: quant::rank(file.name(), &settings.prefer),
                }
            })
            .collect();
        variants.sort_by_key(|v| (v.rank, v.file.size.unwrap_or(u64::MAX), v.file.path.clone()));
        variants.truncate(settings.show_variants.max(1));
        let best = variants
            .iter()
            .map(|v| v.rank)
            .min()
            .filter(|r| *r != usize::MAX);
        variants.sort_by_key(|v| (v.file.size.unwrap_or(u64::MAX), v.file.path.clone()));
        for variant in &variants {
            let mut one = piece(Some(part), variant.file);
            // by itself a file keeps the name it has: a workflow that someone shared names it so, and
            // the folder of its kind is what keeps it apart from a file of another kind
            one.store_as = safe_file_name(variant.file.name());
            let download = Download {
                files: vec![one],
                bundle: None,
                source: source.to_string(),
                mode: None,
            };
            let bytes = variant.file.size;
            let recommended = best == Some(variant.rank);
            offers.push(Offer {
                bundle: None,
                label: with_size(&variant.label, bytes),
                hover: preferred(
                    checked(
                        match bytes {
                            Some(b) => format!(
                                "Download {} ({}) as the {} alone, without a model",
                                variant.file.name(),
                                format_bytes(b),
                                part.label
                            ),
                            None => format!(
                                "Download {} as the {} alone, without a model",
                                variant.file.name(),
                                part.label
                            ),
                        },
                        &download,
                    ),
                    recommended,
                ),
                bytes,
                estimated: false,
                class: class_of(rules.sizes, bytes),
                recommended,
                fetch: Fetch::Files(download),
            });
        }
    }
    offers
}

/// Whether a file name is one of the formats of numbers a look-up fetches: it cannot hold a program.
fn is_model_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".gguf") || lower.ends_with(".safetensors")
}

/// Says that what is fetched is checked, when every file of it has the hash the hub states.
fn checked(text: String, download: &Download) -> String {
    if !download.files.is_empty() && download.files.iter().all(|f| f.sha256.is_some()) {
        format!("{text}. It is checked against its SHA-256 when it arrives")
    } else {
        text
    }
}

/// What a button says when it is the preferred one: it is bold, and this is why.
fn preferred(text: String, yes: bool) -> String {
    if yes {
        format!("{text}. It is the one this look-up prefers.")
    } else {
        text
    }
}

/// A file name without its `.gguf` or `.safetensors`.
fn stem_of(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for ending in [".gguf", ".safetensors"] {
        if lower.ends_with(ending) {
            return &name[..name.len() - ending.len()];
        }
    }
    name
}

/// How much the names begin with in common, counted up to and including the last separator in it, so
/// that what is left of each is a whole word; 0 for a single name or when nothing is left of one.
fn common_prefix(stems: &[&str]) -> usize {
    let Some(first) = stems.first() else {
        return 0;
    };
    if stems.len() < 2 {
        return 0;
    }
    let mut end = first.len();
    for other in &stems[1..] {
        end = end.min(
            first
                .bytes()
                .zip(other.bytes())
                .take_while(|(a, b)| a == b)
                .count(),
        );
    }
    let head = &first.as_bytes()[..end];
    let cut = head
        .iter()
        .rposition(|b| matches!(b, b'-' | b'_' | b'.' | b' '))
        .map_or(0, |i| i + 1);
    // a name that is all prefix would be left with nothing
    if stems.iter().any(|s| s.len() <= cut) || !first.is_char_boundary(cut) {
        0
    } else {
        cut
    }
}

fn with_size(label: &str, bytes: Option<u64>) -> String {
    match bytes {
        Some(b) => format!("{label} · {}", format_bytes(b)),
        None => label.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_one_plain_folder_name_with_strata_s_capitals_and_dots() {
        for ok in [
            "vae",
            "qwen4-35b-a3b",
            "qwen36-UD-Q4_K_XL",
            "ornith-1.5-35b-a3b-Q4_K_M",
        ] {
            assert!(is_place(ok), "{ok}");
        }
        for bad in [
            "",
            ".",
            "..",
            ".hidden",
            "ends.",
            "a/b",
            r"a\b",
            "a b",
            "C:",
            &"x".repeat(65),
        ] {
            assert!(!is_place(bad), "{bad}");
        }
    }

    #[test]
    fn a_place_further_in_is_plain_names_and_never_climbs_out() {
        for ok in [
            "vae",
            "Maximilian228--Qwen3.8-Flash-Next-NVFP4-GPTQ-Strata/pack",
            "a/b/c",
        ] {
            assert!(is_place_path(ok), "{ok}");
        }
        for bad in [
            "", "/", "/a", "a/", "a//b", "a/..", "../a", "a/../b", "a/.b", "a/b/c/d", r"a\b",
            "a/C:",
        ] {
            assert!(!is_place_path(bad), "{bad}");
        }
    }

    #[test]
    fn a_part_of_a_split_model_is_told_by_its_five_digits() {
        assert_eq!(
            part_of("Q4/x-Q4_K_M-00002-of-00003.gguf"),
            Some(("Q4/x-Q4_K_M.gguf".into(), 2, 3))
        );
        for not in [
            "x.gguf",
            "x-2-of-3.gguf",
            "x-00004-of-00003.gguf",
            "x-00000-of-00003.gguf",
            "x-00001-of-00003.safetensors",
            "-00001-of-00003.gguf",
        ] {
            assert_eq!(part_of(not), None, "{not}");
        }
    }

    #[test]
    fn an_engine_of_a_few_models_is_shown_those_and_the_files_its_own_list_has() {
        let settings = Settings {
            names: vec!["qwen3.6-35b".into()],
            only: [(
                "maker/Other-GGUF".to_string(),
                vec!["o-Q4.gguf".to_string()],
            )]
            .into(),
            ..Settings::default()
        };
        let tags = |t: &str| vec![t.to_string()];
        assert!(settings.runs("x/Qwen3.6_35B-A3B-Heretic-GGUF", &[]));
        assert!(settings.runs(
            "x/tuned",
            &tags("base_model:quantized:Qwen/Qwen3.6-35B-A3B")
        ));
        assert!(settings.runs("maker/Other-GGUF", &[]));
        assert!(!settings.named("maker/Other-GGUF", &[]));
        // the owner's name says nothing of the model
        assert!(!settings.runs("qwen3.6-35b/llama", &[]));
        assert!(!settings.runs("x/Qwen3.6-27B-GGUF", &tags("license:apache-2.0")));
        assert!(Settings::default().runs("any/thing", &[]));
    }

    #[test]
    fn a_model_in_parts_is_one_download_of_all_of_them_and_an_incomplete_one_is_left_out() {
        let file = |path: &str, size| RemoteFile::new(path, Some(size));
        let files = [
            file("m-Q4_K_M-00002-of-00002.gguf", 30),
            file("m-Q4_K_M-00001-of-00002.gguf", 20),
            file("m-Q8_0-00001-of-00003.gguf", 90),
            file("m-IQ2_XS.gguf", 10),
        ];
        let sets = whole_sets(files.iter().collect());
        let said: Vec<(&str, Option<u64>, Vec<&str>)> = sets
            .iter()
            .map(|(whole, parts)| {
                (
                    whole.path.as_str(),
                    whole.size,
                    parts.iter().map(|p| p.path.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            said,
            [
                ("m-IQ2_XS.gguf", Some(10), vec!["m-IQ2_XS.gguf"]),
                (
                    "m-Q4_K_M.gguf",
                    Some(50),
                    vec![
                        "m-Q4_K_M-00001-of-00002.gguf",
                        "m-Q4_K_M-00002-of-00002.gguf"
                    ]
                ),
            ]
        );
    }
}
