//! The page of an engine's list of models (C238 S3b): the configurations built into the application for that engine
//! (`profiles/<engine>/`, Strata's packs), in place of the recommended list, from Recommended in the sidebar. A pack is
//! grouped with the others of its family; each row says how big its files are, its licence, and what can be done:
//! Get its missing files (one download, in pieces, into the family's folder of the engine's models folder, as the
//! engine keeps them), see how far that has got, and Use it once its files are here. The models folder of the person's
//! own installation of the engine can be named, and what it has is then used where it is.

use std::collections::BTreeMap;
use std::path::Path;

use eframe::egui;
use quickai_core::lookup::present::{Download, Fetch};
use quickai_core::profile::{Configuration, ModelSource};

use super::{theme, App};
use crate::configurations::{listed, Entry};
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
fn row_of(
    engine: &quickai_core::registry::Engine,
    entry: &Entry,
    family_words: &str,
    models_dir: &Path,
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
    let download = crate::provision::configuration_download(engine, configuration).map(|mut d| {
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
    }
}

/// The configurations of `engine`'s list in families: by the engine's `family` value, in the order of their files.
pub(super) fn families(
    engine: &quickai_core::registry::Engine,
    entries: &[Entry],
    models_dir: &Path,
) -> Vec<Family> {
    let key = format!("{}.family", engine.id);
    let mut by_family: BTreeMap<String, Vec<&Entry>> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for entry in entries {
        let family = entry
            .configuration
            .values
            .get(&key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if !order.contains(&family) {
            order.push(family.clone());
        }
        by_family.entry(family).or_default().push(entry);
    }
    order
        .into_iter()
        .map(|family| {
            let members = &by_family[&family];
            let names: Vec<&str> = members.iter().map(|e| e.name.as_str()).collect();
            let words = shared_words(&names);
            Family {
                title: if words.is_empty() {
                    family.clone()
                } else {
                    words.clone()
                },
                rows: {
                    let mut rows: Vec<Row> = members
                        .iter()
                        .map(|e| row_of(engine, e, &words, models_dir))
                        .collect();
                    in_order(&mut rows);
                    rows
                },
            }
        })
        .collect()
}

/// The share of the width of the pack's name, its files and its licence; what can be done takes the rest.
const COLUMNS: [f32; 3] = [0.40, 0.14, 0.16];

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
    OwnFolder,
    Close,
}

impl App {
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
        let families = families(&engine, &self.engine_list(), &self.models_dir);
        let there = self.setup_in_use().map(|s| s.name.clone());
        let busy = self.download.is_some();
        let getting = self.list_getting.clone().filter(|_| busy);
        let progress = self
            .download
            .as_ref()
            .map(|job| (job.progress_line(), job.fraction()));
        let in_use = self.configs.active.clone();
        let locked = self.engine_locked();
        let name = self.engine_name();
        // why the last Use was refused, under the rows
        let error = self.configs.error.clone();
        let mut asked: Option<Asked> = None;
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) && !egui::Popup::is_any_open(ui.ctx()) {
            asked = Some(Asked::Close);
        }

        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(20, 14))
            .show(ui, |ui| {
                theme::compact(ui);
                ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
                egui::ScrollArea::vertical()
                    .id_salt("engine_list")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width() - 10.0);
                        let width = ui.available_width();
                        ui.horizontal(|ui| {
                            for (words, share) in ["Pack", "Its files", "Licence"].iter().zip(COLUMNS) {
                                cell(ui, width * share, |ui| {
                                    ui.label(egui::RichText::new(*words).small().color(p.faint));
                                });
                            }
                        });
                        for family in &families {
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new(&family.title).strong());
                            ui.add_space(2.0);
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
                                        ui.label(theme::muted(row.licence.as_deref().unwrap_or("in its note")));
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if getting.as_deref() == Some(row.id.as_str()) {
                                            if ui.small_button("Cancel").clicked() {
                                                asked = Some(Asked::Cancel);
                                            }
                                            if let Some((line, _)) = &progress {
                                                ui.label(theme::muted(line).small());
                                            }
                                        } else if row.missing == 0 {
                                            if row.id == in_use {
                                                ui.label(theme::muted("In use"));
                                            } else if ui
                                                .add_enabled(!locked, egui::Button::new("Use"))
                                                .on_hover_text(format!("Use this model with {name}."))
                                                .on_disabled_hover_text(
                                                    "Stop the server to use another model.",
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
                                            let why_not = if there.is_some() {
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
                                let y = ui.cursor().top();
                                ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.0, p.line));
                                ui.add_space(2.0);
                            }
                        }
                        if let Some(error) = &error {
                            ui.add_space(6.0);
                            ui.colored_label(p.bad, error);
                        }
                        ui.add_space(10.0);
                        super::chat::info_note(
                            ui,
                            &format!(
                                "QuickAI downloads each file from huggingface.co and checks it against the SHA-256 that {name} pins. The licence of each model is in the list before its download. The files are kept in {}, a folder for each family, as {name} keeps them.",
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

        match asked {
            Some(Asked::Get(id, download)) => {
                self.list_getting = Some(id);
                self.fetch_offer(&Fetch::Files(download), ui.ctx());
            }
            Some(Asked::Use(id)) => self.choose_configuration(&id),
            Some(Asked::Cancel) => self.cancel_download(),
            Some(Asked::OwnFolder) => {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_directory(&self.models_dir)
                    .pick_folder()
                {
                    self.use_models_dir(dir, true);
                }
            }
            Some(Asked::Close) => {
                self.catalog.open = false;
                self.view = super::MainView::Model;
            }
            None => {}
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
                let file = std::fs::File::create(folder.join(name)).unwrap();
                file.set_len(pick.size.unwrap()).unwrap();
            }
        }
    }

    struct Painted {
        text: String,
        at: egui::Pos2,
    }

    /// The texts one frame of the page paints, with where each is, after `events`.
    fn page(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<Painted> {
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
        let families = families(&engine, &entries, &app.models_dir);
        assert_eq!(families.len(), 1);
        assert_eq!(families[0].title, "Qwen4 35B A3B");
        let rows = &families[0].rows;
        assert_eq!(rows.len(), 12);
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
        assert_eq!(labels[11], "UD-Q8_K_XL (Unsloth)");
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
        app.open_catalog();
        let ctx = egui::Context::default();
        page(&mut app, &ctx, Vec::new());
        let texts = page(&mut app, &ctx, Vec::new());
        assert!(texts.iter().any(|t| t.text == "Qwen4 35B A3B"));
        assert!(texts.iter().any(|t| t
            .text
            .contains("checks it against the SHA-256 that Strata pins")));
        assert!(texts
            .iter()
            .any(|t| t.text == "Use the models of your own Strata app…"));
        let row = on_row(&texts, "UD-IQ4_XS (Unsloth)");
        assert!(
            row.contains(&"Get") && row.contains(&"Apache-2.0"),
            "{row:?}"
        );
        assert!(on_row(&texts, "Balanced").contains(&"Get the rest"));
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
