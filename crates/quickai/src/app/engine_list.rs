//! The page of an engine's list of models (C238 S3b): the configurations built into the application for that engine
//! (`profiles/<engine>/`, Strata's packs), in place of the recommended list, from Recommended in the sidebar. A pack is
//! grouped with the others of its family; each row says how big its files are, its licence, and what can be done:
//! Get its missing files (one download, in pieces, into the family's folder of the engine's models folder, as the
//! engine keeps them), see how far that has got, and Use it once its files are here. The models folder of the person's
//! own installation of the engine can be named, and what it has is then used where it is.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use eframe::egui;
use quickai_core::lookup::present::{Download, Fetch};
use quickai_core::profile::{Configuration, ModelSource};
use quickai_core::value::Value;

use super::{theme, App};
use crate::configurations::{listed, Entry, Origin};
use crate::hardware::format_bytes;

/// A configuration of the list as the page shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub id: String,
    /// What the name says besides the words of its family (`Balanced`, `UD-Q4_K_XL (Unsloth)`).
    pub label: String,
    /// The configuration's note, for the hover.
    pub note: String,
    pub licence: Option<String>,
    /// All its files, and those that are not in the models folder yet.
    pub total: u64,
    pub missing: u64,
    /// The download of the files that are not here, at the addresses a run would fetch them from.
    pub download: Option<Download>,
    /// The memory its model takes, as the makers of the engine count it.
    pub fit: Option<quickai_core::profile::Fit>,
    /// The engine's program prepares its files before it runs them (C238 S3c), and has done so for what it would be
    /// given now.
    pub prepares: bool,
    pub prepared: bool,
    /// Who made it, when the person added it to the list themselves (C242).
    pub by: Option<String>,
}

/// The memory of the largest card of this computer, when llama.cpp's list of devices is not to hand: asked of the driver
/// once, in the background, the first time the page is shown.
#[derive(Default)]
pub(super) enum CardProbe {
    #[default]
    NotAsked,
    Asking(std::sync::mpsc::Receiver<Option<u64>>),
    Known(Option<u64>),
}

/// The configurations of one family, under the words their names share.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Family {
    pub title: String,
    pub rows: Vec<Row>,
}

/// The words at the start of every name (`Qwen4 35B A3B`), so that each row says only what differs.
fn shared_words(names: &[&str]) -> String {
    let mut words: Vec<&str> = names
        .first()
        .map(|n| n.split_whitespace().collect())
        .unwrap_or_default();
    for name in names.iter().skip(1) {
        let theirs: Vec<&str> = name.split_whitespace().collect();
        let same = words
            .iter()
            .zip(&theirs)
            .take_while(|(a, b)| a == b)
            .count();
        words.truncate(same);
    }
    // a single configuration, or names that share every word, keep the last for the row
    if names
        .iter()
        .any(|n| n.split_whitespace().count() <= words.len())
    {
        words.pop();
    }
    words.join(" ")
}

/// The licence a note ends with (`Licence: Apache-2.0.`), as the generator of the list writes it.
fn licence_of(note: &str) -> Option<String> {
    let rest = note.rsplit_once("Licence: ")?.1;
    let licence = rest.trim().trim_end_matches('.').trim();
    (!licence.is_empty()).then(|| licence.to_string())
}

/// The size of a file of the configuration that is in `models_dir` (in its folder, when it names one), when it is
/// whole: at the size the configuration says, or any size when it says none.
fn here(models_dir: &Path, place: Option<&str>, name: &str, size: Option<u64>) -> bool {
    let path = match place {
        Some(place) => models_dir.join(place).join(name),
        None => models_dir.join(name),
    };
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && size.is_none_or(|wanted| wanted == meta.len()))
}

/// A row for `configuration`: its files, which of them are here, and the download of the rest.
pub(super) fn row_of(
    engine: &quickai_core::registry::Engine,
    entry: &Entry,
    family_words: &str,
    models_dir: &Path,
    values: &BTreeMap<String, Value>,
) -> Row {
    let configuration: &Configuration = &entry.configuration;
    let mut total = 0;
    let mut missing = 0;
    let mut absent: Vec<String> = Vec::new();
    for pick in &configuration.models {
        let ModelSource::File { name } = &pick.source else {
            continue;
        };
        let size = pick.size.unwrap_or(0);
        total += size;
        if !here(models_dir, pick.into.as_deref(), name, pick.size) {
            missing += size;
            absent.push(name.clone());
        }
    }
    let download =
        crate::provision::configuration_download(engine, configuration, values).map(|mut d| {
            d.files.retain(|piece| absent.contains(&piece.store_as));
            d
        });
    let label = entry
        .name
        .strip_prefix(family_words)
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
        .unwrap_or(&entry.name)
        .to_string();
    let note = configuration.meta.note.clone().unwrap_or_default();
    Row {
        id: entry.id.clone(),
        label,
        licence: licence_of(&note),
        note,
        total,
        missing,
        download: download.filter(|d| !d.files.is_empty()),
        fit: configuration.meta.fit,
        prepares: false,
        prepared: false,
        by: (entry.origin == Origin::Yours)
            .then(|| super::added::made_by(configuration))
            .flatten(),
    }
}

/// What the column of the memory says of a row: a dot (none when nothing is judged), a word, and the sentence of its hover.
fn memory_words(
    fit: &quickai_core::profile::Fit,
    ram: u64,
    card: Option<u64>,
    name: &str,
) -> (Option<bool>, &'static str, String) {
    use quickai_core::profile::Lives;
    let gb = |gb: f64| format_bytes((gb * 1024.0 * 1024.0 * 1024.0) as u64);
    let context = fit
        .context
        .map_or(String::new(), |n| format!(" at a context of {}K", n / 1024));
    let held = if mostly_beside(fit) {
        format!(
            "It takes a card of {} and {} of memory beside it{context}: most of it is kept in the memory.",
            gb(fit.card_gb),
            gb(fit.memory_gb)
        )
    } else {
        format!(
            "A card of {} holds it whole{context}, with {} of memory beside it.",
            gb(fit.card_gb),
            gb(fit.memory_gb)
        )
    };
    match fit.lives(ram, card) {
        Lives::Card if mostly_beside(fit) => {
            (Some(true), "fits", format!("{held} This computer has both."))
        }
        Lives::Card => (Some(true), "fits", format!("{held} It fits on this computer's card.")),
        Lives::CardAndMemory => (
            Some(true),
            "fits",
            format!("{held} This computer's card holds part of it, and its memory the rest."),
        ),
        Lives::Drive => (
            Some(false),
            "slower",
            format!("{held} This computer has less: {name} reads part of it from the drive while it runs, which is slower."),
        ),
        Lives::Short => (
            Some(false),
            "slower",
            format!("{held} This computer has {} of memory: {name} may read part of it from the drive while it runs, which is slower.", format_bytes(ram)),
        ),
        Lives::Unknown => (None, "", format!("{held} The memory of this computer's card is not known.")),
    }
}

/// Whether most of a model is kept in the computer's memory and not on the card (a build of Hy4.1 Flash keeps every
/// expert there): the column then says both, since the card alone would say too little.
fn mostly_beside(fit: &quickai_core::profile::Fit) -> bool {
    fit.memory_gb > fit.card_gb
}

/// What the column of the memory shows of a row: the card that holds the model, and the memory beside it when most of the
/// model is kept there.
fn memory_shown(fit: &quickai_core::profile::Fit) -> String {
    let gb = |gb: f64| format_bytes((gb * 1024.0 * 1024.0 * 1024.0) as u64);
    if mostly_beside(fit) {
        format!("{} + {}", gb(fit.card_gb), gb(fit.memory_gb))
    } else {
        gb(fit.card_gb)
    }
}

/// What a folded model says beside its name: how many builds there are and what their files weigh, from the smallest to
/// the largest.
fn builds_words(rows: &[Row]) -> String {
    let least = rows.iter().map(|r| r.total).min().unwrap_or_default();
    let most = rows.iter().map(|r| r.total).max().unwrap_or_default();
    match rows.len() {
        1 => format!("1 build, {}", format_bytes(least)),
        n => format!(
            "{n} builds, {} to {}",
            format_bytes(least),
            format_bytes(most)
        ),
    }
}

/// The model that is open when the page is first shown: the one in use, else one with files here, else the first.
fn open_at_first(families: &[Family], in_use: &str) -> Option<String> {
    families
        .iter()
        .find(|f| f.rows.iter().any(|r| r.id == in_use))
        .or_else(|| {
            families
                .iter()
                .find(|f| f.rows.iter().any(|r| r.missing < r.total))
        })
        .or(families.first())
        .map(|f| f.title.clone())
}

/// The folders of the models folder an engine with a list keeps its files in: those its document names, then those its
/// list puts files in (Strata's families with an engine path of their own keep each size in a folder of its own,
/// `qwen36-UD-Q4_K_XL`).
pub(super) fn places_of(engine: &quickai_core::registry::Engine, entries: &[Entry]) -> Vec<String> {
    let mut places =
        crate::configurations::with_places(quickai_core::models::folders(engine), entries);
    // a file of the list that names no folder is in the models folder itself (the picture reader Strata shares among the
    // sizes of Qwen3.8 Flash Next)
    if entries
        .iter()
        .flat_map(|e| e.configuration.models.iter())
        .any(|m| m.into.is_none())
    {
        places.push(String::new());
    }
    places
}

/// The files the folders of an engine's families hold, and how big they are together: what the General page counts for an
/// engine with a list (its own list of models is of something else, Strata's prepared runs).
pub(super) fn files_in_places(models_dir: &Path, places: &[String]) -> (usize, u64) {
    let mut count = 0;
    let mut bytes = 0;
    for place in places {
        let Ok(read) = std::fs::read_dir(models_dir.join(place)) else {
            continue;
        };
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Strata's mark beside a file it checked (`<file>.done`) is not a model's file
            if name.ends_with(".done") {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() && !name.contains(".part") {
                    count += 1;
                    bytes += meta.len();
                }
            }
        }
    }
    (count, bytes)
}

/// The configurations of `engine`'s list in families: by the engine's `family` value, the families whose names start with
/// the same two words or more as one (Strata's setup has a family for each maker's builds of Qwen3.8 Flash Next, which
/// is one model to a person). The families with builds of the engine's own first (a name with no maker in brackets:
/// Strata's Qwen4 35B A3B), and in each kind the one with the most builds first.
pub(super) fn families(
    engine: &quickai_core::registry::Engine,
    entries: &[Entry],
    models_dir: &Path,
    values: &BTreeMap<String, Value>,
) -> Vec<Family> {
    let key = format!("{}.family", engine.id);
    // each family's word and its members, in the order of their files
    let mut kinds: Vec<(String, Vec<&Entry>)> = Vec::new();
    for entry in entries {
        let family = entry
            .configuration
            .values
            .get(&key)
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        match kinds.iter_mut().find(|(word, _)| word == family) {
            Some((_, members)) => members.push(entry),
            None => kinds.push((family.to_string(), vec![entry])),
        }
    }
    // the families of one model are shown as one
    let mut models: Vec<(String, Vec<&Entry>)> = Vec::new();
    for (word, members) in kinds {
        let same = models.iter_mut().find(|(_, others)| {
            let names: Vec<&str> = others
                .iter()
                .chain(&members)
                .map(|e| e.name.as_str())
                .collect();
            shared_words(&names).split_whitespace().count() >= 2
        });
        match same {
            Some((_, others)) => others.extend(members),
            None => models.push((word, members)),
        }
    }
    let mut out: Vec<Family> = models
        .into_iter()
        .map(|(family, members)| {
            let names: Vec<&str> = members.iter().map(|e| e.name.as_str()).collect();
            let words = shared_words(&names);
            let mut rows: Vec<Row> = members
                .iter()
                .map(|e| row_of(engine, e, &words, models_dir, values))
                .collect();
            in_order(&mut rows);
            Family {
                title: if words.is_empty() { family } else { words },
                rows,
            }
        })
        .collect();
    // a stable sort: the order of the files stays among equals
    out.sort_by_key(|f| {
        (
            !f.rows.iter().any(|r| !r.label.ends_with(')')),
            std::cmp::Reverse(f.rows.len()),
        )
    });
    out
}

/// The title over the builds the person added themselves.
pub(super) const ADDED: &str = "Added by you";

/// The whole page: what the person added themselves first (C242), each by its full name, then the engine's own list.
pub(super) fn sections(
    engine: &quickai_core::registry::Engine,
    entries: &[Entry],
    models_dir: &Path,
    values: &BTreeMap<String, Value>,
) -> Vec<Family> {
    let (yours, own): (Vec<Entry>, Vec<Entry>) = entries
        .iter()
        .cloned()
        .partition(|e| e.origin == Origin::Yours);
    let mut out = Vec::new();
    if !yours.is_empty() {
        out.push(Family {
            title: ADDED.to_string(),
            rows: yours
                .iter()
                .map(|e| row_of(engine, e, "", models_dir, values))
                .collect(),
        });
    }
    out.extend(families(engine, &own, models_dir, values));
    out
}

/// The title the configuration `id` is under on the page.
pub(super) fn title_of(
    engine: &quickai_core::registry::Engine,
    entries: &[Entry],
    models_dir: &Path,
    values: &BTreeMap<String, Value>,
    id: &str,
) -> Option<String> {
    sections(engine, entries, models_dir, values)
        .into_iter()
        .find(|f| f.rows.iter().any(|r| r.id == id))
        .map(|f| f.title)
}

/// The share of the width of the pack's name, its files, the memory it needs and its licence; what can be done takes the
/// rest.
const COLUMNS: [f32; 4] = [0.31, 0.11, 0.25, 0.12];

/// What is under way for a row, on a line of its own under it: how far along it is, what is said of it, and all of that
/// in full for the hover, as the line is cut at the end of the row.
struct Going {
    id: String,
    fraction: Option<f32>,
    said: String,
}

/// How long is left, as an estimate is said.
fn left_words(left: std::time::Duration) -> String {
    let minutes = left.as_secs().div_ceil(60);
    match minutes {
        0 | 1 => "less than a minute left".to_string(),
        2..=59 => format!("about {minutes} min left"),
        _ => format!("about {} h {:02} min left", minutes / 60, minutes % 60),
    }
}

/// What a download of a row's files says: how much is in, how long is left, and the file that comes now with how fast.
fn download_words(job: &crate::jobs::Job<String>) -> String {
    let so_far = match job.total.filter(|t| *t > 0) {
        Some(total) => format!(
            "{} {} of {}",
            job.verb,
            format_bytes(job.downloaded),
            format_bytes(total)
        ),
        None => format!("{} {}", job.verb, format_bytes(job.downloaded)),
    };
    [
        Some(so_far),
        job.left().map(left_words),
        Some(job.detail().unwrap_or(&job.label).to_string()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// A cell of a row, `width` wide, its content at the left.
fn cell(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 20.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            add(ui);
        },
    );
}

/// The name of a model over its builds, with a chevron that points down when they are shown and right when they are
/// folded; a click anywhere on the line turns it over.
fn model_heading(ui: &mut egui::Ui, family: &Family, open: bool) -> egui::Response {
    let p = theme::palette();
    let line = ui
        .horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            if open {
                super::icons::paint(ui.painter(), rect, super::icons::Icon::Chevron, p.faint);
            } else {
                super::remote_models::paint_right(ui.painter(), rect.shrink(1.0), p.faint);
            }
            ui.label(egui::RichText::new(&family.title).strong());
            ui.label(theme::muted(builds_words(&family.rows)).small());
            ui.allocate_space(egui::vec2(ui.available_width(), 1.0));
        })
        .response;
    let line = ui.interact(line.rect, line.id.with("fold"), egui::Sense::click());
    line.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::CollapsingHeader,
            true,
            open,
            &family.title,
        )
    });
    line.on_hover_text(if open {
        "Fold the builds of this model."
    } else {
        "Show the builds of this model."
    })
}

/// The order of the rows of a family: the engine's own builds first (a name with no maker in brackets), then each maker's,
/// each smallest first.
fn in_order(rows: &mut [Row]) {
    let maker = |label: &str| {
        label
            .rsplit_once('(')
            .map(|(_, rest)| rest.trim_end_matches(')').to_string())
            .unwrap_or_default()
    };
    rows.sort_by_key(|r| (maker(&r.label), r.total));
}

/// What the person asked of the page this frame.
enum Asked {
    Get(String, Download),
    Use(String),
    Cancel,
    /// Prepare the files of the configuration (C238 S3c), and stop a preparation.
    Prepare(String),
    CancelPreparing,
    OwnFolder,
    /// The value of the field that chooses where files come from (`download_source`).
    Source(String, String),
    /// Look online for a build that is not in the list, and remove one the person added (C242).
    Search,
    Remove(String),
    Close,
}

/// The choice of where an engine's files come from (`[[models.mirror]]`, C238 D4): the field, its options with their
/// names, the one chosen now, and the mirror it is when it is one.
pub(super) struct Sources {
    pub field: String,
    pub options: Vec<(String, String)>,
    pub chosen: String,
    pub mirror: Option<quickai_core::registry::engine::Mirror>,
}

/// The choice of where `engine`'s files come from, by `values`; `None` for an engine with no mirror.
pub(super) fn sources_of(
    engine: &quickai_core::registry::Engine,
    values: &BTreeMap<String, Value>,
) -> Option<Sources> {
    let mirrors = quickai_core::models::mirrors(engine);
    let field_id = &mirrors.first()?.field;
    let field = engine.doc.fields.iter().find(|f| &f.id == field_id)?;
    let named = |option: &str| match mirrors.iter().find(|m| m.id == option) {
        Some(m) => format!("{}, for the files it has", m.name),
        None if option == "huggingface" => "Hugging Face".to_string(),
        None => option.to_string(),
    };
    let chosen = values
        .get(&format!("{}.{field_id}", engine.id))
        .and_then(Value::as_str)
        .filter(|v| field.options.iter().any(|o| o == v))
        .map(str::to_string)
        .or_else(|| match &field.default {
            Some(quickai_core::doc::engine::FieldDefault::Literal(d)) => {
                d.as_str().map(str::to_string)
            }
            _ => None,
        })
        .unwrap_or_else(|| "huggingface".to_string());
    Some(Sources {
        field: field_id.clone(),
        options: field
            .options
            .iter()
            .map(|o| (o.clone(), named(o)))
            .collect(),
        mirror: mirrors.iter().find(|m| m.id == chosen).cloned(),
        chosen,
    })
}

impl App {
    /// The memory of the largest graphics card of the computer shown, for the memory a pack needs: what the list of
    /// devices said (here, or the computer QuickAI sets up), else, here, what the driver says, asked once in the background.
    pub(super) fn card_for_fit(&mut self, ctx: &egui::Context) -> Option<u64> {
        let largest = |cards: &[crate::devices::Device]| {
            cards
                .iter()
                .filter(|d| d.is_graphics())
                .map(|d| d.total_bytes)
                .max()
        };
        if self.setup_in_use().is_some() {
            return largest(&self.cards_there());
        }
        if let super::graphics::Devices::Known { list, .. } = &self.devices {
            if let Some(bytes) = largest(list) {
                return Some(bytes);
            }
        }
        match &self.list_card {
            CardProbe::Known(bytes) => *bytes,
            CardProbe::Asking(answer) => match answer.try_recv() {
                Ok(bytes) => {
                    self.list_card = CardProbe::Known(bytes);
                    bytes
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.list_card = CardProbe::Known(None);
                    None
                }
            },
            CardProbe::NotAsked => {
                if self.machine.gpu_vendors.is_empty() {
                    self.list_card = CardProbe::Known(None);
                    return None;
                }
                let (tell, answer) = std::sync::mpsc::channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tell.send(crate::devices::largest_card_bytes());
                    ctx.request_repaint();
                });
                self.list_card = CardProbe::Asking(answer);
                None
            }
        }
    }

    /// The configurations of the engine's list of models (Strata's packs), for an engine that has one.
    pub(super) fn engine_list(&self) -> Vec<Entry> {
        listed(&self.registry, &self.engine)
    }

    /// The page of the engine's list of models, each frame it is shown (from Recommended in the sidebar).
    pub(super) fn show_engine_list_page(&mut self, ui: &mut egui::Ui) {
        let Some(engine) = self.engine_doc().cloned() else {
            return;
        };
        let p = theme::palette();
        let entries = self.engine_list();
        let mut families = sections(&engine, &entries, &self.models_dir, self.values.map());
        // which of them the engine's program prepares, and has prepared for what it would be given now (C238 S3c)
        for row in families.iter_mut().flat_map(|f| f.rows.iter_mut()) {
            if let Some(entry) = entries.iter().find(|e| e.id == row.id) {
                row.prepares = self.prepare_command_for(&entry.configuration).is_some();
                row.prepared = row.prepares && self.prepared_for(&entry.configuration).is_some();
            }
        }
        // under the row: Strata's step (`Strata prepares the files · Making the pack`), with how far along it is when it says
        let preparing = self.preparing.as_ref().map(|p| {
            let step = p.job.detail().unwrap_or("Preparing").to_string();
            let fraction = p.job.fraction().filter(|f| *f > 0.0);
            let said = match fraction {
                Some(f) => format!("{step} · {}%", (f * 100.0).floor() as u32),
                None => step,
            };
            Going {
                id: p.id.clone(),
                fraction,
                said,
            }
        });
        let failed = self.prepare_failed.clone();
        // where the files come from: Hugging Face, or a mirror the person chose for the repositories it has
        let sources = sources_of(&engine, self.values.map());
        let there = self.setup_in_use().map(|s| s.name.clone());
        let busy = self.download.is_some();
        let getting = self
            .download
            .as_ref()
            .zip(self.list_getting.clone())
            .map(|(job, id)| Going {
                id,
                fraction: job.fraction(),
                said: download_words(job),
            });
        let ram = self.ram_for_fit();
        let card = self.card_for_fit(ui.ctx());
        let in_use = self.configs.active.clone();
        let locked = self.engine_locked();
        let name = self.engine_name();
        // on a computer the engine cannot run on, the list is there to read: nothing is got, prepared or used for it
        let cannot = self
            .engine_cannot_run(&self.engine)
            .map(|why| format!("{name} cannot run on this computer. {why}."));
        // the list is made from the tested release: an older one that is installed does not know its newer models, and
        // would say so only once their files are here (not asked while another computer is set up: it has its own)
        let older = there
            .is_none()
            .then(|| self.build_in_use())
            .flatten()
            .filter(|label| quickai_core::acquire::older_than_tested(&engine, label))
            .and_then(|_| quickai_core::acquire::tested_tag(&engine))
            .map(|tag| {
                format!(
                    "This list is made for {name} {tag}, and an older version is installed: it does not know the newest models here. Install {tag} in Settings, Program, before you get one."
                )
            });
        // the site other builds are looked for on, for an engine that says which of them it runs
        let search_on = (self.checks_models() && there.is_none() && cannot.is_none())
            .then(|| self.lookup_now()?.kind.api().map(|api| api.name()))
            .flatten();
        let to_open = self.list_open.take();
        // why the last Get, Use or Prepare came to nothing: over the rows and not among them, since the list is long and
        // what is under it is not on the screen
        let went_wrong: Vec<String> = [
            self.catalog.note.clone().filter(|_| !busy),
            self.configs.error.clone(),
            failed.map(|(_, why)| why),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut asked: Option<Asked> = None;
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) && !egui::Popup::is_any_open(ui.ctx()) {
            asked = Some(Asked::Close);
        }

        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(20, 14))
            .show(ui, |ui| {
                theme::compact(ui);
                ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
                for why in &went_wrong {
                    ui.add(egui::Label::new(egui::RichText::new(why).color(p.bad)).wrap());
                    ui.add_space(6.0);
                }
                egui::ScrollArea::vertical()
                    .id_salt("engine_list")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width() - 10.0);
                        let width = ui.available_width();
                        if let Some(cannot) = &cannot {
                            super::chat::info_note(ui, cannot);
                            ui.add_space(8.0);
                        }
                        if let Some(older) = &older {
                            super::chat::info_note(ui, older);
                            ui.add_space(8.0);
                        }
                        if let Some(site) = &search_on {
                            ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                                if ui
                                    .link(egui::RichText::new(format!("Not in this list? Search {site} ›")).small())
                                    .on_hover_text(format!(
                                        "Look for other builds of the models {name} can run, and add one to this list."
                                    ))
                                    .clicked()
                                {
                                    asked = Some(Asked::Search);
                                }
                            });
                            ui.add_space(4.0);
                        }
                        ui.horizontal(|ui| {
                            for (words, share) in ["Pack", "Its files", "Memory it needs", "Licence"].iter().zip(COLUMNS) {
                                cell(ui, width * share, |ui| {
                                    ui.label(egui::RichText::new(*words).small().color(p.faint));
                                });
                            }
                        });
                        // the models are folded to their names, but the one in use: the list is long
                        let key = ui.id().with(("engine_list_open", &engine.id));
                        let mut open: BTreeSet<String> = ui.data_mut(|d| {
                            d.get_temp_mut_or_insert_with(key, || -> BTreeSet<String> {
                                let own: Vec<Family> =
                                    families.iter().filter(|f| f.title != ADDED).cloned().collect();
                                open_at_first(&own, &in_use)
                                    .into_iter()
                                    .chain([ADDED.to_string()])
                                    .collect()
                            })
                            .clone()
                        });
                        if let Some(title) = to_open {
                            open.insert(title);
                            ui.data_mut(|d| d.insert_temp(key, open.clone()));
                        }
                        for family in &families {
                            ui.add_space(6.0);
                            let is_open = open.contains(&family.title);
                            if model_heading(ui, family, is_open).clicked() {
                                if is_open {
                                    open.remove(&family.title);
                                } else {
                                    open.insert(family.title.clone());
                                }
                                ui.data_mut(|d| d.insert_temp(key, open.clone()));
                            }
                            ui.add_space(2.0);
                            if !is_open {
                                continue;
                            }
                            for row in &family.rows {
                                let line = |ui: &mut egui::Ui| {
                                    ui.set_min_width(width);
                                    cell(ui, width * COLUMNS[0], |ui| {
                                        ui.add(egui::Label::new(&row.label).truncate()).on_hover_text(&row.note);
                                    });
                                    cell(ui, width * COLUMNS[1], |ui| {
                                        ui.label(format_bytes(row.total)).on_hover_text(match row.missing {
                                            0 => "Every file is here.".to_string(),
                                            n if n == row.total => format!("{} to download.", format_bytes(n)),
                                            n => format!("{} of it still to download.", format_bytes(n)),
                                        });
                                    });
                                    cell(ui, width * COLUMNS[2], |ui| {
                                        let Some(fit) = &row.fit else {
                                            return;
                                        };
                                        let (dot, word, hover) = memory_words(fit, ram, card, &name);
                                        let mut said = ui.label(memory_shown(fit)).on_hover_text(&hover);
                                        if let Some(good) = dot {
                                            ui.add_space(6.0);
                                            theme::dot(ui, 8.0, 3.5, if good { p.ok } else { p.warn });
                                            said = said.union(ui.label(theme::muted(word)).on_hover_text(&hover));
                                        }
                                        let _ = said;
                                    });
                                    cell(ui, width * COLUMNS[3], |ui| {
                                        ui.label(theme::muted(row.licence.as_deref().unwrap_or(
                                            if row.by.is_some() { "not stated" } else { "in its note" },
                                        )));
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let going = [&getting, &preparing]
                                            .into_iter()
                                            .flatten()
                                            .any(|g| g.id == row.id);
                                        if row.by.is_some() && !going {
                                            let used = row.id == in_use && locked;
                                            if super::icons::icon_button(
                                                ui,
                                                super::icons::Icon::Trash,
                                                egui::vec2(24.0, 24.0),
                                                !used,
                                                false,
                                            )
                                            .on_hover_text(if used {
                                                "Stop the server to remove the model it runs."
                                            } else {
                                                "Remove this build from the list, with its files."
                                            })
                                                .clicked()
                                            {
                                                asked = Some(Asked::Remove(row.id.clone()));
                                            }
                                        }
                                        if getting.as_ref().is_some_and(|g| g.id == row.id) {
                                            if ui.small_button("Cancel").clicked() {
                                                asked = Some(Asked::Cancel);
                                            }
                                        } else if preparing.as_ref().is_some_and(|g| g.id == row.id) {
                                            if ui.small_button("Cancel").clicked() {
                                                asked = Some(Asked::CancelPreparing);
                                            }
                                        } else if row.missing == 0 && row.prepares && !row.prepared {
                                            let why_not = if cannot.is_some() {
                                                cannot.as_deref()
                                            } else if there.is_some() {
                                                Some("On another computer, the run there prepares the files.")
                                            } else if preparing.is_some() {
                                                Some("Wait for the preparation that is going to finish.")
                                            } else {
                                                None
                                            };
                                            if ui
                                                .add_enabled(why_not.is_none(), egui::Button::new("Prepare"))
                                                .on_hover_text(format!(
                                                    "{name}'s setup makes what it runs from these files. It downloads nothing itself: what it asks for besides them, QuickAI fetches."
                                                ))
                                                .on_disabled_hover_text(why_not.unwrap_or_default())
                                                .clicked()
                                            {
                                                asked = Some(Asked::Prepare(row.id.clone()));
                                            }
                                        } else if row.missing == 0 {
                                            if row.id == in_use {
                                                ui.label(theme::muted("In use"));
                                            } else if ui
                                                .add_enabled(!locked && cannot.is_none(), egui::Button::new("Use"))
                                                .on_hover_text(format!("Use this model with {name}."))
                                                .on_disabled_hover_text(
                                                    cannot.as_deref().unwrap_or("Stop the server to use another model."),
                                                )
                                                .clicked()
                                            {
                                                asked = Some(Asked::Use(row.id.clone()));
                                            }
                                        } else if let Some(download) = &row.download {
                                            let words = if row.missing == row.total {
                                                "Get"
                                            } else {
                                                "Get the rest"
                                            };
                                            let why_not = if cannot.is_some() {
                                                cannot.as_deref()
                                            } else if there.is_some() {
                                                Some("On another computer, the run there gets the files it needs.")
                                            } else if busy {
                                                Some("Wait for the download that is going to finish.")
                                            } else {
                                                None
                                            };
                                            let button = ui
                                                .add_enabled(why_not.is_none(), egui::Button::new(words))
                                                .on_hover_text(format!(
                                                    "Download {} into {}.",
                                                    format_bytes(row.missing),
                                                    self.models_dir.display()
                                                ))
                                                .on_disabled_hover_text(why_not.unwrap_or_default());
                                            if button.clicked() {
                                                asked = Some(Asked::Get(row.id.clone(), download.clone()));
                                            }
                                        }
                                    });
                                };
                                ui.horizontal(line);
                                if let Some(by) = &row.by {
                                    ui.label(theme::muted(format!("{by} · not tested by {name}")).small());
                                }
                                // what is under way has a line of its own: beside the row's words there is no room for it
                                if let Some(going) =
                                    [&getting, &preparing].into_iter().flatten().find(|g| g.id == row.id)
                                {
                                    super::widgets::progress_bar(ui, going.fraction);
                                    ui.add(egui::Label::new(theme::muted(&going.said).small()).truncate())
                                        .on_hover_text(&going.said);
                                    ui.add_space(2.0);
                                }
                                let y = ui.cursor().top();
                                ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.0, p.line));
                                ui.add_space(2.0);
                            }
                        }
                        ui.add_space(10.0);
                        if let Some(sources) = &sources {
                            ui.horizontal(|ui| {
                                let hover = "Where QuickAI downloads the files from. A mirror is contacted only when it is chosen here, and your Hugging Face login is never sent to it.";
                                ui.label("Download from").on_hover_text(hover);
                                let shown = sources
                                    .options
                                    .iter()
                                    .find(|(id, _)| *id == sources.chosen)
                                    .map_or(sources.chosen.clone(), |(_, words)| words.clone());
                                ui.add_enabled_ui(there.is_none() && !busy, |ui| {
                                    egui::ComboBox::from_id_salt("engine_list_source")
                                        .selected_text(shown)
                                        .show_ui(ui, |ui| {
                                            for (id, words) in &sources.options {
                                                if ui.selectable_label(*id == sources.chosen, words).clicked() && *id != sources.chosen {
                                                    asked = Some(Asked::Source(sources.field.clone(), id.clone()));
                                                }
                                            }
                                        })
                                        .response
                                        .on_hover_text(hover);
                                });
                            });
                            ui.add_space(6.0);
                        }
                        let from = match sources.as_ref().and_then(|s| s.mirror.as_ref()) {
                            Some(mirror) => format!(
                                "QuickAI downloads the files {} has from {}, and the others from huggingface.co, and checks each against the SHA-256 that {name} pins: {} serves its current files and not a pinned commit, so a file that has changed there is not kept.",
                                mirror.name,
                                mirror.host(),
                                mirror.name
                            ),
                            None => format!("QuickAI downloads each file from huggingface.co and checks it against the SHA-256 that {name} pins."),
                        };
                        let added = if families.iter().any(|f| f.title == ADDED) {
                            " A build you added is checked against the SHA-256 its site lists."
                        } else {
                            ""
                        };
                        super::chat::info_note(
                            ui,
                            &format!(
                                "{from}{added} The licence of each model is in the list before its download. The files are kept in {}, a folder for each family, as {name} keeps them.",
                                self.models_dir.display()
                            ),
                        );
                        ui.add_space(6.0);
                        if ui
                            .add_enabled(there.is_none() && !busy, egui::Link::new(format!("Use the models of your own {name} app…")))
                            .on_hover_text(format!(
                                "Choose the models folder of {name} installed on its own: the files it has are used where they are, and only what is missing is downloaded."
                            ))
                            .clicked()
                        {
                            asked = Some(Asked::OwnFolder);
                        }
                    });
            });

        // the files Get brought are prepared at once (C238 S3c)
        if let (Some(id), false, None) = (self.list_getting.clone(), busy, &self.preparing) {
            let ready = families
                .iter()
                .flat_map(|f| f.rows.iter())
                .find(|r| r.id == id)
                .is_some_and(|r| r.missing == 0 && r.prepares && !r.prepared);
            if ready && there.is_none() && self.prepare_failed.is_none() {
                self.list_getting = None;
                self.start_preparing(&id, false, ui.ctx());
            }
        }
        let mut own_folder = false;
        match asked {
            Some(Asked::Prepare(id)) => self.start_preparing(&id, false, ui.ctx()),
            Some(Asked::CancelPreparing) => self.cancel_preparing(),
            Some(Asked::Get(id, download)) => {
                self.list_getting = Some(id);
                self.fetch_offer(&Fetch::Files(download), ui.ctx());
            }
            Some(Asked::Use(id)) => {
                self.choose_configuration(&id);
                // the model is what the engine's program made of the files
                let prepared = entries
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(|e| self.prepared_for(&e.configuration));
                if let (Some(result), true) = (prepared, self.configs.active == id) {
                    self.select_prepared(&result);
                }
            }
            Some(Asked::Cancel) => self.cancel_download(),
            // its chooser is opened below
            Some(Asked::OwnFolder) => own_folder = true,
            Some(Asked::Source(field, value)) => {
                self.values.set(&field, value);
                self.save_settings();
            }
            Some(Asked::Search) => self.search_online("", ui.ctx()),
            Some(Asked::Remove(id)) => self.ask_to_remove_added(&id),
            Some(Asked::Close) => {
                self.catalog.open = false;
                self.view = super::MainView::Model;
            }
            None => {}
        }
        let chooser = own_folder.then(|| {
            super::dialogs::folder(rfd::AsyncFileDialog::new().set_directory(&self.models_dir))
        });
        if let Some(dir) =
            super::dialogs::ask(ui.ctx(), "catalog_models_folder", chooser).and_then(|p| p.path())
        {
            self.use_models_dir(dir, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{build_registry, ConfigDirs};
    use crate::gpu::GpuVendor;
    use crate::settings::Settings;

    const GB: u64 = 1024 * 1024 * 1024;
    const FAMILY: &str = "qwen4-35b-a3b";

    /// An application on settings of its own in `dir`, with Strata chosen on a computer with an NVIDIA card, and no real
    /// home in sight.
    fn strata_app(dir: &Path) -> App {
        let mut settings = Settings::default();
        settings.set_chosen_engine("strata");
        App::build_in(
            settings,
            build_registry(&ConfigDirs::default()),
            64 * GB,
            vec![GpuVendor::Nvidia],
            Some(dir.join("settings.json")),
            Some(dir.join("data").display().to_string()),
        )
    }

    /// Puts every file of the configuration `id` in the family's folder at the size it says, except `but`: files with
    /// holes, which take no room.
    fn put_files(app: &App, id: &str, but: &[&str]) {
        let entry = crate::configurations::entry(&app.registry, id).unwrap();
        let folder = app.models_dir.join(FAMILY);
        std::fs::create_dir_all(&folder).unwrap();
        for pick in &entry.configuration.models {
            let ModelSource::File { name } = &pick.source else {
                unreachable!()
            };
            if !but.contains(&name.as_str()) {
                crate::testkit::files::hollow(&folder.join(name), pick.size.unwrap());
            }
        }
    }

    struct Painted {
        text: String,
        at: egui::Pos2,
        rect: egui::Rect,
    }

    /// The texts one frame of the page paints, with where each is, after `events`.
    fn page(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<Painted> {
        fn walk(shape: &egui::epaint::Shape, into: &mut Vec<Painted>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, into)),
                egui::epaint::Shape::Text(t) => into.push(Painted {
                    text: t.galley.text().to_string(),
                    at: t.pos + t.galley.rect.center().to_vec2(),
                    rect: t.galley.rect.translate(t.pos.to_vec2()),
                }),
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 1400.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| app.show_catalog_page(ui));
        });
        output.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut texts);
        }
        texts
    }

    fn click_at(at: egui::Pos2) -> Vec<egui::Event> {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        vec![egui::Event::PointerMoved(at), press(true), press(false)]
    }

    /// The text painted on the same line as `label` (a row of the page), right of it.
    fn on_row<'a>(texts: &'a [Painted], label: &str) -> Vec<&'a str> {
        let row = texts.iter().find(|t| t.text == label).unwrap_or_else(|| {
            panic!(
                "no row {label}: {:?}",
                texts.iter().map(|t| &t.text).collect::<Vec<_>>()
            )
        });
        texts
            .iter()
            .filter(|t| (t.at.y - row.at.y).abs() < 6.0 && t.at.x > row.at.x)
            .map(|t| t.text.as_str())
            .collect()
    }

    /// The text nearest under the row `label`, of those that begin where the row does.
    fn under_row<'a>(texts: &'a [Painted], label: &str) -> &'a str {
        let row = texts
            .iter()
            .find(|t| t.text == label)
            .expect("the row")
            .rect;
        texts
            .iter()
            .filter(|t| {
                t.rect.top() >= row.bottom() - 1.0 && (t.rect.left() - row.left()).abs() < 2.0
            })
            .min_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
            .map(|t| t.text.as_str())
            .expect("a text under the row")
    }

    /// No text of the page is painted over another.
    fn apart(texts: &[Painted]) {
        for (i, a) in texts.iter().enumerate() {
            for b in &texts[i + 1..] {
                let over = a.rect.intersect(b.rect);
                assert!(
                    over.width() <= 1.0 || over.height() <= 1.0,
                    "{:?} is painted over {:?}",
                    a.text,
                    b.text
                );
            }
        }
    }

    /// A download from the page is shown under its row, with a bar, and covers no column of the row, however long the
    /// name of its file is (the user's picture of 2026-12-13: it was painted over the licence).
    #[test]
    fn a_download_is_said_under_its_row_and_not_over_it() {
        let dir = crate::testkit::scratch("engine-list-download");
        let mut app = strata_app(&dir);
        app.list_card = CardProbe::Known(Some(24 * GB));
        app.open_catalog();
        let ctx = egui::Context::default();
        page(&mut app, &ctx, Vec::new());
        app.list_getting = Some(format!("strata-{FAMILY}-balanced"));
        app.download = Some(crate::jobs::Job::spawn_cancellable(
            "Qwen4-35B-A3B-Balanced.strata and 3 more files".into(),
            "Downloading",
            || {},
            |send, cancel| {
                send(crate::jobs::JobEvent::Progress {
                    downloaded: 3 * GB,
                    total: Some(12 * GB),
                });
                send(crate::jobs::JobEvent::Detail(
                    "Qwen4-35B-A3B-Balanced-with-a-name-that-goes-on-and-on.strata · 16 connections · 85.2 MB/s".into(),
                ));
                while !cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            },
        ));
        let began = std::time::Instant::now();
        while app.download.as_ref().is_some_and(|j| j.detail().is_none()) {
            assert!(began.elapsed() < std::time::Duration::from_secs(10));
            assert!(app.download.as_mut().unwrap().poll().is_none());
        }
        let texts = page(&mut app, &ctx, Vec::new());
        let row = on_row(&texts, "Balanced");
        assert!(
            row.contains(&"Apache-2.0") && row.contains(&"Cancel") && row.len() == 5,
            "the row keeps its words: {row:?}"
        );
        let under = under_row(&texts, "Balanced");
        assert!(
            under.starts_with("Downloading 3.0 GB of 12.0 GB · Qwen4-35B-A3B-Balanced"),
            "{under}"
        );
        apart(&texts);
        app.cancel_download();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_time_left_is_said_as_an_estimate() {
        let said = |seconds| left_words(std::time::Duration::from_secs(seconds));
        assert_eq!(said(0), "less than a minute left");
        assert_eq!(said(60), "less than a minute left");
        assert_eq!(said(61), "about 2 min left");
        assert_eq!(said(59 * 60), "about 59 min left");
        assert_eq!(said(59 * 60 + 1), "about 1 h 00 min left");
        assert_eq!(said(5 * 3600 + 1), "about 5 h 01 min left");
    }

    /// E71: Strata's page of Recommended is its list: one family under the words its packs share, each pack a row with
    /// what its files weigh and its licence; a download of what is missing, from the commit of each file into the
    /// family's folder; Get, Get the rest, Use and In use as its files are there or not; and Use chooses the pack.
    #[test]
    fn p3_e71_strata_s_page_lists_its_packs_with_get_and_use() {
        let dir = crate::testkit::scratch("e71");
        let mut app = strata_app(&dir);
        assert_eq!(app.engine, "strata");
        assert!(app.has_engine_list() && app.can_recommend());
        assert!(
            app.models_dir.ends_with("data/strata/models"),
            "{}",
            app.models_dir.display()
        );

        // the rows, from the configurations themselves
        let entries = app.engine_list();
        let engine = app.engine_doc().unwrap().clone();
        let families = families(&engine, &entries, &app.models_dir, app.values.map());
        // the models with builds of Strata's own first, then the others, in each kind the one with the most builds first; the
        // builds of every maker of Qwen3.8 Flash Next are one model
        let titles: Vec<&str> = families.iter().map(|f| f.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Qwen4 35B A3B",
                "Mistral 5 Nano",
                "Inkling 2 Mini",
                "Qwen3.8 Flash Next",
                "Muse Glimmer 1.5 30B",
                "Hy4.1 Flash",
                "Ornith 1.5 35B A3B",
                "Qwen3.6 35B A3B",
                "Swift 1.5"
            ]
        );
        let labels_of =
            |i: usize| -> Vec<&str> { families[i].rows.iter().map(|r| r.label.as_str()).collect() };
        assert_eq!(
            labels_of(7),
            [
                "UD-Q4_K_XL (Unsloth)",
                "UD-Q6_K_XL (Unsloth)",
                "Q8_0 (Unsloth)"
            ]
        );
        assert_eq!(labels_of(6)[0], "Q4_K_M (Ornith AI)");
        assert_eq!(
            labels_of(2),
            [
                "SQ-10",
                "SQ-15",
                "SQ-20",
                "GSQ-RCO-IQ3_S (ISTA-DASLab)",
                "UD-Q4_K_XL (Unsloth)"
            ]
        );
        let flash = labels_of(3);
        assert_eq!(flash.len(), 20, "{flash:?}");
        for label in [
            "Q2_0 (ISTA-DASLab)",
            "Coder IQ1_M (ISTA-DASLab)",
            "UD-Q4_K_XL (Unsloth)",
            "Gyro-S (agentionai)",
            "NVFP4 (Maximilian228)",
        ] {
            assert!(flash.contains(&label), "{label}: {flash:?}");
        }
        let rows = &families[0].rows;
        assert_eq!(rows.len(), 16);
        // Strata's own builds first, then each maker's, each smallest first
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels[..4],
            [
                "Compact",
                "Balanced",
                "Ultra",
                "GSQ-RCO-IQ2_S (ISTA-DASLab)"
            ]
        );
        assert_eq!(labels[15], "UD-Q8_K_XL (Unsloth)");
        let balanced = rows
            .iter()
            .find(|r| r.label == "Balanced")
            .expect("Balanced");
        assert!(rows.iter().any(|r| r.label == "UD-Q4_K_XL (Unsloth)"));
        assert!(rows
            .iter()
            .all(|r| r.licence.as_deref() == Some("Apache-2.0")));
        let entry = crate::configurations::entry(&app.registry, &balanced.id).unwrap();
        let sizes: u64 = entry
            .configuration
            .models
            .iter()
            .filter_map(|m| m.size)
            .sum();
        assert_eq!((balanced.total, balanced.missing), (sizes, sizes));
        let download = balanced.download.as_ref().expect("its files to get");
        assert_eq!(download.files.len(), 4);
        for (piece, pick) in download.files.iter().zip(&entry.configuration.models) {
            assert_eq!(piece.place.as_deref(), Some(FAMILY));
            assert_eq!(piece.size, pick.size);
            assert_eq!(piece.sha256, pick.sha256);
            assert!(
                piece.url.starts_with(
                    "https://huggingface.co/strata-engine/Qwen4-35B-A3B-Strata/resolve/"
                ) && piece.url.contains(pick.revision.as_deref().unwrap()),
                "{}",
                piece.url
            );
        }

        // Compact whole; Balanced has the files it shares with Compact and not its own main file
        let compact = "strata-qwen4-35b-a3b-compact";
        put_files(&app, compact, &[]);
        put_files(
            &app,
            "strata-qwen4-35b-a3b-balanced",
            &["Qwen4-35B-A3B-Balanced.strata"],
        );
        // a card of 24 GB and 32 GB of memory (the card is said here, so that no test asks the computer's own)
        app.list_card = CardProbe::Known(Some(24 * GB));
        app.total_ram_bytes = 32 * GB;
        app.open_catalog();
        let ctx = egui::Context::default();
        page(&mut app, &ctx, Vec::new());
        let texts = page(&mut app, &ctx, Vec::new());
        assert!(texts.iter().any(|t| t.text == "Qwen4 35B A3B"));
        assert!(texts.iter().any(|t| t.text == "Memory it needs"));
        // the memory each needs as Strata counts it: what a card of 24 GB and 32 GB of memory hold, and what not
        for (label, card, word) in [
            ("Compact", "17.6 GB", "fits"),
            ("Balanced", "26.6 GB", "fits"),
            ("UD-Q5_K_XL (Unsloth)", "29.9 GB", "fits"),
            ("UD-Q6_K_XL (Unsloth)", "32.3 GB", "slower"),
            ("UD-Q8_K_XL (Unsloth)", "41.7 GB", "slower"),
        ] {
            let row = on_row(&texts, label);
            assert!(
                row.contains(&card) && row.contains(&word),
                "{label}: {row:?}"
            );
        }
        assert!(texts.iter().any(|t| t
            .text
            .contains("checks it against the SHA-256 that Strata pins")));
        assert!(texts
            .iter()
            .any(|t| t.text == "Use the models of your own Strata app…"));
        // the other models are folded to their names, and open with a click on the line
        let on_page = |texts: &[Painted], words: &str| texts.iter().any(|t| t.text == words);
        for title in [
            "Hy4.1 Flash",
            "Inkling 2 Mini",
            "Qwen3.8 Flash Next",
            "Swift 1.5",
        ] {
            assert!(on_page(&texts, title), "{title}");
        }
        assert!(on_row(&texts, "Qwen3.8 Flash Next")
            .iter()
            .any(|t| t.starts_with("20 builds, ")));
        assert!(!on_page(&texts, "GSQ-RCO-IQ2_XXS (ISTA-DASLab)"));
        let hy4 = texts.iter().find(|t| t.text == "Hy4.1 Flash").unwrap().at;
        page(&mut app, &ctx, click_at(hy4));
        let opened = page(&mut app, &ctx, Vec::new());
        assert!(on_row(&opened, "GSQ-RCO-IQ2_XXS (ISTA-DASLab)").contains(&"Get"));
        // most of this build is kept in the memory, so the column says both
        assert!(
            on_row(&opened, "Q4_K_M (AngelSlim)").contains(&"16.0 GB + 119.3 GB"),
            "{:?}",
            on_row(&opened, "Q4_K_M (AngelSlim)")
        );
        let hy4 = opened.iter().find(|t| t.text == "Hy4.1 Flash").unwrap().at;
        page(&mut app, &ctx, click_at(hy4));
        let texts = page(&mut app, &ctx, Vec::new());
        assert!(!on_page(&texts, "GSQ-RCO-IQ2_XXS (ISTA-DASLab)") && on_page(&texts, "Compact"));
        let row = on_row(&texts, "UD-IQ4_XS (Unsloth)");
        assert!(
            row.contains(&"Get") && row.contains(&"Apache-2.0"),
            "{row:?}"
        );
        assert!(on_row(&texts, "Balanced").contains(&"Get the rest"));
        // every file is here and Strata has not prepared them: Prepare (C238 S3c)
        assert!(
            on_row(&texts, "Compact").contains(&"Prepare"),
            "{:?}",
            on_row(&texts, "Compact")
        );
        assert!(!on_row(&texts, "Compact").contains(&"Use"));
        // prepared with what it would be given now: Use, and the model is the run config Strata wrote
        let entry = quickai_runtime::configurations::entry(&app.registry, compact).unwrap();
        let given = app
            .prepare_command_for(&entry.configuration)
            .unwrap()
            .given();
        let data = std::path::PathBuf::from(&app.host_facts.data_dir);
        let config = data.join("strata/install/strata-qwen4-35b-a3b-compact.json");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "{}").unwrap();
        let record = quickai_runtime::prepare::record_path(&data, "strata", compact);
        std::fs::create_dir_all(record.parent().unwrap()).unwrap();
        std::fs::write(
            &record,
            serde_json::to_string(&quickai_runtime::prepare::Record {
                given,
                result: config.clone(),
                sha256: None,
            })
            .unwrap(),
        )
        .unwrap();
        let texts = page(&mut app, &ctx, Vec::new());
        assert!(on_row(&texts, "Compact").contains(&"Use"));

        // Use chooses it, and the row says so
        let use_at = {
            let label = texts.iter().find(|t| t.text == "Compact").unwrap().at.y;
            texts
                .iter()
                .find(|t| t.text == "Use" && (t.at.y - label).abs() < 6.0)
                .unwrap()
                .at
        };
        page(&mut app, &ctx, click_at(use_at));
        assert_eq!(app.configs.error, None);
        assert_eq!(app.configs.active, compact);
        let texts = page(&mut app, &ctx, Vec::new());
        assert!(on_row(&texts, "Compact").contains(&"In use"));

        // with no card Strata supports, the list says so and is there to read: Get does nothing
        app.host_facts.os = "linux".into();
        app.host_facts.arch = "x86_64".into();
        app.host_facts.gpu_vendors.clear();
        app.host_facts.gpu_targets.clear();
        app.host_facts.gpu_names.clear();
        let texts = page(&mut app, &ctx, Vec::new());
        assert!(texts
            .iter()
            .any(|t| t.text.starts_with("Strata cannot run on this computer.")));
        let row = texts
            .iter()
            .find(|t| t.text == "UD-IQ4_XS (Unsloth)")
            .unwrap()
            .at
            .y;
        let get = texts
            .iter()
            .find(|t| t.text == "Get" && (t.at.y - row).abs() < 6.0)
            .unwrap()
            .at;
        page(&mut app, &ctx, click_at(get));
        page(&mut app, &ctx, Vec::new());
        assert!(app.download.is_none() && app.list_getting.is_none());
        assert_eq!(
            app.models.get(app.selected).map(|m| m.path.clone()),
            Some(config),
            "the model selected is what Strata made of the files"
        );
        assert_eq!(app.active_needs_preparing(), None);
    }

    /// E75 (C238 S3c): Prepare on the page runs Strata's setup with QuickAI's service at its download addresses, its step
    /// is in the row while it goes, and the run config it names is kept and becomes the model when the pack is used.
    /// Start of a pack that was prepared with other values prepares it again first, then starts.
    #[cfg(unix)]
    #[test]
    fn p3_e75_prepare_on_the_page_runs_strata_s_setup_and_its_run_config_is_the_model() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testkit::scratch("e75-page");
        let mut app = strata_app(&dir);
        app.list_card = CardProbe::Known(None);
        let compact = format!("strata-{FAMILY}-compact");
        put_files(&app, &compact, &[]);
        // the stand-in for `strata install`: it says what it was given, takes its time, and writes a run config
        let bin = dir.join("terminal/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let said = dir.join("said");
        let script = format!(
            "#!/bin/sh\n[ \"$1\" = install ] || exit 2\necho \"$@\" > '{said}'\necho \"$HF_ENDPOINT\" >> '{said}'\n\
             echo '{{\"schema_version\":1,\"event\":\"step\",\"n\":1,\"title\":\"Making the pack\"}}'\nsleep 1\n\
             c=\"$STRATA_INSTALL_DIR/strata-qwen4-35b-a3b-compact.json\"\necho '{{}}' > \"$c\"\n\
             echo \"{{\\\"schema_version\\\":1,\\\"event\\\":\\\"done\\\",\\\"exit_code\\\":0,\\\"run_config\\\":\\\"$c\\\"}}\"\n",
            said = said.display()
        );
        let strata = bin.join("strata");
        std::fs::write(&strata, script).unwrap();
        std::fs::set_permissions(&strata, std::fs::Permissions::from_mode(0o755)).unwrap();
        app.binary = strata.clone();
        app.host_facts.binary = Some(strata.display().to_string());
        app.open_catalog();
        let ctx = egui::Context::default();
        page(&mut app, &ctx, Vec::new());
        let texts = page(&mut app, &ctx, Vec::new());
        let prepare_at = {
            let label = texts.iter().find(|t| t.text == "Compact").unwrap().at.y;
            texts
                .iter()
                .find(|t| t.text == "Prepare" && (t.at.y - label).abs() < 6.0)
                .unwrap_or_else(|| panic!("{:?}", on_row(&texts, "Compact")))
                .at
        };
        page(&mut app, &ctx, click_at(prepare_at));
        assert!(app.preparing.is_some(), "{:?}", app.prepare_failed);
        let texts = page(&mut app, &ctx, Vec::new());
        assert!(
            on_row(&texts, "Compact").contains(&"Cancel"),
            "{:?}",
            on_row(&texts, "Compact")
        );
        let began = std::time::Instant::now();
        while app.preparing.is_some() && began.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(50));
            app.poll_preparing(&ctx);
            if app
                .preparing
                .as_ref()
                .is_some_and(|p| p.job.detail().is_some())
            {
                let texts = page(&mut app, &ctx, Vec::new());
                assert_eq!(
                    under_row(&texts, "Compact"),
                    "Strata prepares the files · Making the pack"
                );
                apart(&texts);
            }
        }
        assert_eq!(app.prepare_failed, None);
        let given = std::fs::read_to_string(&said).unwrap();
        assert!(
            given.starts_with("install --family qwen4-35b-a3b --model Compact --yes --no-start"),
            "{given}"
        );
        assert!(given.contains("\nhttp://127.0.0.1:"), "{given}");
        let texts = page(&mut app, &ctx, Vec::new());
        assert!(
            on_row(&texts, "Compact").contains(&"Use"),
            "{:?}",
            on_row(&texts, "Compact")
        );
        let use_at = {
            let label = texts.iter().find(|t| t.text == "Compact").unwrap().at.y;
            texts
                .iter()
                .find(|t| t.text == "Use" && (t.at.y - label).abs() < 6.0)
                .unwrap()
                .at
        };
        page(&mut app, &ctx, click_at(use_at));
        assert_eq!(app.configs.active, compact);
        let config = std::path::PathBuf::from(&app.host_facts.data_dir)
            .join("strata/install/strata-qwen4-35b-a3b-compact.json");
        assert_eq!(
            app.models.get(app.selected).map(|m| m.path.clone()),
            Some(config)
        );
        assert_eq!(app.active_needs_preparing(), None);
        // the site chosen for downloads and searches makes no other model of the files
        app.values.set("download_source", "modelscope".to_string());
        assert_eq!(app.active_needs_preparing(), None);
        // another context does: Start prepares again before it starts
        app.values.set("context", "32768".to_string());
        assert_eq!(app.active_needs_preparing(), Some(compact.clone()));
        // (choosing the configuration looked for Strata's program again: the stand-in is no installed build)
        app.binary = strata.clone();
        app.host_facts.binary = Some(strata.display().to_string());
        app.start_selected(&ctx);
        assert!(
            app.preparing.as_ref().is_some_and(|p| p.start_after),
            "Start prepares first"
        );
        app.cancel_preparing();
        let began = std::time::Instant::now();
        while app.preparing.is_some() && began.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(50));
            app.poll_preparing(&ctx);
        }
        assert_eq!(
            app.prepare_failed, None,
            "a preparation cancelled is no failure"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// E87: why a download came to nothing is said on the page, over the list, where it is on the screen however long the list
    /// is, and no longer once the next one goes on.
    #[test]
    fn p3_e87_a_download_that_failed_is_said_over_the_list() {
        let dir = crate::testkit::scratch("e87-page");
        let mut app = strata_app(&dir);
        app.list_card = CardProbe::Known(None);
        app.open_catalog();
        let ctx = egui::Context::default();
        let why = "Download failed: its SHA-256 is not the one that was expected";
        app.catalog.note = Some(why.to_string());
        app.configs.error = Some("It could not be used.".to_string());
        page(&mut app, &ctx, Vec::new());
        let texts = page(&mut app, &ctx, Vec::new());
        let at = |words: &str| {
            texts
                .iter()
                .find(|t| t.text == words)
                .unwrap_or_else(|| panic!("no {words}"))
                .at
        };
        let first = at("Memory it needs");
        assert!(at(why).y < first.y && at("It could not be used.").y < first.y);
    }

    /// E86: the page says that an older Strata is installed than its list is made for, before anything is got; of the tested
    /// release, a newer one and a program of the person's own it says nothing.
    #[test]
    fn p3_e86_the_page_says_when_an_older_strata_is_installed_than_the_list_is_made_for() {
        let dir = crate::testkit::scratch("e86-page");
        let mut app = strata_app(&dir);
        app.list_card = CardProbe::Known(None);
        app.open_catalog();
        let engine = app.engine_doc().unwrap().clone();
        let tag = quickai_core::acquire::tested_tag(&engine)
            .unwrap()
            .to_string();
        let root = quickai_core::acquire::root_dir(&engine, &app.host_facts).unwrap();
        let root = Path::new(&root);
        let ctx = egui::Context::default();
        let mut says = |binary: std::path::PathBuf| -> Option<String> {
            app.binary = binary;
            page(&mut app, &ctx, Vec::new());
            page(&mut app, &ctx, Vec::new())
                .into_iter()
                .map(|t| t.text)
                .find(|t| t.contains("an older version is installed"))
        };
        let of = |label: &str| root.join(label).join("bin/strata");
        let said = says(of("v0.2.30-strata-control-0.1.79-linux-x86_64")).expect("it is said");
        assert!(
            said.contains(&format!("made for Strata {tag}"))
                && said.contains(&format!("Install {tag} in Settings")),
            "{said}"
        );
        assert_eq!(says(of(&format!("{tag}-strata-control-x"))), None);
        assert_eq!(says(of("v0.10.0-strata-control-x")), None);
        assert_eq!(says(dir.join("my-own/strata")), None);
    }

    /// E73: *Download from* on Strata's page is Hugging Face until the person chooses ModelScope there; the
    /// choice is kept in the settings, the note under the rows says where the files come from, and Get then fetches
    /// Unsloth's files from ModelScope and the others from Hugging Face.
    #[test]
    fn p3_e73_the_page_of_strata_s_models_chooses_where_the_files_come_from() {
        let dir = crate::testkit::scratch("e72-page");
        let mut app = strata_app(&dir);
        app.list_card = CardProbe::Known(None);
        app.open_catalog();
        let ctx = egui::Context::default();
        page(&mut app, &ctx, Vec::new());
        let texts = page(&mut app, &ctx, Vec::new());
        let at = |texts: &[Painted], words: &str| {
            texts
                .iter()
                .find(|t| t.text == words)
                .unwrap_or_else(|| {
                    panic!(
                        "no {words}: {:?}",
                        texts.iter().map(|t| &t.text).collect::<Vec<_>>()
                    )
                })
                .at
        };
        assert!(on_row(&texts, "Download from").contains(&"Hugging Face"));
        assert!(texts.iter().any(|t| t
            .text
            .starts_with("QuickAI downloads each file from huggingface.co")));
        let gets = |app: &App| {
            let engine = app.engine_doc().unwrap().clone();
            let families = families(
                &engine,
                &app.engine_list(),
                &app.models_dir,
                app.values.map(),
            );
            families[0]
                .rows
                .iter()
                .find(|r| r.label == "UD-IQ4_XS (Unsloth)")
                .and_then(|r| r.download.clone())
                .expect("its files to get")
        };
        assert!(gets(&app)
            .files
            .iter()
            .all(|p| p.url.starts_with("https://huggingface.co/")));

        // the person opens the choice and takes ModelScope
        page(&mut app, &ctx, click_at(at(&texts, "Hugging Face")));
        let open = page(&mut app, &ctx, Vec::new());
        page(
            &mut app,
            &ctx,
            click_at(at(&open, "ModelScope, for the files it has")),
        );
        let texts = page(&mut app, &ctx, Vec::new());
        assert_eq!(
            app.values.text("download_source"),
            Some("modelscope"),
            "the choice is the person's setting"
        );
        let saved = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        assert!(
            saved.contains("\"strata.download_source\": \"modelscope\""),
            "{saved}"
        );
        assert!(on_row(&texts, "Download from").contains(&"ModelScope, for the files it has"));
        assert!(
            texts.iter().any(|t| t.text.starts_with(
                "QuickAI downloads the files ModelScope has from www.modelscope.cn, and the others from huggingface.co"
            )),
            "{:?}",
            texts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        let mirrored = gets(&app);
        assert!(
            mirrored.files.iter().all(|p| p.url.starts_with(
                "https://www.modelscope.cn/models/unsloth/Qwen4-35B-A3B-GGUF/resolve/master/"
            )),
            "{:?}",
            mirrored.files.iter().map(|p| &p.url).collect::<Vec<_>>()
        );
        // and back
        page(
            &mut app,
            &ctx,
            click_at(at(&texts, "ModelScope, for the files it has")),
        );
        let open = page(&mut app, &ctx, Vec::new());
        let choices: Vec<&Painted> = open.iter().filter(|t| t.text == "Hugging Face").collect();
        page(
            &mut app,
            &ctx,
            click_at(choices.last().expect("the choice in the list").at),
        );
        assert_eq!(app.values.text("download_source"), Some("huggingface"));
        assert!(gets(&app)
            .files
            .iter()
            .all(|p| p.url.starts_with("https://huggingface.co/")));
    }

    #[test]
    fn the_general_page_counts_the_files_of_the_family_folders() {
        let dir = crate::testkit::scratch("files-in-places");
        let put = |path: &str, len: u64| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::File::create(path).unwrap().set_len(len).unwrap();
        };
        put("qwen4-35b-a3b/A.strata", 1000);
        put("qwen4-35b-a3b/B.gguf", 24);
        // a file that is still being got, a folder that is not a family's, and a folder inside one are not counted
        put("qwen4-35b-a3b/C.gguf.part", 5000);
        put("qwen4-35b-a3b/runs/x.json", 7);
        put("other/D.gguf", 9);
        assert_eq!(
            files_in_places(&dir, &["qwen4-35b-a3b".into(), "not-there".into()]),
            (2, 1024)
        );
        assert_eq!(files_in_places(&dir, &[]), (0, 0));
    }

    #[test]
    fn the_general_page_looks_in_every_folder_of_strata_s_list() {
        let dir = crate::testkit::scratch("places-of-strata");
        let app = strata_app(&dir);
        let engine = app.engine_doc().expect("Strata").clone();
        let places = places_of(&engine, &app.engine_list());
        assert_eq!(places[0], "qwen4-35b-a3b", "the document's folder first");
        for folder in [
            "qwen36-UD-Q4_K_XL",
            "qwen36-Q8_0",
            "ornith-1.5-35b-a3b-Q4_K_M",
        ] {
            assert!(places.iter().any(|p| p == folder), "{folder}: {places:?}");
        }
        // the folders of a ready-made pack, one in the other, and the models folder itself, where the picture reader that
        // the sizes of Qwen3.8 Flash Next share is
        for folder in [
            "Maximilian228--Qwen3.8-Flash-Next-NVFP4-GPTQ-Strata",
            "Maximilian228--Qwen3.8-Flash-Next-NVFP4-GPTQ-Strata/pack",
            "",
        ] {
            assert!(places.iter().any(|p| p == folder), "{folder}: {places:?}");
        }
        let once: BTreeSet<&String> = places.iter().collect();
        assert_eq!(places.len(), once.len(), "each folder once: {places:?}");
    }

    #[test]
    fn the_words_a_family_shares_are_said_once() {
        assert_eq!(
            shared_words(&[
                "Qwen4 35B A3B Balanced",
                "Qwen4 35B A3B UD-Q4_K_XL (Unsloth)"
            ]),
            "Qwen4 35B A3B"
        );
        assert_eq!(shared_words(&["Qwen4 35B A3B Balanced"]), "Qwen4 35B A3B");
        assert_eq!(shared_words(&["One", "Two"]), "");
    }

    #[test]
    fn the_licence_is_the_end_of_the_note() {
        assert_eq!(
            licence_of("Qwen4-35B-A3B, ... after the download. Licence: Apache-2.0.").as_deref(),
            Some("Apache-2.0")
        );
        assert_eq!(licence_of("No licence said."), None);
    }
}
