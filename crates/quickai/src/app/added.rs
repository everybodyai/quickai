//! Builds a person found themselves for an engine with a list of its own (Strata, C242): what Get does in *Add a model*
//! for such an engine. The engine's program is asked whether it runs the build, from the first bytes of its files
//! (`quickai_runtime::added`), before anything is downloaded; one it runs becomes a configuration of the engine's list,
//! under *Added by you*, and is downloaded and prepared as the others of the list are. One it does not run is said, with
//! the engine that may.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use eframe::egui;
use quickai_core::added::{configuration, in_list, Build, COMPUTER};
use quickai_core::lookup::present::Download;
use quickai_core::lookup::site::{read_link, Api, Linked};
use quickai_core::profile::{Configuration, ModelPick};
use quickai_core::registry::engine::LookupKind;
use quickai_runtime::added::{
    check, link_files, linked_build, local_build, site_of, Checking, Verdict,
};

use super::{theme, App};
use crate::configurations::{built_in_list, Entry, Origin};
use crate::jobs::{Job, JobEvent, CANCELLED};

/// What a check that ended says.
pub(super) enum Found {
    /// The engine's own list has it: that one is got.
    InList(String),
    /// The engine runs it, as this configuration. The owner of its repository goes with it.
    Runs(Box<Configuration>, Option<String>),
    Cannot(Cannot),
}

/// A model the engine does not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cannot {
    /// What it is called, and its repository.
    pub title: String,
    pub repo: Option<String>,
    pub why: String,
}

/// Where the build to add is.
enum Wanted {
    Build(Build),
    Link(Linked),
    File(PathBuf),
}

/// The files of the engine's own list by their repositories, of those whose model's name a look-up does not search for:
/// the engine runs those models in no other build (`Settings::only`).
fn only_listed(
    list: &[Entry],
    settings: &quickai_core::lookup::present::Settings,
) -> BTreeMap<String, Vec<String>> {
    let mut only: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for pick in list.iter().flat_map(|e| e.configuration.models.iter()) {
        let Some(repo) = pick
            .from
            .as_deref()
            .and_then(|f| f.strip_prefix("huggingface:"))
        else {
            continue;
        };
        let path = pick.path.as_deref().unwrap_or_else(|| pick.source.label());
        if !settings.named(repo, &[]) && path.to_ascii_lowercase().ends_with(".gguf") {
            only.entry(repo.to_string())
                .or_default()
                .push(path.to_string());
        }
    }
    only
}

/// Who made a build the person added, as its row says it.
pub(super) fn made_by(configuration: &Configuration) -> Option<String> {
    let added = configuration.meta.added.as_deref()?;
    Some(match added.split_once(':') {
        Some((_, repo)) => format!("by {}", repo.split('/').next().unwrap_or(repo)),
        None => "your own file".to_string(),
    })
}

/// The files of a build that are its own, and not shared with the list's (its picture reader, its draft layer).
fn own_files(configuration: &Configuration) -> impl Iterator<Item = &ModelPick> {
    configuration
        .models
        .iter()
        .filter(|m| m.role == "main" || m.role == "part")
}

impl App {
    /// Whether the engine in use runs only a few models and its program says which (`[models.check]`): what is found for
    /// it is checked before it is downloaded.
    pub(super) fn checks_models(&self) -> bool {
        self.engine_doc()
            .is_some_and(|e| quickai_core::models::check(e).is_some())
    }

    /// The look-up used now: of the site the person chose, when the engine has a choice of sites.
    pub(super) fn lookup_now(&self) -> Option<&quickai_core::registry::engine::CompiledLookup> {
        quickai_core::models::lookup_in_use(self.engine_doc()?, self.values.map())
    }

    /// `rules` with what only the engine's own list says of the look-up's results.
    pub(super) fn with_listed_files(&self, rules: &mut quickai_core::lookup::present::OwnedRules) {
        if !rules.settings.names.is_empty() {
            let list = built_in_list(&self.registry, &self.engine);
            rules.settings.only = only_listed(&list, &rules.settings);
        }
    }

    /// The places the engine's look-ups are at, for reading a link.
    fn sites(&self) -> Vec<(Api, String)> {
        self.engine_doc()
            .map(|e| {
                [Api::HuggingFace, Api::ModelScope]
                    .into_iter()
                    .map(|api| (api, site_of(e, api)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// What Enter in the box does with a link, for an engine whose models are checked. `false` for what is no link to one
    /// of the sites: the box goes on with it.
    pub(super) fn add_from_link(&mut self, text: &str, ctx: &egui::Context) -> bool {
        let sites = self.sites();
        let known: Vec<(Api, &str)> = sites.iter().map(|(a, s)| (*a, s.as_str())).collect();
        let Some(linked) = read_link(text, &known) else {
            return false;
        };
        // a site is asked only while it is the one chosen: a link to the other says so
        let chosen = self
            .lookup_now()
            .and_then(|l| l.kind.api())
            .unwrap_or(Api::HuggingFace);
        if linked.api != chosen {
            self.catalog.note = Some(format!(
                "This link is to {name}. Choose {name} in Search on to use it.",
                name = linked.api.name()
            ));
            return true;
        }
        match &linked.path {
            Some(path) if path.to_ascii_lowercase().ends_with(".gguf") => {
                self.start_adding(Wanted::Link(linked), ctx);
            }
            Some(path) => {
                self.catalog.note = Some(format!(
                    "{path} is not a GGUF file, the kind {} takes.",
                    self.engine_name()
                ));
            }
            None => self.start_lookup(ctx, &linked.repo),
        }
        true
    }

    /// The same with a file of this computer.
    pub(super) fn add_from_file(&mut self, path: &Path, ctx: &egui::Context) {
        self.start_adding(Wanted::File(path.to_path_buf()), ctx);
    }

    /// Get of a result of the look-up.
    pub(super) fn add_found(&mut self, download: &Download, ctx: &egui::Context) {
        let sites = self.sites();
        let known: Vec<(Api, &str)> = sites.iter().map(|(a, s)| (*a, s.as_str())).collect();
        let Some(mut build) = Build::of_download(download, &known) else {
            return;
        };
        // the licence its repository says is in the line of the result
        build.license = build.from.as_ref().and_then(|(_, repo)| {
            let entry = self.lookup.entries.iter().find(|e| &e.name == repo)?;
            entry
                .description
                .split(" · ")
                .find(|p| {
                    !p.is_empty()
                        && !p.starts_with("Quantized from ")
                        && !p.starts_with("Based on ")
                })
                .map(str::to_string)
        });
        self.start_adding(Wanted::Build(build), ctx);
    }

    /// Asks the engine's program about a build, in the background.
    fn start_adding(&mut self, wanted: Wanted, ctx: &egui::Context) {
        self.cannot_run = None;
        self.catalog.note = None;
        if self.adding.is_some() || self.download.is_some() || self.preparing.is_some() {
            self.catalog.note = Some("Wait for what is going to finish.".to_string());
            return;
        }
        let Some(engine) = self.engine_doc().cloned() else {
            return;
        };
        let Some(checks) = quickai_core::models::check(&engine).cloned() else {
            return;
        };
        let name = self.engine_name();
        let list: Vec<Entry> = built_in_list(&self.registry, &engine.id);
        if self.setup_in_use().is_some() {
            self.catalog.note = Some(format!(
                "A model can be added to {name}'s list on this computer only. On another computer, use one of the list."
            ));
            return;
        }
        // one of the engine's own list needs no program to say so
        if let Wanted::Build(build) = &wanted {
            if let Some(id) = listed_id(build, &list) {
                self.get_of_list(&id, ctx);
                return;
            }
        }
        if !self.binary.is_file() {
            self.catalog.note = Some(format!(
                "{name} is not installed here yet. Install it first: it says whether it can run a model."
            ));
            return;
        }
        let what = match &wanted {
            Wanted::Build(b) => b.name(),
            Wanted::Link(l) => l
                .path
                .as_deref()
                .and_then(|p| p.rsplit('/').next())
                .unwrap_or(&l.repo)
                .to_string(),
            Wanted::File(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        let site = match &wanted {
            Wanted::Link(l) => site_of(&engine, l.api),
            _ => String::new(),
        };
        let (engine_env, mkdir) =
            quickai_core::models::spawn_env_alone(&engine, &self.form_facts());
        let (binary, models_dir) = (self.binary.clone(), self.models_dir.clone());
        let wake = ctx.clone();
        self.push_log(format!("[quickai] Checking whether {name} can run {what}."));
        self.adding = Some(Job::spawn_cancellable(
            what,
            "Checking",
            move || wake.request_repaint(),
            move |send, cancel| {
                let found = (|| -> Result<Found, String> {
                    let mut build = match wanted {
                        Wanted::Build(build) => build,
                        Wanted::Link(linked) => linked_build(&linked, &site)?,
                        Wanted::File(path) => local_build(&path)?,
                    };
                    if let Some(id) = listed_id(&build, &list) {
                        return Ok(Found::InList(id));
                    }
                    let with = Checking {
                        check: &checks,
                        engine_name: &name,
                        binary: &binary,
                        engine_env: &engine_env,
                        mkdir: &mkdir,
                        beside: &models_dir,
                    };
                    let say = |text: &str| send(JobEvent::Detail(text.to_string()));
                    let cannot = |build: &Build, why: String| {
                        Found::Cannot(Cannot {
                            title: build.title(),
                            repo: build.from.as_ref().map(|(_, r)| r.clone()),
                            why,
                        })
                    };
                    let said = match check(&with, &mut build, &say, cancel)? {
                        Verdict::Cannot(why) => return Ok(cannot(&build, why)),
                        Verdict::Runs(said) => said,
                    };
                    let list: Vec<Configuration> =
                        list.iter().map(|e| e.configuration.clone()).collect();
                    let Some(made) =
                        configuration(&engine.id, &name, &checks, &list, &build, &said)
                    else {
                        return Ok(cannot(&build, checks.cannot.clone()));
                    };
                    if build.from.is_none() {
                        let into = made.models.first().and_then(|m| m.into.clone());
                        let folder = into.map_or(models_dir.clone(), |i| models_dir.join(i));
                        link_files(&build, &folder)?;
                    }
                    let owner = build.owner().map(str::to_string);
                    Ok(Found::Runs(Box::new(made), owner))
                })();
                send(match found {
                    Ok(found) => JobEvent::Done(found),
                    Err(why) => JobEvent::Failed(why),
                });
            },
        ));
    }

    /// Stops the check that is going.
    pub(super) fn cancel_adding(&mut self) {
        if let Some(job) = &self.adding {
            job.cancel();
        }
    }

    /// What the check found, once it has ended: the build is added to the list and got, or why it is not is said.
    pub(super) fn poll_adding(&mut self, ctx: &egui::Context) {
        let Some(mut job) = self.adding.take() else {
            return;
        };
        match job.poll() {
            None => self.adding = Some(job),
            Some(Err(why)) if why == CANCELLED => {
                self.push_log("[quickai] The check was cancelled.".to_string());
            }
            Some(Err(why)) => {
                self.push_log(format!("[quickai] {why}"));
                self.catalog.note = Some(why);
            }
            Some(Ok(Found::InList(id))) => self.get_of_list(&id, ctx),
            Some(Ok(Found::Cannot(cannot))) => {
                self.push_log(format!(
                    "[quickai] {} can't run {}: {}",
                    self.engine_name(),
                    cannot.title,
                    cannot.why
                ));
                self.lookup.open = false;
                self.cannot_run = Some(cannot);
            }
            Some(Ok(Found::Runs(made, owner))) => {
                // the same files added before are that build again
                let main = |c: &Configuration| {
                    c.models
                        .first()
                        .map(|m| (m.source.clone(), m.into.clone(), m.sha256.clone(), m.size))
                };
                let there = self
                    .engine_list()
                    .into_iter()
                    .find(|e| e.origin == Origin::Yours && main(&e.configuration) == main(&made));
                if let Some(entry) = there {
                    self.get_of_list(&entry.id, ctx);
                    return;
                }
                let host = self.host();
                match crate::configurations::add(
                    &self.config_dirs,
                    &self.registry,
                    *made,
                    owner.as_deref(),
                    &host,
                ) {
                    Ok(id) => {
                        self.reload_configurations();
                        self.get_of_list(&id, ctx);
                    }
                    Err(e) => self.catalog.note = Some(e.to_string()),
                }
            }
        }
    }

    /// Gets a configuration of the engine's list from *Add a model*: the page of the list is shown, where its row says
    /// how far along it is, and its files are downloaded and then prepared.
    fn get_of_list(&mut self, id: &str, ctx: &egui::Context) {
        let Some(entry) = crate::configurations::entry(&self.registry, id) else {
            return;
        };
        let Some(engine) = self.engine_doc().cloned() else {
            return;
        };
        self.add_model_open = false;
        self.lookup.open = false;
        self.model_input.clear();
        self.cannot_run = None;
        self.open_catalog();
        self.list_open = super::engine_list::title_of(
            &engine,
            &self.engine_list(),
            &self.models_dir,
            self.values.map(),
            id,
        );
        let row =
            super::engine_list::row_of(&engine, &entry, "", &self.models_dir, self.values.map());
        self.prepare_failed = None;
        self.list_getting = Some(id.to_string());
        if let Some(download) = row.download {
            self.fetch_files(download, ctx);
        }
    }

    /// Whether *Search on* is shown: the engine has a choice of where its models come from.
    pub(super) fn show_search_on(&mut self, ui: &mut egui::Ui) {
        let Some(engine) = self.engine_doc() else {
            return;
        };
        let Some(sources) = super::engine_list::sources_of(engine, self.values.map()) else {
            return;
        };
        if !self.checks_models() {
            return;
        }
        let names: Vec<(String, String)> = sources
            .options
            .iter()
            .map(|(id, _)| {
                let name = quickai_core::models::mirrors(engine)
                    .iter()
                    .find(|m| &m.id == id)
                    .map_or_else(|| "Hugging Face".to_string(), |m| m.name.clone());
                (id.clone(), name)
            })
            .collect();
        let busy = self.adding.is_some() || self.download.is_some();
        let lit = names.iter().position(|(id, _)| *id == sources.chosen);
        let mut chosen = None;
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(theme::muted("Search on")).on_hover_text(
                "The site that is searched and that the model is downloaded from: the same choice as Download from on \
                 the page of the list. ModelScope is contacted only while it is chosen, and your Hugging Face login is \
                 never sent to it.",
            );
            ui.scope(|ui| {
                ui.set_max_width(208.0);
                let cells: Vec<(&str, f32, bool)> =
                    names.iter().map(|(_, n)| (n.as_str(), 1.0, true)).collect();
                ui.add_enabled_ui(!busy, |ui| {
                    chosen = super::graphics::segments_of(ui, &cells, lit, 28.0);
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(theme::muted(format!(
                    "Models {} can run",
                    self.engine_name()
                )));
            });
        });
        if let Some(i) = chosen {
            self.values.set(&sources.field, names[i].0.clone());
            self.save_settings();
            self.catalog.note = None;
            // what is on show is of the site that was chosen before
            if self.lookup.open {
                let words = self.lookup.words.clone();
                self.start_lookup(ui.ctx(), &words);
            }
        }
    }

    /// The check that is going, with its Cancel; or the model the engine cannot run, with the way to one that may.
    pub(super) fn show_adding(&mut self, ui: &mut egui::Ui) {
        let mut cancel = false;
        if let Some(job) = &self.adding {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0));
                let doing = job.detail().unwrap_or("Checking").to_string();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    cancel = ui.small_button("Cancel").clicked();
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(theme::muted(format!(
                                "Checking {}. Nothing is downloaded yet.",
                                job.label
                            )))
                            .truncate(),
                        )
                        .on_hover_text(doing);
                    });
                });
            });
        }
        if cancel {
            self.cancel_adding();
        }
        let Some(cannot) = self.cannot_run.clone() else {
            return;
        };
        let p = theme::palette();
        let name = self.engine_name();
        let other = self.engine_of_any_model();
        let mut open = false;
        ui.add_space(10.0);
        egui::Frame::new()
            .fill(p.card)
            .stroke(egui::Stroke::new(1.0, p.line))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    egui::RichText::new(format!("{name} can't run {}", cannot.title))
                        .family(theme::semibold(ui))
                        .color(p.text),
                );
                let may = other
                    .as_ref()
                    .filter(|_| cannot.repo.is_some())
                    .map_or(String::new(), |(_, other)| {
                        format!(" {other} runs most GGUF models, so it may run this one.")
                    });
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("{}{may} Nothing was downloaded.", cannot.why))
                            .color(p.body),
                    )
                    .wrap(),
                );
                if let (Some((_, other)), Some(_)) = (&other, &cannot.repo) {
                    ui.add_space(4.0);
                    open = ui
                        .add_enabled(
                            !self.engine_locked(),
                            egui::Button::new(format!("Open it in {other}")),
                        )
                        .on_hover_text(format!(
                            "Changes the engine to {other} and looks this model up there."
                        ))
                        .on_disabled_hover_text(format!("Stop {name} first."))
                        .clicked();
                }
            });
        if let (true, Some((id, _)), Some(repo)) = (open, other, cannot.repo) {
            self.cannot_run = None;
            self.add_model_open = false;
            self.switch_engine(&id);
            if self.engine == id {
                self.view = super::MainView::Model;
                self.search_online(&repo, ui.ctx());
            }
        }
    }

    /// The engine that takes any GGUF model of Hugging Face (llama.cpp), and its name.
    fn engine_of_any_model(&self) -> Option<(String, String)> {
        self.registry
            .engine_map()
            .values()
            .find(|e| {
                e.id != self.engine
                    && quickai_core::models::check(e).is_none()
                    && quickai_core::models::lookups(e).iter().any(|l| {
                        matches!(&l.kind, LookupKind::HuggingFace { pipelines, read, .. }
                            if pipelines.is_empty() && read.names.is_empty())
                    })
            })
            .map(|e| (e.id.clone(), e.doc.engine.name.clone()))
    }

    /// What the page asks before it removes a build the person added.
    pub(super) fn ask_to_remove_added(&mut self, id: &str) {
        let Some(entry) = crate::configurations::entry(&self.registry, id)
            .filter(|e| e.origin == Origin::Yours && e.list.is_some())
        else {
            return;
        };
        self.pending_delete = Some(super::PendingDelete::Added {
            id: entry.id,
            name: entry.name,
            own: entry.configuration.meta.added.as_deref() == Some(COMPUTER),
        });
        self.delete_of_companion = false;
        self.delete_asked_in_window = true;
    }

    /// Removes a build the person added: its place in the list, its own files (a file of theirs elsewhere on the computer
    /// stays: only the link to it goes) and what the engine's program made of them. The files it shares with builds of
    /// the list stay.
    pub(super) fn remove_added(&mut self, id: &str) {
        let Some(entry) = crate::configurations::entry(&self.registry, id) else {
            return;
        };
        if let Err(e) = crate::configurations::delete(&self.config_dirs, &self.registry, id) {
            self.push_log(format!("Could not remove {}: {e}", entry.name));
            return;
        }
        let engine = entry.configuration.engine.clone();
        let data = PathBuf::from(&self.host_facts.data_dir);
        let mut gone: Vec<PathBuf> = own_files(&entry.configuration)
            .map(|pick| {
                let folder = match pick.into.as_deref() {
                    Some(into) => self.models_dir.join(into),
                    None => self.models_dir.clone(),
                };
                folder.join(pick.source.label())
            })
            .collect();
        for file in gone.clone() {
            let mut part = file.into_os_string();
            part.push(".part");
            gone.push(PathBuf::from(part));
        }
        gone.extend(quickai_runtime::prepare::prepared_once(&data, &engine, id));
        gone.push(quickai_runtime::prepare::record_path(&data, &engine, id));
        for path in gone {
            if std::fs::symlink_metadata(&path).is_ok() {
                if let Err(e) = std::fs::remove_file(&path) {
                    self.push_log(format!("Could not delete {}: {e}", path.display()));
                }
            }
        }
        let mut stored = self.settings_now();
        if crate::configurations::forget_if_active(&mut stored, id) {
            self.write_settings(&stored);
            self.stored = stored;
            self.configs.active = crate::configurations::DEFAULT_ID.to_string();
        }
        self.push_log(format!("Removed {}.", entry.name));
        self.reload_configurations();
        self.rescan_models();
    }
}

/// The id of the configuration of the engine's list that is this build.
fn listed_id(build: &Build, list: &[Entry]) -> Option<String> {
    list.iter()
        .find(|e| in_list(build, std::slice::from_ref(&e.configuration)).is_some())
        .map(|e| e.id.clone())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::config::{build_registry, ConfigDirs};
    use crate::gpu::GpuVendor;
    use crate::settings::Settings;
    use crate::testkit::mini_http::{MiniServer, Request};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    const REPO: &str = "AtomicChat/Inkling-2-Mini-GGUF";
    const FILE: &str = "Inkling-2-Mini-AD-IQ3_XXS.gguf";
    const BIG: &str = "Inkling-2-Mini-Huge-Q4_K_M.gguf";

    /// A small GGUF file of this layout.
    fn gguf(architecture: &str, blocks: u32, width: u32) -> Vec<u8> {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend(3u64.to_le_bytes());
        let mut text = (architecture.len() as u64).to_le_bytes().to_vec();
        text.extend(architecture.as_bytes());
        for (key, kind, value) in [
            ("general.architecture".to_string(), 8u32, text),
            (
                format!("{architecture}.block_count"),
                4,
                blocks.to_le_bytes().to_vec(),
            ),
            (
                format!("{architecture}.embedding_length"),
                4,
                width.to_le_bytes().to_vec(),
            ),
        ] {
            b.extend((key.len() as u64).to_le_bytes());
            b.extend(key.as_bytes());
            b.extend(kind.to_le_bytes());
            b.extend(value);
        }
        b.resize(20_000, 7);
        b
    }

    /// A site with one repository of a build Strata runs and of one it does not, and one of another model. It speaks as
    /// Hugging Face does, and writes down what it was asked.
    fn site() -> (MiniServer, String, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let server = MiniServer::start(None, move |request: &Request, resp| {
            let range = request.header("range").unwrap_or("").to_string();
            seen.lock()
                .unwrap()
                .push(format!("{} {range}", request.path));
            let file = |name: &str| -> Option<Vec<u8>> {
                Some(match name {
                    FILE => gguf("inkling2", 24, 2304),
                    BIG => gguf("inkling2", 48, 4608),
                    _ => return None,
                })
            };
            let route = request.route().to_string();
            if route == "/api/models" {
                resp.json(
                    200,
                    &serde_json::json!([{"id": REPO, "downloads": 900, "likes": 1, "tags": ["gguf", "license:apache-2.0"]},
                        {"id": "c/Llama-9-8B-GGUF", "downloads": 5000, "tags": ["gguf"]}]),
                    "application/json",
                );
            } else if route == format!("/api/models/{REPO}") {
                let siblings: Vec<_> = [FILE, BIG]
                    .iter()
                    .map(|f| {
                        let bytes = file(f).unwrap();
                        serde_json::json!({"rfilename": f, "size": bytes.len(),
                            "lfs": {"sha256": crate::testkit::fake_hub::sha256_hex(&bytes), "size": bytes.len()}})
                    })
                    .collect();
                resp.json(
                    200,
                    &serde_json::json!({"id": REPO, "tags": ["gguf"], "siblings": siblings}),
                    "application/json",
                );
            } else if route == "/api/models/c/Llama-9-8B-GGUF" {
                resp.json(
                    200,
                    &serde_json::json!({"id": "c/Llama-9-8B-GGUF", "tags": ["gguf"], "siblings": []}),
                    "application/json",
                );
            } else if let Some(bytes) = route.rsplit('/').next().and_then(file) {
                let ends = range.strip_prefix("bytes=").and_then(|r| r.split_once('-'));
                match ends {
                    Some((from, to)) => {
                        let from: usize = from.parse().unwrap();
                        let to = to
                            .parse::<usize>()
                            .map_or(bytes.len(), |n| n + 1)
                            .min(bytes.len());
                        resp.status(206).header(
                            "Content-Range",
                            &format!("bytes {from}-{}/{}", to - 1, bytes.len()),
                        );
                        resp.send(&bytes[from..to]);
                    }
                    None => resp.send(&bytes),
                }
            } else {
                resp.status(404);
                resp.send(b"");
            }
        })
        .unwrap();
        let url = format!("http://127.0.0.1:{}", server.port());
        (server, url, asked)
    }

    /// An application with Strata chosen, its look-ups at `url`, and a stand-in for its program that knows the layout of
    /// Inkling 2 Mini and prepares it.
    fn app_at(dir: &Path, url: &str) -> App {
        let dirs = ConfigDirs {
            user: Some(dir.join("cfg")),
            ..Default::default()
        };
        std::fs::create_dir_all(dir.join("cfg/engines")).unwrap();
        std::fs::write(
            dir.join("cfg/engines/strata.toml"),
            format!(
                "schema = 1\nkind = \"engine\"\nid = \"strata\"\n[[models.lookup]]\nid = \"huggingface\"\nuse = \
                 \"huggingface_gguf\"\nsite = \"{url}\"\n"
            ),
        )
        .unwrap();
        let mut settings = Settings::default();
        settings.set_chosen_engine("strata");
        let mut app = App::build_in(
            settings,
            build_registry(&dirs),
            64 << 30,
            vec![GpuVendor::Nvidia],
            Some(dir.join("settings.json")),
            Some(dir.join("data").display().to_string()),
        );
        app.config_dirs = dirs;
        give_program(&mut app, dir);
        app
    }

    fn give_program(app: &mut App, dir: &Path) {
        let script = crate::testkit::procs::write_script(
            dir,
            "strata",
            "if [ \"$1\" = models ]; then\n\
             echo '{\"ok\":true,\"plan\":{\"candidate_selection\":{\"family\":\"inkling-2-mini\",\"model\":\"SQ-15\"}}}'\n\
             exit 0\nfi\n\
             echo \"$@\" > \"$0.said\"\n\
             c=\"$STRATA_INSTALL_DIR/strata-inkling-2-mini-custom-x.json\"\necho '{}' > \"$c\"\n\
             echo \"{\\\"schema_version\\\":1,\\\"event\\\":\\\"done\\\",\\\"exit_code\\\":0,\\\"run_config\\\":\\\"$c\\\"}\"",
        );
        app.host_facts.binary = Some(script.display().to_string());
        app.binary = script;
    }

    /// The words one frame of Add a model or of the page of the list shows, with where each is.
    fn frame(
        app: &mut App,
        ctx: &egui::Context,
        window: bool,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Pos2)> {
        fn walk(shape: &egui::epaint::Shape, into: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, into)),
                egui::epaint::Shape::Text(t) => into.push((
                    t.galley.text().to_string(),
                    t.pos + t.galley.rect.center().to_vec2(),
                )),
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(760.0, 1500.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                if window {
                    app.show_add_model_body(ui);
                } else {
                    app.show_catalog_page(ui);
                    app.show_confirm_delete_modal(ui.ctx());
                }
            });
        });
        output.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut texts);
        }
        texts
    }

    fn click(app: &mut App, ctx: &egui::Context, window: bool, words: &str) {
        frame(app, ctx, window, Vec::new());
        let texts = frame(app, ctx, window, Vec::new());
        let at = texts
            .iter()
            .find(|(t, _)| t == words)
            .unwrap_or_else(|| panic!("no {words}: {:?}", said(&texts)))
            .1;
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        frame(
            app,
            ctx,
            window,
            vec![egui::Event::PointerMoved(at), press(true), press(false)],
        );
    }

    fn said(texts: &[(String, egui::Pos2)]) -> Vec<&str> {
        texts.iter().map(|(t, _)| t.as_str()).collect()
    }

    fn until(app: &mut App, ctx: &egui::Context, what: &str, done: impl Fn(&App) -> bool) {
        let began = Instant::now();
        while !done(app) {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "waited for {what}"
            );
            std::thread::sleep(Duration::from_millis(20));
            app.poll_lookup();
            app.poll_adding(ctx);
            app.poll_download();
            app.poll_preparing(ctx);
        }
    }

    /// E84 (C242): a build that is not in Strata's list is found in Add a model, checked, put in the list as the
    /// person's own, downloaded, prepared with its own file and name, and removed again with its files.
    #[test]
    fn p3_e84_a_build_found_online_is_checked_then_added_downloaded_prepared_and_removed() {
        let dir = crate::testkit::scratch("e84-added");
        let (_server, url, asked) = site();
        let mut app = app_at(&dir, &url);
        let ctx = egui::Context::default();
        // the files Strata's own builds of the model share are here
        let folder = app.models_dir.join("inkling-2-mini");
        std::fs::create_dir_all(&folder).unwrap();
        let base =
            crate::configurations::entry(&app.registry, "strata-inkling-2-mini-sq-15").unwrap();
        for pick in &base.configuration.models[1..] {
            crate::testkit::files::hollow(&folder.join(pick.source.label()), pick.size.unwrap());
        }

        // from the page of the list
        app.open_catalog();
        click(
            &mut app,
            &ctx,
            false,
            "Not in this list? Search Hugging Face ›",
        );
        assert!(app.add_model_open && app.lookup.open);
        until(&mut app, &ctx, "the search", |a| !a.lookup.running());
        let texts = frame(&mut app, &ctx, true, Vec::new());
        let words = said(&texts);
        for expected in [
            "Search on",
            "Hugging Face",
            "ModelScope",
            "Models Strata can run",
        ] {
            assert!(words.contains(&expected), "{expected}: {words:?}");
        }
        assert!(!words.iter().any(|w| w.contains("Llama")), "{words:?}");
        assert_eq!(app.lookup.entries.len(), 1);

        // a link to one file of it: the program says yes, and it is downloaded
        app.model_input = format!("{url}/{REPO}/blob/main/{FILE}");
        app.submit_file_box(&ctx);
        assert!(app.adding.is_some(), "{:?}", app.catalog.note);
        until(&mut app, &ctx, "the check", |a| a.adding.is_none());
        assert_eq!(app.catalog.note, None);
        assert!(!app.add_model_open && app.catalog.open);
        let id = app.list_getting.clone().expect("it is being got");
        until(&mut app, &ctx, "the download", |a| a.download.is_none());
        let stored = folder.join(format!("AtomicChat--{FILE}"));
        assert_eq!(std::fs::read(&stored).unwrap(), gguf("inkling2", 24, 2304));
        // it was looked at before it was downloaded
        let first = asked
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.contains("/resolve/"))
            .cloned()
            .unwrap();
        assert!(first.contains("bytes=0-"), "{first}");

        // on the page, on top, by its full name; prepared at once, with its own file and name
        frame(&mut app, &ctx, false, Vec::new());
        until(&mut app, &ctx, "the preparation", |a| a.preparing.is_none());
        assert_eq!(app.prepare_failed, None);
        let given = std::fs::read_to_string(dir.join("strata.said")).unwrap();
        assert!(
            given.contains(&format!("--gguf-dir {}", stored.display()))
                && given.contains("--custom-label Inkling 2 Mini AD-IQ3_XXS (AtomicChat)")
                && given.contains("--family inkling-2-mini --model SQ-15"),
            "{given}"
        );
        let texts = frame(&mut app, &ctx, false, Vec::new());
        let words = said(&texts);
        let at = |w: &str| words.iter().position(|t| *t == w);
        let (added, own) = (at("Added by you"), at("Qwen4 35B A3B"));
        assert!(added.is_some() && added < own, "{words:?}");
        assert!(at("Inkling 2 Mini · AD-IQ3_XXS").is_some(), "{words:?}");
        assert!(
            at("by AtomicChat · not tested by Strata").is_some(),
            "{words:?}"
        );
        assert!(at("Use").is_some(), "{words:?}");

        // the same link again is the same entry
        app.model_input = format!("{url}/{REPO}/blob/main/{FILE}");
        app.submit_file_box(&ctx);
        until(&mut app, &ctx, "the check again", |a| a.adding.is_none());
        let yours = |a: &App| {
            a.engine_list()
                .iter()
                .filter(|e| e.origin == Origin::Yours)
                .count()
        };
        assert_eq!(yours(&app), 1);

        // Remove: its own file goes, those it shares stay
        app.ask_to_remove_added(&id);
        assert!(app.pending_delete.is_some() && app.delete_asked_in_window);
        app.pending_delete = None;
        app.remove_added(&id);
        assert_eq!(yours(&app), 0);
        assert!(!stored.exists());
        assert!(folder
            .join(base.configuration.models[1].source.label())
            .exists());
        assert!(!PathBuf::from(&app.host_facts.data_dir)
            .join("strata/install/strata-inkling-2-mini-custom-x.json")
            .exists());
    }

    /// E85 (C242): what Strata does not run is said before anything is downloaded, with the engine that may; the other
    /// site is asked only once it is chosen.
    #[test]
    fn p3_e85_a_model_strata_cannot_run_is_said_and_opened_in_llama_cpp_and_a_site_is_chosen_first()
    {
        let dir = crate::testkit::scratch("e85-cannot");
        let (_server, url, asked) = site();
        let mut app = app_at(&dir, &url);
        let ctx = egui::Context::default();
        app.open_add_model();
        // a layout Strata does not run, of a name it does
        app.model_input = format!("{url}/{REPO}/resolve/main/{BIG}");
        app.submit_file_box(&ctx);
        until(&mut app, &ctx, "the check", |a| a.adding.is_none());
        let cannot = app.cannot_run.clone().expect("it says so");
        assert_eq!(cannot.repo.as_deref(), Some(REPO));
        assert!(app.download.is_none() && app.list_getting.is_none());
        assert!(!app.models_dir.join("inkling-2-mini").exists());

        // a repository of another model, by its name
        app.start_lookup(&ctx, "c/Llama-9-8B-GGUF");
        until(&mut app, &ctx, "the look-up", |a| !a.lookup.running());
        let texts = frame(&mut app, &ctx, true, Vec::new());
        let words = said(&texts).join("\n");
        for expected in [
            "Strata can't run Llama 9 8B",
            "llama.cpp runs most GGUF models, so it may run this one. Nothing was downloaded.",
            "Open it in llama.cpp",
        ] {
            assert!(words.contains(expected), "{expected}: {words}");
        }

        // a link to the site that is not chosen: said, and nothing is asked
        let before = asked.lock().unwrap().len();
        app.model_input = format!("https://www.modelscope.cn/models/{REPO}/resolve/master/{FILE}");
        app.submit_file_box(&ctx);
        assert_eq!(
            app.catalog.note.as_deref(),
            Some("This link is to ModelScope. Choose ModelScope in Search on to use it.")
        );
        assert!(app.adding.is_none());
        assert_eq!(asked.lock().unwrap().len(), before);
        app.model_input = "https://example.com/model.gguf".into();
        app.submit_file_box(&ctx);
        assert!(app
            .catalog
            .note
            .as_deref()
            .is_some_and(|n| n.starts_with("Paste a link to Hugging Face or ModelScope")));
        assert!(app.download.is_none());

        // chosen, the look-up is ModelScope's; and back
        app.lookup.open = false;
        click(&mut app, &ctx, true, "ModelScope");
        assert_eq!(
            app.lookup_now().and_then(|l| l.kind.api()),
            Some(Api::ModelScope)
        );
        click(&mut app, &ctx, true, "Hugging Face");
        assert_eq!(
            app.lookup_now().and_then(|l| l.kind.api()),
            Some(Api::HuggingFace)
        );

        // the way to llama.cpp takes the engine there
        app.start_lookup(&ctx, "c/Llama-9-8B-GGUF");
        until(&mut app, &ctx, "the look-up", |a| !a.lookup.running());
        // (its look-up is of the real site: the button only)
        assert_eq!(
            app.engine_of_any_model(),
            Some(("llamacpp".into(), "llama.cpp".into()))
        );
    }

    /// Without the engine's program nothing can be asked, and it says so.
    #[test]
    fn a_build_is_not_looked_at_without_strata() {
        let dir = crate::testkit::scratch("added-none");
        let (_server, url, _) = site();
        let mut app = app_at(&dir, &url);
        app.binary = dir.join("nothing");
        app.model_input = format!("{url}/{REPO}/resolve/main/{FILE}");
        app.submit_file_box(&egui::Context::default());
        assert!(app.adding.is_none());
        assert!(app
            .catalog
            .note
            .as_deref()
            .is_some_and(|n| n.contains("not installed here yet")));
    }
}
