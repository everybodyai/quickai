//! How it runs for an engine that prepares the models of its list (C238 S4, the mockup s4): Strata. Its sections are the
//! engine's fields. Context is its choice of lengths (`ui.widget = "lengths"`), a box for each with a mark under the
//! engine's own; Graphics says how the engine shares a model out (`[engine] graphics_note`) in place of the choice of
//! cards, with the largest card beside it; Extras has a row for each field of its `extras` section, a choice as a row of
//! words and a switch for the rest. They are what the engine's program is given when it prepares the files, so a change
//! prepares the model again at the next Start. The foot is the computer, with what the pack takes of its card and memory
//! by the engine's own measure (`[meta] fit`).

use eframe::egui;
use quickai_core::doc::engine::FieldType;
use quickai_core::form::FormField;
use quickai_core::value::Value;

use super::graphics::{meter_row, Takes};
use super::icons::Icon;
use super::theme;
use super::App;

/// The section of the engine's fields Extras shows as rows.
const EXTRAS: &str = "extras";

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

impl App {
    /// Whether the engine in use prepares the models of its list (`[models.prepare]`).
    pub(super) fn engine_prepares(&self) -> bool {
        self.engine_doc()
            .and_then(|e| e.models.as_ref())
            .is_some_and(|m| m.prepare.is_some())
    }

    /// The engine's field of context lengths, when it has one: How it runs is then the engine's own (Strata).
    pub(super) fn lengths_field(&self) -> Option<FormField> {
        let form = self.form()?;
        form.section("primary")?
            .fields
            .iter()
            .find(|f| f.widget.as_deref() == Some("lengths") && f.visible)
            .cloned()
    }

    /// The fields of the engine's `extras` section that are shown, in their order.
    pub(super) fn extras_fields(&self) -> Vec<FormField> {
        self.form()
            .and_then(|f| f.section(EXTRAS).cloned())
            .map(|s| s.fields.into_iter().filter(|f| f.visible).collect())
            .unwrap_or_default()
    }

    /// How it runs for an engine with lengths: Context, then Graphics, and while it runs the line that says why they are
    /// greyed.
    pub(super) fn show_prepared_panel(&mut self, ui: &mut egui::Ui, field: &FormField) {
        let running = self.settings_locked();
        let context = ui.scope(|ui| self.show_lengths(ui, field)).response.rect;
        super::help::mark_spot(ui, super::help::Spot::Context, context);
        ui.add_space(4.0);
        let graphics = ui.scope(|ui| self.show_graphics_note(ui)).response.rect;
        super::help::mark_spot(ui, super::help::Spot::Graphics, graphics);
        if running {
            ui.add_space(4.0);
            ui.label(theme::muted("Stop the model to change these.").small());
        }
    }

    /// Context: a box for each length the engine offers, the one in use lit and the engine's own marked.
    fn show_lengths(&mut self, ui: &mut egui::Ui, field: &FormField) {
        let name = self.engine_name();
        let default = self.engine_doc().and_then(|e| {
            e.doc
                .fields
                .iter()
                .find(|f| f.id == field.id)
                .and_then(|f| match &f.default {
                    Some(quickai_core::doc::engine::FieldDefault::Literal(v)) => {
                        Value::from_toml(v).as_str().map(str::to_string)
                    }
                    _ => None,
                })
        });
        let hover = format!(
            "How much of the chat the model remembers: what was said, and the documents put in it. Longer takes more \
             memory. {name} is given it when it prepares the model, so a change prepares it again at the next Start.{}",
            field
                .help
                .as_deref()
                .map_or(String::new(), |h| format!("\n\n{h}"))
        );
        super::inspector::section_head(ui, Icon::Chat, "Context", Some(&hover), |ui| {
            ui.label(
                theme::muted(format!("{name} offers {} lengths", field.options.len())).small(),
            );
        });
        // the longest the model in use takes: the lengths above it are greyed, and a longer one chosen before is run at it
        let beyond = |option: &str| {
            field
                .longest
                .is_some_and(|most| option.parse::<u64>().is_ok_and(|n| n > most))
        };
        let now = field.value.as_str().map(|chosen| {
            let within = field.options.iter().rfind(|o| !beyond(o));
            match within {
                Some(longest) if beyond(chosen) => longest.clone(),
                _ => chosen.to_string(),
            }
        });
        let cells: Vec<super::run_settings::Cell> = field
            .options
            .iter()
            .map(|option| {
                let words = field.option_label(option).to_string();
                let marked = default.as_deref() == Some(option.as_str());
                let off = beyond(option);
                super::run_settings::Cell {
                    hover: if off {
                        format!("{words} tokens: more than this model takes.")
                    } else if marked {
                        format!("{words} tokens: {name}'s own length.")
                    } else {
                        format!("{words} tokens.")
                    },
                    text: words,
                    fit: None,
                    off,
                    marked,
                }
            })
            .collect();
        let lit = now
            .as_deref()
            .and_then(|n| field.options.iter().position(|o| o == n));
        let chosen = ui
            .add_enabled_ui(field.enabled, |ui| {
                super::run_settings::length_grid(ui, &cells, lit, usize::MAX)
            })
            .inner;
        if let Some(i) = chosen {
            self.values.set(&field.id, field.options[i].clone());
        }
    }

    /// Graphics: how the engine shares a model out, in its own sentence, with the largest card beside it.
    fn show_graphics_note(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette();
        let note = self
            .engine_doc()
            .and_then(|e| e.doc.engine.graphics_note.clone());
        let bytes = self.card_for_fit(ui.ctx());
        let words = match (self.card_name(), bytes) {
            (Some(name), Some(b)) => Some(format!("{name} · {}", super::run_settings::gb(b))),
            (Some(name), None) => Some(name),
            (None, Some(b)) => Some(format!("a card of {}", super::run_settings::gb(b))),
            (None, None) => None,
        };
        super::inspector::section_head(
            ui,
            Icon::Chip,
            "Graphics",
            Some(&format!(
                "{} chooses where each part of the model goes, by its own measure of this computer, when it prepares \
                 the model and again at each start.",
                self.engine_name()
            )),
            |ui| {
                if let Some(words) = &words {
                    ui.add(egui::Label::new(theme::muted(words).small()).truncate());
                }
            },
        );
        if let Some(note) = note {
            egui::Frame::new()
                .fill(p.card)
                .stroke(egui::Stroke::new(1.0, p.line))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new(note).color(p.muted).size(12.5));
                });
        }
    }

    /// The name of the largest graphics card of the computer shown: as the list of devices names it, else as the system
    /// does.
    fn card_name(&self) -> Option<String> {
        // a computer QuickAI sets up: the cards it said it has
        if self.setup_in_use().is_some() {
            return self
                .cards_there()
                .into_iter()
                .max_by_key(|d| d.total_bytes)
                .map(|d| d.name);
        }
        if let super::graphics::Devices::Known { list, .. } = &self.devices {
            if let Some(card) = list
                .iter()
                .filter(|d| d.is_graphics())
                .max_by_key(|d| d.total_bytes)
            {
                return Some(card.name.clone());
            }
        }
        let name = quickai_runtime::gpu::card_name(self.host_facts.gpu_names.first()?);
        (!name.is_empty()).then_some(name)
    }

    /// The rows of the fields of the engine's `extras` section, in Extras: a choice as a row of its words, a switch for
    /// the rest. `true` when one changed.
    pub(super) fn show_extras_fields(&mut self, ui: &mut egui::Ui, indent: f32) -> bool {
        let p = theme::palette();
        let mut changed = false;
        for field in self.extras_fields() {
            let enabled = field.enabled;
            match field.ty {
                FieldType::Choice => {
                    ui.horizontal(|ui| {
                        ui.set_min_height(28.0);
                        ui.add_space(indent);
                        let label = ui.label(egui::RichText::new(&field.label).color(p.text));
                        if let Some(help) = &field.help {
                            label.on_hover_text(help);
                        }
                    });
                    let words: Vec<String> = field
                        .options
                        .iter()
                        .map(|o| field.option_label(o).to_string())
                        .collect();
                    let cells: Vec<(&str, f32, bool)> =
                        words.iter().map(|w| (w.as_str(), 1.0, true)).collect();
                    let lit = field
                        .value
                        .as_str()
                        .and_then(|v| field.options.iter().position(|o| o == v));
                    let clicked = ui
                        .horizontal(|ui| {
                            ui.add_space(indent);
                            ui.add_enabled_ui(enabled, |ui| {
                                ui.push_id(&field.key, |ui| {
                                    super::graphics::segments(ui, &cells, lit)
                                })
                                .inner
                            })
                            .inner
                        })
                        .inner;
                    if let Some(i) = clicked {
                        self.values.set(&field.id, field.options[i].clone());
                        changed = true;
                    }
                }
                FieldType::Bool => {
                    let mut on = field.value.truthy();
                    let mut switched = false;
                    ui.horizontal(|ui| {
                        ui.set_min_height(28.0);
                        ui.add_space(indent);
                        let label = ui.label(egui::RichText::new(&field.label).color(p.text));
                        if let Some(help) = &field.help {
                            label.on_hover_text(help);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.push_id(&field.key, |ui| {
                                switched = theme::switch(ui, &mut on, enabled)
                                    .on_hover_text(if on {
                                        "On. Click to turn it off."
                                    } else {
                                        "Off. Click to turn it on."
                                    })
                                    .changed();
                            });
                        });
                    });
                    if switched {
                        self.values.set(&field.id, Value::Bool(on));
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        changed
    }

    /// What the closed line of Extras says of the engine's `extras` fields: a choice by its word, the switches by how
    /// many are on (`Pictures Auto · 1 on`).
    pub(super) fn extras_fields_summary(&self) -> Vec<String> {
        let fields = self.extras_fields();
        let mut said: Vec<String> = fields
            .iter()
            .filter(|f| f.ty == FieldType::Choice)
            .filter_map(|f| {
                let value = f.value.as_str()?;
                Some(format!("{} {}", f.label, f.option_label(value)))
            })
            .collect();
        let switches = fields.iter().filter(|f| f.ty == FieldType::Bool).count();
        if switches > 0 {
            let on = fields
                .iter()
                .filter(|f| f.ty == FieldType::Bool && f.value.truthy())
                .count();
            said.push(format!("{on} on"));
        }
        said
    }

    /// The models of an engine that prepares its list are what it prepared: each is called by the configuration it was
    /// prepared from, with the size of that configuration's files (`Qwen4 35B A3B Compact · 26.1 GB`), and not by the
    /// small file the engine runs it from.
    pub(super) fn name_prepared(&self, models: &mut [quickai_runtime::models::ModelEntry]) {
        if !self.engine_prepares() {
            return;
        }
        let data = std::path::Path::new(&self.host_facts.data_dir);
        for entry in quickai_runtime::configurations::listed(&self.registry, &self.engine) {
            let Some(result) =
                quickai_runtime::prepare::prepared_once(data, &self.engine, &entry.id)
            else {
                continue;
            };
            let size: u64 = entry
                .configuration
                .models
                .iter()
                .filter_map(|m| m.size)
                .sum();
            for model in models.iter_mut().filter(|m| m.path == result) {
                model.display = entry.name.clone();
                if size > 0 {
                    model.size_bytes = size;
                }
            }
        }
    }

    /// The configuration in use, when it is one of the list of an engine that prepares its models (a pack of Strata's).
    #[cfg(feature = "remote-setup")]
    pub(super) fn pack_in_use(&self) -> Option<quickai_core::profile::Configuration> {
        if !self.engine_prepares() {
            return None;
        }
        quickai_runtime::configurations::listed(&self.registry, &self.engine)
            .into_iter()
            .find(|e| e.id == self.configs.active)
            .map(|e| e.configuration)
    }

    /// What the pack in use takes of this computer by the engine's own measure, for the foot: its figures, and the
    /// computer's card and memory. `None` for a model that is not one of the engine's list.
    pub(super) fn pack_fit(&self) -> Option<quickai_core::profile::Fit> {
        let data = std::path::Path::new(&self.host_facts.data_dir);
        let selected = self.models.get(self.selected).map(|m| m.path.clone());
        let entries = quickai_runtime::configurations::listed(&self.registry, &self.engine);
        // the configuration in use, when it is one of the list; else the one the selected model was prepared from
        entries
            .iter()
            .find(|e| e.id == self.configs.active)
            .or_else(|| {
                let selected = selected.as_ref()?;
                entries.iter().find(|e| {
                    quickai_runtime::prepare::prepared_once(data, &self.engine, &e.id).as_ref()
                        == Some(selected)
                })
            })
            .and_then(|e| e.configuration.meta.fit)
    }

    /// The foot for a pack of the engine's list: the card and the memory it takes, as the engine counts them, and
    /// whether it fits.
    pub(super) fn show_pack_foot(
        &mut self,
        ui: &mut egui::Ui,
        fit: quickai_core::profile::Fit,
        card: Option<u64>,
    ) {
        use quickai_core::profile::Lives;
        let p = theme::palette();
        let name = self.engine_name();
        let ram = self.ram_for_fit();
        let lives = fit.lives(ram, card);
        // this computer, or the one QuickAI sets up (the mockup's Studio)
        let computer = self
            .setup_in_use()
            .map_or_else(|| "This computer".to_string(), |s| s.name.clone());
        let at = fit
            .context
            .map_or(String::new(), |n| format!(" at a context of {}K", n / 1024));
        super::inspector::section_head(
            ui,
            Icon::Computer,
            &computer,
            Some(&format!(
                "What the model takes of the graphics card and of the memory{at}, by {name}'s own measure. A longer \
                 context takes more; what does not fit, {name} reads from the drive while it runs, which is slower."
            )),
            |ui| match lives {
                Lives::Card | Lives::CardAndMemory => {
                    ui.label(egui::RichText::new("Fits").color(p.accent_text));
                }
                Lives::Drive | Lives::Short => {
                    ui.label(egui::RichText::new("Slower").color(p.warn));
                }
                Lives::Unknown => {}
            },
        );
        let bytes = |gb: f64| (gb * GIB) as u64;
        let card_name = self
            .card_name()
            .unwrap_or_else(|| "Graphics card".to_string());
        if let Some(card) = card {
            let model = bytes(fit.card_gb).min(card);
            meter_row(
                ui,
                &format!("{card_name} · the parts used most"),
                &Takes {
                    model,
                    context: 0,
                    work: 0,
                },
                card,
            );
        }
        // what the card does not hold goes to the memory, beside what it takes there anyway
        let spill = card.map_or(0.0, |c| (fit.card_gb - c as f64 / GIB).max(0.0));
        meter_row(
            ui,
            "Memory · the rest",
            &Takes {
                model: bytes(fit.memory_gb + spill),
                context: 0,
                work: 0,
            },
            ram,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use eframe::egui;

    use super::super::engine_list::CardProbe;
    use super::super::App;
    use crate::config::{build_registry, ConfigDirs};
    use crate::gpu::GpuVendor;
    use crate::settings::Settings;

    const GB: u64 = 1024 * 1024 * 1024;
    const COMPACT: &str = "strata-qwen4-35b-a3b-compact";

    /// An application on settings of its own in `dir`, with Strata chosen on a computer with an RTX 4090 of 24 GB and
    /// 64 GB of memory, and no real home in sight.
    fn strata_app(dir: &Path) -> App {
        let mut settings = Settings::default();
        settings.set_chosen_engine("strata");
        let mut app = App::build_in(
            settings,
            build_registry(&ConfigDirs::default()),
            64 * GB,
            vec![GpuVendor::Nvidia],
            Some(dir.join("settings.json")),
            Some(dir.join("data").display().to_string()),
        );
        app.host_facts.gpu_names = vec!["NVIDIA Corporation AD102 [GeForce RTX 4090]".into()];
        app.list_card = CardProbe::Known(Some(24 * GB));
        app
    }

    struct Painted {
        text: String,
        at: egui::Pos2,
    }

    /// The texts one frame of the panel paints, with where each is, after `events`.
    fn panel(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<Painted> {
        fn walk(shape: &egui::epaint::Shape, into: &mut Vec<Painted>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, into)),
                egui::epaint::Shape::Text(t) => into.push(Painted {
                    text: t.galley.text().to_string(),
                    at: t.pos + t.galley.rect.center().to_vec2(),
                }),
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(320.0, 1100.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| app.show_inspector(ui));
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

    fn at(texts: &[Painted], word: &str) -> egui::Pos2 {
        texts
            .iter()
            .find(|t| t.text == word)
            .unwrap_or_else(|| {
                panic!(
                    "no {word}: {:?}",
                    texts.iter().map(|t| &t.text).collect::<Vec<_>>()
                )
            })
            .at
    }

    fn said(texts: &[Painted], words: &str) -> bool {
        texts.iter().any(|t| t.text.contains(words))
    }

    /// A frame, then another, so that what a click changed is painted.
    fn settled(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<Painted> {
        panel(app, ctx, events);
        panel(app, ctx, Vec::new())
    }

    /// E77 (C238 S4): How it runs for Strata is Strata's own. Context is its lengths, 128K lit and marked as its own;
    /// Graphics says how Strata shares the model out, with the card beside it; Extras holds the pictures, the draft
    /// layer and the room left on the card; the port is on the Settings' page. A length or a switch chosen there is what
    /// Strata's setup is given, so Start prepares the model again; and the foot says what the pack takes of the card and
    /// the memory, and that it fits.
    #[test]
    fn p3_e77_how_it_runs_for_strata_is_its_context_graphics_and_extras() {
        let dir = crate::testkit::scratch("p3_e77");
        let mut app = strata_app(&dir);
        app.choose_configuration(COMPACT);
        assert_eq!(app.configs.error, None);
        assert_eq!(app.configs.active, COMPACT);
        // the model it was prepared into, so that the foot has one
        let entry = quickai_runtime::configurations::entry(&app.registry, COMPACT).unwrap();
        let first = app.prepare_command_for(&entry.configuration).unwrap();
        let data = std::path::PathBuf::from(&app.host_facts.data_dir);
        let config = data.join("strata/install/strata-qwen4-35b-a3b-compact.json");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "{}").unwrap();
        let record = quickai_runtime::prepare::record_path(&data, "strata", COMPACT);
        std::fs::create_dir_all(record.parent().unwrap()).unwrap();
        std::fs::write(
            &record,
            serde_json::to_string(&quickai_runtime::prepare::Record {
                given: first.given(),
                result: config.clone(),
                sha256: None,
            })
            .unwrap(),
        )
        .unwrap();
        app.select_prepared(&config);
        assert_eq!(app.active_needs_preparing(), None);
        // choosing re-reads the computer: its card is said again
        app.host_facts.gpu_names = vec!["NVIDIA Corporation AD102 [GeForce RTX 4090]".into()];

        let ctx = egui::Context::default();
        let texts = settled(&mut app, &ctx, Vec::new());
        // Context: Strata's lengths, 8K to 1M
        assert!(said(&texts, "Strata offers 7 lengths"));
        for word in ["8K", "32K", "64K", "128K", "256K", "512K", "1M"] {
            at(&texts, word);
        }
        assert!(!said(&texts, "Other…"), "no number of one's own");
        // Graphics: Strata's sentence, and the card
        assert!(said(&texts, "Strata shares the model out by itself"));
        assert!(
            said(&texts, "GeForce RTX 4090 · 24.0 GB"),
            "{:?}",
            texts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        // the port is not in the panel
        assert!(!said(&texts, "Port"));
        assert!(app
            .primary_fields_elsewhere()
            .iter()
            .any(|f| f.id == "port"));
        // Extras, closed: what is in it
        assert!(
            said(&texts, "Pictures Auto · 1 on"),
            "{:?}",
            texts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        // the foot: what Compact takes of the card and the memory, by Strata's measure, and that it fits
        assert!(said(&texts, "This computer"));
        assert!(said(&texts, "Fits"));
        assert!(said(&texts, "GeForce RTX 4090 · the parts used most"));
        assert!(said(&texts, "Memory · the rest"));

        // 256K chosen: Strata's setup is given it, and Start prepares the model again
        let texts = settled(&mut app, &ctx, click_at(at(&texts, "256K")));
        assert_eq!(
            app.values
                .get("context")
                .and_then(|v| v.as_str().map(str::to_string))
                .as_deref(),
            Some("262144")
        );
        let now = app.prepare_command_for(&entry.configuration).unwrap();
        assert!(now.args.windows(2).any(|w| w == ["--context", "262144"]));
        assert_eq!(app.active_needs_preparing().as_deref(), Some(COMPACT));

        // Extras opened: the pictures, the draft layer and the room on the card
        let texts = settled(&mut app, &ctx, click_at(at(&texts, "Pictures Auto · 1 on")));
        for word in [
            "Pictures",
            "Auto",
            "Card",
            "Processor",
            "Off",
            "Guess, then check",
            "Leave room for my work",
        ] {
            at(&texts, word);
        }
        // pictures off, and room left on the card
        let texts = settled(&mut app, &ctx, click_at(at(&texts, "Off")));
        let room = at(&texts, "Leave room for my work");
        // the switch is at the right end of its row
        settled(&mut app, &ctx, click_at(egui::pos2(300.0, room.y)));
        let now = app.prepare_command_for(&entry.configuration).unwrap();
        assert!(
            now.args.windows(2).any(|w| w == ["--vision", "no"]),
            "{:?}",
            now.args
        );
        assert!(
            now.args
                .windows(2)
                .any(|w| w == ["--vram-reserve-mib", "3072"]),
            "{:?}",
            now.args
        );
        assert!(now.args.windows(2).any(|w| w == ["--mtp", "on"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// E82 (C238): what is of one model only. A length above the longest a model takes is greyed (Ornith takes 256K), so a
    /// click on it changes nothing, and one chosen before for another model is given to Strata's setup as the longest this
    /// one takes; *Keep conversations on disk* is there for Inkling 2 Mini, whose conversations Strata keeps, off until it
    /// is turned on, and for no other.
    #[test]
    fn p3_e82_what_one_model_of_strata_takes_is_offered_for_it_alone() {
        const SWITCH: &str = "Keep conversations on disk";
        let dir = crate::testkit::scratch("p3_e82");
        let mut app = strata_app(&dir);
        let ctx = egui::Context::default();
        let given = |app: &App, id: &str, flag: &str| -> String {
            let entry = quickai_runtime::configurations::entry(&app.registry, id).unwrap();
            let args = app.prepare_command_for(&entry.configuration).unwrap().args;
            let at = args.iter().position(|a| a == flag).expect("the word");
            args[at + 1].clone()
        };

        const ORNITH: &str = "strata-ornith-1-5-35b-a3b-q4-k-m";
        app.choose_configuration(ORNITH);
        assert_eq!(app.configs.error, None);
        let texts = settled(&mut app, &ctx, Vec::new());
        let texts = settled(&mut app, &ctx, click_at(at(&texts, "512K")));
        assert_eq!(given(&app, ORNITH, "--context"), "131072", "greyed");
        let texts = settled(&mut app, &ctx, click_at(at(&texts, "256K")));
        assert_eq!(given(&app, ORNITH, "--context"), "262144");
        let texts = settled(&mut app, &ctx, click_at(at(&texts, "Pictures Auto · 1 on")));
        assert!(!said(&texts, SWITCH));
        app.values.set("context", "1048576".to_string());
        assert_eq!(given(&app, ORNITH, "--context"), "262144");

        const INKLING: &str = "strata-inkling-2-mini-sq-15";
        app.choose_configuration(INKLING);
        assert_eq!(app.configs.error, None);
        let texts = settled(&mut app, &ctx, Vec::new());
        let row = at(&texts, SWITCH);
        let entry = quickai_runtime::configurations::entry(&app.registry, INKLING).unwrap();
        let kept = |app: &App| {
            let command = app.prepare_command_for(&entry.configuration).unwrap();
            let (_, gb) = command
                .env
                .iter()
                .find(|(name, _)| name == "QUICKAI_CONVERSATIONS_GB")
                .unwrap()
                .clone();
            gb
        };
        assert_eq!(kept(&app), "0");
        settled(&mut app, &ctx, click_at(egui::pos2(300.0, row.y)));
        assert_eq!(kept(&app), "8");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
