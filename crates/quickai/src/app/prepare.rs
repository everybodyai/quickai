//! Preparing a model of an engine's list in the window (C238 S3c): once every file of a Strata pack is here, Strata's
//! setup makes what `strata serve` runs from them, with QuickAI's service of files at its download addresses
//! (`quickai_runtime::prepare`). It starts by itself when Get has brought the last file, from *Prepare* on the page of
//! the engine's models, and from Start when the pack in use was prepared with other values (a context, the pictures);
//! its steps show in the row, and what it names is the model the engine runs, selected in the list.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eframe::egui;
use quickai_core::models::PrepareCommand;
use quickai_core::profile::{Configuration, ModelSource};
use quickai_core::value::Value;
use quickai_runtime::prepare::hub::{Hub, HubFile, Upstream, HUGGING_FACE};

use super::App;
use crate::jobs::Job;

/// A preparation that is going.
pub(super) struct Preparing {
    /// The configuration it is of.
    pub id: String,
    pub job: Job<PathBuf>,
    pub cancel: Arc<AtomicBool>,
    /// Start the model once it is prepared (it was Start that asked).
    pub start_after: bool,
}

impl App {
    /// The values a configuration of the engine's list runs with here: the person's, the configuration's over them, and
    /// the folder the engine's models are in.
    fn values_with(
        &self,
        configuration: &Configuration,
    ) -> std::collections::BTreeMap<String, Value> {
        let mut values = self.values.map().clone();
        for (key, value) in &configuration.values {
            values.insert(key.clone(), value.clone());
        }
        values.insert(
            format!("{}.models_dir", configuration.engine),
            Value::from(self.models_dir.display().to_string()),
        );
        values
    }

    /// The preparation the configuration needs on this computer, filled in; `None` when its engine prepares nothing or
    /// it is not one of the engine's list.
    pub(super) fn prepare_command_for(
        &self,
        configuration: &Configuration,
    ) -> Option<PrepareCommand> {
        let engine = self.registry.engine(&configuration.engine)?;
        quickai_core::models::prepare_command(
            engine,
            &self.values_with(configuration),
            &self.form_facts(),
        )
    }

    /// What the engine runs for the configuration, when it was prepared with what it would be given now.
    pub(super) fn prepared_for(&self, configuration: &Configuration) -> Option<PathBuf> {
        let command = self.prepare_command_for(configuration)?;
        quickai_runtime::prepare::prepared(
            std::path::Path::new(&self.host_facts.data_dir),
            &configuration.engine,
            &configuration.id,
            &command.given(),
        )
    }

    /// Whether the configuration in use is one the engine's program prepares and has not prepared for what it would be
    /// given now: Start prepares it first.
    pub(super) fn active_needs_preparing(&self) -> Option<String> {
        if self.remote_in_use().is_some() || self.configs.active.is_empty() {
            return None;
        }
        let entry = quickai_runtime::configurations::entry(&self.registry, &self.configs.active)?;
        if entry.configuration.engine != self.engine {
            return None;
        }
        self.prepare_command_for(&entry.configuration)?;
        self.prepared_for(&entry.configuration)
            .is_none()
            .then(|| entry.id.clone())
    }

    /// Starts the preparation of the configuration `id`.
    pub(super) fn start_preparing(&mut self, id: &str, start_after: bool, ctx: &egui::Context) {
        self.prepare_failed = None;
        if self.preparing.is_some() {
            return;
        }
        let Some(entry) = quickai_runtime::configurations::entry(&self.registry, id) else {
            return;
        };
        let configuration = entry.configuration.clone();
        let Some(engine) = self.registry.engine(&configuration.engine).cloned() else {
            return;
        };
        let Some(command) = self.prepare_command_for(&configuration) else {
            return;
        };
        if !self.binary.is_file() {
            self.prepare_failed = Some((
                id.to_string(),
                format!("{} is not installed here.", engine.doc.engine.name),
            ));
            return;
        }
        let values = self.values_with(&configuration);
        let models_dir = self.models_dir.clone();
        let files: Vec<HubFile> = configuration
            .models
            .iter()
            .filter_map(|pick| {
                let ModelSource::File { name } = &pick.source else {
                    return None;
                };
                let repo = pick
                    .from
                    .as_deref()?
                    .strip_prefix("huggingface:")?
                    .to_string();
                let folder = match pick.into.as_deref() {
                    Some(place) => models_dir.join(place),
                    None => models_dir.clone(),
                };
                Some(HubFile {
                    repo,
                    path: pick.path.clone().unwrap_or_else(|| name.clone()),
                    local: folder.join(name),
                })
            })
            .collect();
        let mirrors = quickai_core::models::mirrors(&engine).to_vec();
        let chosen = mirrors
            .iter()
            .find(|m| {
                values
                    .get(&format!("{}.{}", engine.id, m.field))
                    .and_then(Value::as_str)
                    == Some(m.id.as_str())
            })
            .map(|m| m.id.clone());
        let data = PathBuf::from(&self.host_facts.data_dir);
        let upstream = Upstream {
            hugging_face: HUGGING_FACE.to_string(),
            mirrors,
            chosen,
            // the window sends no login, as its downloads do not
            with: quickai_runtime::downloader::FetchWith {
                connections: self.stored.download_connections(),
                ..Default::default()
            },
            cache: data.join("prepared").join(&engine.id).join("fetched"),
        };
        let hub = match Hub::start(files, upstream) {
            Ok(hub) => hub,
            Err(e) => {
                self.prepare_failed = Some((
                    id.to_string(),
                    format!("QuickAI's service of files could not start: {e}"),
                ));
                return;
            }
        };
        let (engine_env, mkdir) =
            quickai_core::models::spawn_env_alone(&engine, &self.form_facts());
        let binary = self.binary.clone();
        let engine_id = engine.id.clone();
        let configuration_id = configuration.id.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        let wake = ctx.clone();
        self.push_log(format!(
            "[quickai] {} for {}: {} {}",
            command.label,
            entry.name,
            binary.display(),
            command.args.join(" ")
        ));
        let job = Job::spawn_cancellable(
            command.label.clone(),
            "Preparing",
            move || wake.request_repaint(),
            move |send, _| {
                let run = quickai_runtime::prepare::Run {
                    engine: &engine_id,
                    configuration: &configuration_id,
                    binary: &binary,
                    command: &command,
                    engine_env: &engine_env,
                    mkdir: &mkdir,
                    data_dir: &data,
                    hub: Some(&hub),
                };
                match quickai_runtime::prepare::run(&run, &send, &cancelled) {
                    Ok(result) => send(crate::jobs::JobEvent::Done(result)),
                    Err(e) => send(crate::jobs::JobEvent::Failed(e)),
                }
            },
        );
        self.preparing = Some(Preparing {
            id: id.to_string(),
            job,
            cancel,
            start_after,
        });
    }

    /// Stops the preparation that is going.
    pub(super) fn cancel_preparing(&mut self) {
        if let Some(p) = &self.preparing {
            p.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Gathers what the preparation said, and when it ends selects what it named (and starts it, when Start asked).
    pub(super) fn poll_preparing(&mut self, ctx: &egui::Context) {
        let Some(mut preparing) = self.preparing.take() else {
            return;
        };
        let outcome = preparing.job.poll();
        for line in preparing.job.take_statuses() {
            self.push_log(line);
        }
        match outcome {
            None => self.preparing = Some(preparing),
            Some(Ok(result)) => {
                self.push_log(format!("[quickai] Prepared: {}", result.display()));
                self.select_prepared(&result);
                if preparing.start_after && preparing.id == self.configs.active {
                    self.start_selected(ctx);
                }
            }
            Some(Err(e)) if e == crate::jobs::CANCELLED => {
                self.push_log("[quickai] The preparation was cancelled.".to_string());
            }
            Some(Err(e)) => {
                self.push_log(format!("[quickai] {e}"));
                self.prepare_failed = Some((preparing.id, e));
            }
        }
    }

    /// Selects the model the engine's program named, when it is in the engine's list of models.
    pub(super) fn select_prepared(&mut self, result: &std::path::Path) {
        self.models = self.scan_models();
        let name = result
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if let Some(at) = self
            .models
            .iter()
            .position(|m| m.path == result || m.filename == name)
        {
            self.selected = at;
            self.refresh_recommendation();
            self.save_settings();
        }
    }
}
