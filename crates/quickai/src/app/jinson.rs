//! Jinson at the foot of the sidebar (C247): its ring beside About, and the card it opens, which says
//! in a sentence what Jinson is, downloads it and starts it, or opens its site. What is fetched and how is
//! `quickai_runtime::jinson`. Showing the icon or the card asks no host for anything: only Download does.

use std::path::PathBuf;

use crossbeam_channel::Receiver;
use eframe::egui::{self, Color32};
use quickai_runtime::jinson::{self, NotStarted, Offer};

use super::icons::{self, Icon};
use super::theme::{self, Role};
use super::App;
use crate::jobs::{Job, CANCELLED};

/// The card's width, without its margin.
const WIDTH: f32 = 260.0;
const MARGIN: i8 = 16;

/// Jinson's own colours: the tile of its icon, and the yellow of its rays.
const TILE: Color32 = Color32::from_rgb(18, 57, 63);
const RAYS: Color32 = Color32::from_rgb(255, 193, 110);

/// How far each ray of the icon reaches, in a square of 1024 (they start at 236): 24 of them, a half turn from the top,
/// which the other half repeats.
const REACH: [f32; 24] = [
    304.0, 303.0, 369.0, 393.0, 356.0, 295.0, 286.0, 299.0, 344.0, 348.0, 294.0, 335.0, 368.0,
    340.0, 291.0, 278.0, 318.0, 373.0, 386.0, 336.0, 290.0, 323.0, 300.0, 299.0,
];

/// What the sidebar knows of Jinson.
pub(super) struct JinsonUi {
    /// What there is of it for this computer; none, and the card has its site alone.
    offer: Option<Offer>,
    /// Where it is downloaded to.
    folder: PathBuf,
    job: Option<Job<PathBuf>>,
    /// It was downloaded since QuickAI was opened: the card says where it is.
    came: bool,
    /// The latest was asked for, and the one there is it.
    newest: bool,
    /// Why the last thing asked for did not work.
    note: Option<String>,
    starting: Option<Receiver<NotStarted>>,
    /// How tall the card was drawn: it stands on its foot, whose place is worked out from the frame before.
    tall: f32,
}

impl Default for JinsonUi {
    fn default() -> Self {
        JinsonUi {
            offer: jinson::offer_here(),
            folder: jinson::downloads_dir(),
            job: None,
            came: false,
            newest: false,
            note: None,
            starting: None,
            tall: 0.0,
        }
    }
}

/// What was pressed on the card.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Download(Offer),
    Cancel,
    Open,
    Folder,
    Page(&'static str),
}

impl App {
    /// The icon, and the card while it is open: over the row, from its left edge (`row`).
    pub(super) fn show_jinson(&mut self, ui: &mut egui::Ui, row: egui::Rect) {
        // as About's beside it, in the window's own colours (asked 2026-12-31); lit while its card is open
        let id = ui.id().with("jinson card");
        let open = egui::Popup::is_id_open(ui.ctx(), id);
        let response = icons::icon_button(ui, Icon::Jinson, egui::vec2(30.0, 30.0), true, open);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Jinson"));
        let response = response.on_hover_text("Jinson: talk to your computer.");
        let mut asked = None;
        let card = egui::Popup::from_toggle_button_response(&response)
            .id(id)
            .anchor(row)
            .align(egui::RectAlign::TOP_START)
            .gap(6.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .frame(egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(MARGIN)))
            .show(|ui| {
                ui.set_width(WIDTH);
                asked = self.jinson_card(ui);
            });
        if let Some(card) = card {
            let tall = card.response.rect.height();
            if (tall - self.jinson.tall).abs() > 0.5 {
                self.jinson.tall = tall;
                ui.ctx().request_repaint();
            }
        }
        if let Some(asked) = asked {
            self.do_jinson(ui.ctx(), asked);
        }
    }

    fn jinson_card(&mut self, ui: &mut egui::Ui) -> Option<Asked> {
        let p = theme::palette();
        let mut asked = None;
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 11.0;
            let (tile, _) = ui.allocate_exact_size(egui::vec2(38.0, 38.0), egui::Sense::hover());
            paint_tile(ui.painter(), tile);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    egui::RichText::new("Jinson")
                        .size(16.0)
                        .family(theme::semibold(ui))
                        .color(p.text),
                );
                ui.label(theme::muted("Talk to your computer"));
            });
        });
        ui.label(
            "Say “Jinson” and ask. It uses your screen, files and apps only as far as you allow, and can talk with the \
             models you run here.",
        );
        if let Some(note) = &self.jinson.note {
            ui.label(egui::RichText::new(note).color(p.bad));
        }
        let mut wide = |ui: &mut egui::Ui, role, icon, text: &str, what| {
            if icons::wide_button(ui, role, icon, text, egui::vec2(WIDTH, 32.0)).clicked() {
                asked = Some(what);
            }
        };
        let site = Asked::Page(jinson::SITE);
        let runs = self.jinson.offer.is_some_and(|o| o.runs);
        if let Some(job) = &self.jinson.job {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Downloading Jinson").color(p.text));
                if let Some(total) = job.total {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(theme::muted(format!(
                            "{} of {} MB",
                            megabytes(job.downloaded),
                            megabytes(total)
                        )));
                    });
                }
            });
            ui.add(
                egui::ProgressBar::new(job.fraction().unwrap_or(0.0))
                    .desired_height(6.0)
                    .fill(p.accent),
            );
            wide(ui, Role::Normal, Icon::Close, "Cancel", Asked::Cancel);
        } else if self.jinson.offer.is_some() && self.stored.jinson_file().is_some() {
            if self.jinson.came {
                ui.label(egui::RichText::new("Jinson is in your Downloads folder.").color(p.text));
            } else if self.jinson.newest {
                ui.label(egui::RichText::new("You have the latest version.").color(p.text));
            }
            // an archive is unpacked by the person: it is shown where it is
            if runs {
                wide(ui, Role::Primary, Icon::Play, "Open Jinson", Asked::Open);
            }
            if self.jinson.came || !runs {
                let role = if runs { Role::Normal } else { Role::Primary };
                wide(ui, role, Icon::Folder, "Show the file", Asked::Folder);
            }
            if let Some(offer) = self.jinson.offer.filter(|_| !self.jinson.came) {
                let get = Asked::Download(offer);
                let text = "Get the latest version";
                wide(ui, Role::Normal, Icon::Download, text, get);
                wide(ui, Role::Normal, Icon::External, "Open the website", site);
            }
        } else if let Some(offer) = self.jinson.offer {
            let text = format!("Download for {} · ~50 MB", offer.system);
            let get = Asked::Download(offer);
            wide(ui, Role::Primary, Icon::Download, &text, get);
            wide(ui, Role::Normal, Icon::External, "Open the website", site);
        } else {
            wide(ui, Role::Primary, Icon::External, "Open the website", site);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(theme::muted("Alpha · free for personal and commercial use"));
            let read = egui::RichText::new("Read the disclaimer first").small();
            if ui.link(read).clicked() {
                asked = Some(Asked::Page(jinson::DISCLAIMER));
            }
        });
        asked
    }

    fn do_jinson(&mut self, ctx: &egui::Context, asked: Asked) {
        self.jinson.note = None;
        self.jinson.newest = false;
        match asked {
            Asked::Download(offer) => {
                self.push_log("Downloading Jinson.".to_string());
                self.jinson.job = Some(jinson::spawn_get(
                    offer,
                    self.stored.jinson_file(),
                    self.jinson.folder.clone(),
                    super::calm_wake(ctx.clone()),
                ));
            }
            Asked::Cancel => {
                if let Some(job) = self.jinson.job.take() {
                    job.cancel();
                }
            }
            Asked::Open => {
                if let Some(path) = self.stored.jinson_file() {
                    let wake = ctx.clone();
                    self.jinson.starting =
                        Some(jinson::open(&path, move || wake.request_repaint()));
                }
            }
            Asked::Folder => {
                if let Some(folder) = self
                    .stored
                    .jinson_file()
                    .as_deref()
                    .and_then(|p| p.parent())
                {
                    super::workbench::open_folder(folder);
                }
            }
            Asked::Page(address) => ctx.open_url(egui::OpenUrl::new_tab(address)),
        }
    }

    /// What the download and the start have to say, once a frame.
    pub(super) fn poll_jinson(&mut self, ctx: &egui::Context) {
        if let Some(why) = self
            .jinson
            .starting
            .as_ref()
            .and_then(|s| s.try_recv().ok())
        {
            self.jinson.starting = None;
            let note = match why {
                NotStarted::Refused(why) => format!("Jinson did not start: {why}"),
                NotStarted::Closed => {
                    "Jinson did not start. It needs Ubuntu 24.04, or another Linux as new."
                        .to_string()
                }
            };
            self.push_log(note.clone());
            self.jinson.note = Some(note);
        }
        let Some(job) = &mut self.jinson.job else {
            return;
        };
        match job.poll() {
            None => ctx.request_repaint_after(std::time::Duration::from_millis(250)),
            Some(Ok(path)) if self.stored.jinson_file().as_ref() == Some(&path) => {
                self.jinson.job = None;
                self.jinson.newest = true;
                self.push_log("The Jinson that is here is the latest version.".to_string());
            }
            Some(Ok(path)) => {
                self.jinson.job = None;
                self.jinson.came = true;
                self.push_log(format!("Jinson is in {}", path.display()));
                let mut stored = self.settings_now();
                stored.set_jinson_file(&path);
                self.write_settings(&stored);
                self.stored = stored;
            }
            Some(Err(why)) => {
                self.jinson.job = None;
                if why != CANCELLED {
                    self.push_log(format!("Jinson could not be downloaded: {why}"));
                    self.jinson.note = Some(format!("Jinson could not be downloaded: {why}"));
                }
            }
        }
    }
}

fn megabytes(bytes: u64) -> u64 {
    (bytes + 500_000) / 1_000_000
}

/// Jinson's icon: its rays round its voice, on its tile.
fn paint_tile(painter: &egui::Painter, rect: egui::Rect) {
    let unit = rect.width() / 944.0;
    painter.rect_filled(rect, 216.0 * unit, TILE);
    let stroke = egui::Stroke::new((26.0 * unit).max(1.0), RAYS);
    for (i, reach) in REACH.iter().chain(&REACH).enumerate() {
        let turn = (i as f32 * 7.5).to_radians();
        let way = egui::vec2(turn.sin(), -turn.cos()) * unit;
        painter.line_segment(
            [rect.center() + way * 236.0, rect.center() + way * *reach],
            stroke,
        );
    }
    painter.circle_filled(rect.center(), 112.0 * unit, RAYS);
}

#[cfg(test)]
mod tests {
    use super::super::header::tests::{app_in, click, frame_sized, rects, settled};
    use super::*;
    use crate::testkit::scratch;

    /// The card open in a window of `dir`, with what there is for `os`: the application and the words on it.
    fn opened(
        dir: &std::path::Path,
        offer: Option<Offer>,
    ) -> (
        App,
        egui::Context,
        std::collections::BTreeMap<String, egui::Rect>,
    ) {
        let mut app = app_in(dir, "llamacpp");
        app.jinson.offer = offer;
        app.jinson.folder = dir.join("Downloads");
        let ctx = egui::Context::default();
        let help = rects(&settled(&mut app, &ctx, true))["Help"];
        // the icon is the first of the three at the right of the row
        click(&mut app, &ctx, egui::pos2(150.0, help.center().y));
        let found = rects(&settled(&mut app, &ctx, true));
        (app, ctx, found)
    }

    fn linux() -> Option<Offer> {
        jinson::offer("linux", "x86_64", "tar")
    }

    #[test]
    fn p3_i106_the_card_says_what_jinson_is_and_asks_no_host_until_download() {
        let dir = scratch("i106");
        let (app, _, found) = opened(&dir, linux());
        for words in [
            "Jinson",
            "Talk to your computer",
            "Download for Linux · ~50 MB",
            "Open the website",
            "Alpha · free for personal and commercial use",
            "Read the disclaimer first",
        ] {
            assert!(found.contains_key(words), "{words}: {:?}", found.keys());
        }
        assert!(app.jinson.job.is_none());
        assert!(!dir.join("Downloads").exists());
        // over the foot of the sidebar, and not over its last row
        assert!(found["Read the disclaimer first"].bottom() < found["Help"].top());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_i107_where_quickai_fetches_no_other_application_the_card_has_the_site_alone() {
        let dir = scratch("i107");
        let (_, _, found) = opened(&dir, jinson::offer("linux", "x86_64", "snap"));
        assert!(found.contains_key("Open the website"));
        assert!(!found.keys().any(|k| k.starts_with("Download for")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_i108_a_download_ends_on_the_card_and_is_remembered_while_the_file_is_there() {
        let dir = scratch("i108");
        let (mut app, ctx, _) = opened(&dir, linux());
        let file = dir.join("jinson-1.0-x86_64.AppImage");
        std::fs::write(&file, "x").unwrap();

        // one that fails is said, and can be asked for again
        app.jinson.job = Some(Job::spawn(
            "Jinson".into(),
            "Downloading",
            || {},
            |send| {
                send(crate::jobs::JobEvent::Failed("no answer".into()));
            },
        ));
        let found = until(&mut app, &ctx, "Jinson could not be downloaded: no answer");
        assert!(found.contains_key("Download for Linux · ~50 MB"));

        let came = file.clone();
        app.jinson.job = Some(Job::spawn(
            "Jinson".into(),
            "Downloading",
            || {},
            |send| {
                send(crate::jobs::JobEvent::Done(came));
            },
        ));
        let found = until(&mut app, &ctx, "Jinson is in your Downloads folder.");
        assert!(found.contains_key("Open Jinson") && found.contains_key("Show the file"));
        assert_eq!(app.stored.jinson_file(), Some(file.clone()));

        // QuickAI opened again: Open Jinson is there; and with the file gone, the download
        app.jinson.came = false;
        let found = rects(&settled(&mut app, &ctx, true));
        assert!(found.contains_key("Open Jinson") && found.contains_key("Open the website"));
        std::fs::remove_file(&file).unwrap();
        let found = rects(&settled(&mut app, &ctx, true));
        assert!(found.contains_key("Download for Linux · ~50 MB"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_i109_while_it_is_downloaded_the_card_counts_and_cancel_ends_it() {
        let dir = scratch("i109");
        let (mut app, ctx, _) = opened(&dir, linux());
        let (ended, end) = crossbeam_channel::bounded(1);
        app.jinson.job = Some(Job::spawn_cancellable(
            "Jinson".into(),
            "Downloading",
            || {},
            move |send, cancel| {
                send(crate::jobs::JobEvent::Progress {
                    downloaded: 29_000_000,
                    total: Some(49_000_000),
                });
                while !cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let _ = ended.send(());
            },
        ));
        let found = until(&mut app, &ctx, "29 of 49 MB");
        assert!(!found.keys().any(|k| k.starts_with("Download for")));
        click(&mut app, &ctx, found["Cancel"].center());
        end.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        let found = rects(&settled(&mut app, &ctx, true));
        assert!(found.contains_key("Download for Linux · ~50 MB"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The words of the window once `words` is among them.
    fn until(
        app: &mut App,
        ctx: &egui::Context,
        words: &str,
    ) -> std::collections::BTreeMap<String, egui::Rect> {
        for _ in 0..100 {
            app.poll_jinson(ctx);
            let found = rects(&settled(app, ctx, true));
            if found.contains_key(words) {
                return found;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the card never said {words:?}");
    }

    // ---- the icon and the card (beyond the plan's rows) ----

    type Words = std::collections::BTreeMap<String, egui::Rect>;

    const WINDOW: egui::Vec2 = egui::vec2(760.0, 560.0);
    const GET: &str = "Download for Linux · ~50 MB";
    const SITE_BUTTON: &str = "Open the website";

    fn words(app: &mut App, ctx: &egui::Context) -> Words {
        rects(&settled(app, ctx, true))
    }

    fn card_is_open(app: &mut App, ctx: &egui::Context) -> bool {
        words(app, ctx).contains_key("Talk to your computer")
    }

    fn key(key: egui::Key) -> Vec<egui::Event> {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        vec![event(true), event(false)]
    }

    /// The addresses the browser is asked for by a click on `at`.
    fn pages_of(app: &mut App, ctx: &egui::Context, at: egui::Pos2) -> Vec<String> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut pages = Vec::new();
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            Vec::new(),
        ] {
            let output = frame_sized(app, ctx, WINDOW, events);
            for command in output.platform_output.commands {
                if let egui::OutputCommand::OpenUrl(open) = command {
                    pages.push(open.url);
                }
            }
        }
        pages
    }

    /// The circles of the picture at `at`: how big each is, and in what colours.
    fn circles(output: &egui::FullOutput, at: egui::Pos2) -> Vec<(f32, Color32, Color32)> {
        fn walk(
            shape: &egui::epaint::Shape,
            at: egui::Pos2,
            into: &mut Vec<(f32, Color32, Color32)>,
        ) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, at, into)),
                egui::epaint::Shape::Circle(c) if c.center.distance(at) < 12.0 => {
                    into.push((c.radius, c.fill, c.stroke.color));
                }
                _ => {}
            }
        }
        let mut into = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, at, &mut into);
        }
        into
    }

    /// A job that says how far it is and goes on until it is cancelled.
    fn endless(total: Option<u64>) -> Job<PathBuf> {
        Job::spawn_cancellable(
            "Jinson".into(),
            "Downloading",
            || {},
            move |send, cancel| {
                send(crate::jobs::JobEvent::Progress {
                    downloaded: 29_000_000,
                    total,
                });
                while !cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                send(crate::jobs::JobEvent::Failed(CANCELLED.into()));
            },
        )
    }

    /// The settings name a Jinson that is there.
    fn has(app: &mut App, file: &std::path::Path) {
        std::fs::write(file, "x").unwrap();
        app.stored.set_jinson_file(file);
    }

    #[test]
    fn the_icon_is_drawn_as_abouts_is_without_a_colour_of_its_own() {
        let dir = scratch("jin-plain");
        let mut app = app_in(&dir, "llamacpp");
        let ctx = egui::Context::default();
        let output = settled(&mut app, &ctx, true);
        let y = rects(&output)["Help"].center().y;
        let jinson = circles(&output, egui::pos2(150.0, y));
        let about = circles(&output, egui::pos2(182.0, y));
        assert_eq!((jinson.len(), about.len()), (2, 2), "{jinson:?} {about:?}");
        // the ring, and what is in it: as big, as thick and in the same colour
        assert_eq!(jinson[0], about[0]);
        assert_eq!(jinson[1].1, about[1].1);
        assert_ne!(jinson[1].0, about[1].0, "the two cannot be told apart");
        for (_, fill, line) in jinson {
            assert!(fill != RAYS && line != RAYS);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_card_is_closed_at_the_start_and_by_the_icon_a_click_beside_it_and_escape() {
        let dir = scratch("jin-close");
        let mut app = app_in(&dir, "llamacpp");
        app.jinson.offer = linux();
        let ctx = egui::Context::default();
        let icon = egui::pos2(150.0, words(&mut app, &ctx)["Help"].center().y);
        assert!(!card_is_open(&mut app, &ctx));
        for way in ["icon", "beside", "escape"] {
            click(&mut app, &ctx, icon);
            assert!(card_is_open(&mut app, &ctx), "{way}");
            match way {
                "icon" => click(&mut app, &ctx, icon),
                "beside" => click(&mut app, &ctx, egui::pos2(600.0, 200.0)),
                _ => drop(frame_sized(&mut app, &ctx, WINDOW, key(egui::Key::Escape))),
            }
            assert!(!card_is_open(&mut app, &ctx), "{way}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_click_on_the_words_of_the_card_leaves_it_open() {
        let dir = scratch("jin-inside");
        let (mut app, ctx, found) = opened(&dir, linux());
        click(&mut app, &ctx, found["Talk to your computer"].center());
        assert!(card_is_open(&mut app, &ctx));
        assert!(app.jinson.job.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn help_about_and_the_theme_are_still_theirs() {
        let dir = scratch("jin-row");
        let mut app = app_in(&dir, "llamacpp");
        let ctx = egui::Context::default();
        let y = words(&mut app, &ctx)["Help"].center().y;
        click(&mut app, &ctx, egui::pos2(182.0, y));
        assert!(app.show_about);
        assert!(!card_is_open(&mut app, &ctx));
        let dark = app.dark_mode;
        click(&mut app, &ctx, egui::pos2(214.0, y));
        assert_eq!(app.dark_mode, !dark);
        assert!(!card_is_open(&mut app, &ctx));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_website_and_the_disclaimer_are_opened_in_the_browser_once_each() {
        let dir = scratch("jin-pages");
        let (mut app, ctx, found) = opened(&dir, linux());
        let site = found[SITE_BUTTON].center();
        assert_eq!(pages_of(&mut app, &ctx, site), [jinson::SITE]);
        let read = found["Read the disclaimer first"].center();
        assert_eq!(pages_of(&mut app, &ctx, read), [jinson::DISCLAIMER]);
        assert!(app.jinson.job.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_site_alone_goes_to_the_site_too() {
        let dir = scratch("jin-alone");
        let (mut app, ctx, found) = opened(&dir, None);
        let site = found[SITE_BUTTON].center();
        assert_eq!(pages_of(&mut app, &ctx, site), [jinson::SITE]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_button_says_the_system_it_is_for() {
        for (os, arch, says) in [
            ("windows", "x86_64", "Download for Windows · ~50 MB"),
            ("macos", "aarch64", "Download for macOS · ~50 MB"),
            ("macos", "x86_64", "Download for macOS · ~50 MB"),
        ] {
            let dir = scratch("jin-system");
            let (_, _, found) = opened(&dir, jinson::offer(os, arch, "other"));
            assert!(found.contains_key(says), "{os}: {:?}", found.keys());
            // its words, its picture and the room beside them are no wider than the buttons under it
            let wide = found[says].width() + 14.0 + 6.0 + 2.0 * 12.0;
            assert!(wide <= WIDTH, "{says} takes {wide}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn an_archive_is_shown_and_never_opened() {
        let dir = scratch("jin-archive");
        let (mut app, ctx, _) = opened(&dir, jinson::offer("windows", "x86_64", "other"));
        has(&mut app, &dir.join("Jinson-1.0.0-windows-x86_64.zip"));
        for came in [true, false] {
            app.jinson.came = came;
            let found = words(&mut app, &ctx);
            assert!(found.contains_key("Show the file"), "{came}");
            assert!(!found.contains_key("Open Jinson"), "{came}");
            assert_eq!(found.contains_key(SITE_BUTTON), !came);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_latest_version_is_offered_for_the_one_there_and_asks_no_host_by_itself() {
        let dir = scratch("jin-latest");
        let old = dir.join("jinson-0.0.1-x86_64.AppImage");
        for system in [linux(), jinson::offer("windows", "x86_64", "other")] {
            let (mut app, ctx, found) = opened(&dir, system);
            assert!(!found.contains_key("Get the latest version"));
            has(&mut app, &old);
            let found = words(&mut app, &ctx);
            assert!(found.contains_key("Get the latest version"));
            assert!(app.jinson.job.is_none());

            // the one that is here is the latest
            let done = |path: PathBuf| {
                Job::spawn(
                    "Jinson".into(),
                    "Downloading",
                    || {},
                    move |send| {
                        send(crate::jobs::JobEvent::Done(path));
                    },
                )
            };
            app.jinson.job = Some(done(old.clone()));
            let found = until(&mut app, &ctx, "You have the latest version.");
            assert!(!found.contains_key("Jinson is in your Downloads folder."));
            assert_eq!(app.stored.jinson_file(), Some(old.clone()));

            // a newer one takes its place on the card, and the file of the old one stays
            let new = dir.join("jinson-0.0.2-x86_64.AppImage");
            std::fs::write(&new, "x").unwrap();
            app.jinson.job = Some(done(new.clone()));
            let found = until(&mut app, &ctx, "Jinson is in your Downloads folder.");
            assert!(!found.contains_key("Get the latest version"));
            assert_eq!(app.stored.jinson_file(), Some(new));
            assert!(old.is_file());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_update_leaves_the_jinson_there_to_be_opened() {
        let dir = scratch("jin-stays");
        let (mut app, ctx, _) = opened(&dir, linux());
        has(&mut app, &dir.join("jinson-0.0.1-x86_64.AppImage"));
        app.jinson.job = Some(Job::spawn(
            "Jinson".into(),
            "Downloading",
            || {},
            |send| {
                send(crate::jobs::JobEvent::Failed("no answer".into()));
            },
        ));
        let found = until(&mut app, &ctx, "Jinson could not be downloaded: no answer");
        // the tallest the card is, in the smallest window
        assert!(found.contains_key("Open Jinson") && found.contains_key("Get the latest version"));
        let small = egui::vec2(640.0, 440.0);
        let mut found = Words::new();
        for _ in 0..5 {
            found = rects(&frame_sized(&mut app, &ctx, small, Vec::new()));
        }
        assert!(found["Talk to your computer"].top() >= 0.0);
        assert!(found["Read the disclaimer first"].bottom() < found["Help"].top());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_package_of_a_store_starts_no_jinson_that_another_package_downloaded() {
        let dir = scratch("jin-store");
        let (mut app, ctx, _) = opened(&dir, jinson::offer("linux", "x86_64", "snap"));
        has(&mut app, &dir.join("jinson-1.0.0-x86_64.AppImage"));
        let found = words(&mut app, &ctx);
        assert!(!found.contains_key("Open Jinson"));
        assert!(found.contains_key(SITE_BUTTON), "{:?}", found.keys());
        assert!(!found.contains_key("Show the file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_goes_on_with_the_card_closed_and_there_is_one_at_a_time() {
        let dir = scratch("jin-behind");
        let (mut app, ctx, _) = opened(&dir, linux());
        app.jinson.job = Some(endless(Some(49_000_000)));
        until(&mut app, &ctx, "29 of 49 MB");
        click(&mut app, &ctx, egui::pos2(600.0, 200.0));
        assert!(!card_is_open(&mut app, &ctx));
        app.poll_jinson(&ctx);
        assert!(app.jinson.job.is_some());
        let icon = egui::pos2(150.0, words(&mut app, &ctx)["Help"].center().y);
        click(&mut app, &ctx, icon);
        let found = words(&mut app, &ctx);
        assert!(found.contains_key("29 of 49 MB") && found.contains_key("Cancel"));
        assert!(!found.contains_key(GET) && !found.contains_key(SITE_BUTTON));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_of_no_known_size_shows_no_numbers() {
        let dir = scratch("jin-unknown");
        let (mut app, ctx, _) = opened(&dir, linux());
        app.jinson.job = Some(endless(None));
        let found = until(&mut app, &ctx, "Downloading Jinson");
        assert!(
            !found.keys().any(|k| k.starts_with("29")),
            "{:?}",
            found.keys()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelling_says_nothing_and_a_cancelled_job_is_no_failure() {
        let dir = scratch("jin-quiet");
        let (mut app, ctx, _) = opened(&dir, linux());
        app.jinson.job = Some(Job::spawn(
            "Jinson".into(),
            "Downloading",
            || {},
            |send| {
                send(crate::jobs::JobEvent::Failed(CANCELLED.into()));
            },
        ));
        until(&mut app, &ctx, GET);
        assert_eq!(app.jinson.note, None);
        assert!(!app.log_lines.iter().any(|l| l.contains("could not")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_note_goes_with_the_next_thing_that_is_pressed() {
        let dir = scratch("jin-note");
        let (mut app, ctx, _) = opened(&dir, linux());
        app.jinson.note = Some("Jinson could not be downloaded: no answer".to_string());
        let found = words(&mut app, &ctx);
        assert!(found.contains_key("Jinson could not be downloaded: no answer"));
        pages_of(&mut app, &ctx, found[SITE_BUTTON].center());
        assert_eq!(app.jinson.note, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_note_stays_on_the_card_and_the_card_in_the_window() {
        let dir = scratch("jin-long");
        let (mut app, ctx, _) = opened(&dir, linux());
        let note = "Jinson could not be downloaded: ".to_string()
            + &"/home/someone/with-a-very-long-folder-name-and-no-place-to-break".repeat(3);
        app.jinson.note = Some(note.clone());
        // the smallest the window can be
        let small = egui::vec2(640.0, 440.0);
        let mut found = Words::new();
        for _ in 0..5 {
            found = rects(&frame_sized(&mut app, &ctx, small, Vec::new()));
        }
        assert!(found[&note].width() <= WIDTH, "{:?}", found[&note]);
        assert!(found["Talk to your computer"].top() >= 0.0);
        assert!(found["Read the disclaimer first"].bottom() < found["Help"].top());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_was_downloaded_is_written_down_and_the_rest_of_the_settings_kept() {
        let dir = scratch("jin-kept");
        let (mut app, ctx, _) = opened(&dir, linux());
        let file = dir.join("jinson-1.0.0-x86_64.AppImage");
        std::fs::write(&file, "x").unwrap();
        let came = file.clone();
        app.jinson.job = Some(Job::spawn(
            "Jinson".into(),
            "Downloading",
            || {},
            |send| {
                send(crate::jobs::JobEvent::Done(came));
            },
        ));
        until(&mut app, &ctx, "Jinson is in your Downloads folder.");
        let read = crate::settings::Settings::load_from(&dir.join("settings.json"));
        assert_eq!(read.jinson_file(), Some(file.clone()));
        assert_eq!(read.chosen_engine(), app.stored.chosen_engine());
        let line = format!("Jinson is in {}", file.display());
        assert!(app.log_lines.contains(&line), "{:?}", app.log_lines);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn why_jinson_did_not_start_is_what_happened() {
        let dir = scratch("jin-start");
        let (mut app, ctx, _) = opened(&dir, linux());
        let file = dir.join("jinson-1.0.0-x86_64.AppImage");
        // not a program: the system's own words, and nothing about Ubuntu
        has(&mut app, &file);
        let found = words(&mut app, &ctx);
        click(&mut app, &ctx, found["Open Jinson"].center());
        app.poll_jinson(&ctx);
        let note = app.jinson.note.clone().unwrap();
        assert!(note.starts_with("Jinson did not start: "), "{note}");
        assert!(
            note.contains("denied") && !note.contains("Ubuntu"),
            "{note}"
        );
        assert!(app.log_lines.contains(&note));
        // it can be pressed again; this time it is a program that ends at once with an error
        crate::testkit::procs::write_script(&dir, "jinson-1.0.0-x86_64.AppImage", "exit 3");
        let found = words(&mut app, &ctx);
        click(&mut app, &ctx, found["Open Jinson"].center());
        assert_eq!(app.jinson.note, None);
        let found = until(
            &mut app,
            &ctx,
            "Jinson did not start. It needs Ubuntu 24.04, or another Linux as new.",
        );
        assert!(found.contains_key("Open Jinson"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn with_the_sidebar_put_away_there_is_no_icon_and_no_card() {
        let dir = scratch("jin-away");
        let (mut app, ctx, _) = opened(&dir, linux());
        app.sidebar_open = false;
        for _ in 0..30 {
            words(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let found = words(&mut app, &ctx);
        assert!(!found.contains_key("Help") && !found.contains_key("Talk to your computer"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn megabytes_are_rounded() {
        let of = [0, 499_999, 500_000, 1_000_000, 49_499_999, 49_500_000];
        assert_eq!(of.map(megabytes), [0, 0, 1, 1, 49, 50]);
    }
}
