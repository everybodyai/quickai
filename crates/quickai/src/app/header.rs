//! What the old title row of the main window had and the new layout keeps: the Settings toggle, and the logo, which
//! the About window shows. The layout itself is `shell.rs`.

use eframe::egui;

use super::App;

/// The pixels the logo is made at once: three times what it is drawn at in the About window, for screens that have
/// more than one pixel to a point.
const LOGO_PIXELS: usize = 144;

impl App {
    /// What the Settings button and menu item do: open the settings, or close them. Closing them so is closing them, as
    /// the window's own close button and their Close button do, so what was changed in them is written then (it
    /// was not: a Python or an architecture typed in Settings was lost to anyone who closed the window with the
    /// icon and then quit).
    pub(super) fn toggle_settings(&mut self) {
        if self.show_settings {
            self.close_settings();
        } else {
            self.settings_opening();
            self.show_settings = true;
        }
    }

    /// The logo, drawn from the application's icon, `points` wide: made once.
    pub(super) fn show_logo(&mut self, ui: &mut egui::Ui, points: f32) {
        let texture = self.logo_texture(ui.ctx());
        ui.add(
            egui::Image::new((texture, egui::Vec2::splat(points)))
                .fit_to_exact_size(egui::Vec2::splat(points)),
        );
    }

    /// The logo's texture, made once from the application's icon.
    pub(super) fn logo_texture(&mut self, ctx: &egui::Context) -> egui::TextureId {
        self.logo
            .get_or_insert_with(|| {
                let icon = crate::app_icon();
                let pixels = shrink(
                    &icon.rgba,
                    icon.width as usize,
                    icon.height as usize,
                    LOGO_PIXELS,
                );
                ctx.load_texture(
                    "quickai-logo",
                    egui::ColorImage::from_rgba_unmultiplied([LOGO_PIXELS, LOGO_PIXELS], &pixels),
                    egui::TextureOptions::LINEAR,
                )
            })
            .id()
    }
}

/// `rgba`, a `width` by `height` picture, made `size` by `size` pixels by taking the mean of the pixels
/// that fall in each of the new ones (the colours weighed by how opaque they are, so that the edge of the
/// picture does not get a dark rim).
fn shrink(rgba: &[u8], width: usize, height: usize, size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    for y in 0..size {
        let y0 = y * height / size;
        let y1 = ((y + 1) * height / size).max(y0 + 1).min(height);
        for x in 0..size {
            let x0 = x * width / size;
            let x1 = ((x + 1) * width / size).max(x0 + 1).min(width);
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * width + sx) * 4;
                    let alpha = u64::from(rgba[i + 3]);
                    r += u64::from(rgba[i]) * alpha;
                    g += u64::from(rgba[i + 1]) * alpha;
                    b += u64::from(rgba[i + 2]) * alpha;
                    a += alpha;
                    n += 1;
                }
            }
            let o = (y * size + x) * 4;
            if let (Some(red), Some(green), Some(blue)) =
                (r.checked_div(a), g.checked_div(a), b.checked_div(a))
            {
                out[o] = red as u8;
                out[o + 1] = green as u8;
                out[o + 2] = blue as u8;
            }
            out[o + 3] = (a / n.max(1)) as u8;
        }
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use super::super::chat::Turn;
    use super::super::{theme, Tab};
    use super::*;
    use crate::config::{build_registry, ConfigDirs};
    use crate::settings::Settings;
    use crate::testkit::scratch;

    const GB: u64 = 1024 * 1024 * 1024;

    /// An application of an engine, with models in `dir/models` and nothing bundled.
    pub(in crate::app) fn app_in(dir: &Path, engine: &str) -> App {
        let mut settings = Settings::default();
        settings.set_chosen_engine(engine);
        settings.models_dir_override = Some(dir.join("models").display().to_string());
        let mut app = App::build_in(
            settings,
            build_registry(&ConfigDirs::default()),
            16 * GB,
            Vec::new(),
            Some(dir.join("settings.json")),
            Some(dir.join("data").display().to_string()),
        );
        app.config_dirs = ConfigDirs {
            user: Some(dir.join("config")),
            data: Some(dir.join("data")),
            ..ConfigDirs::default()
        };
        app.reload_configurations();
        app.find_active_configuration();
        app.bundled_models_dir = dir.join("bundled");
        // the engine's program is there (a file is all the window looks for): the page is the model's, not the one that
        // installs the engine (WP4.31)
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        app.binary = bin.join(engine);
        std::fs::write(&app.binary, "").unwrap();
        app
    }

    /// A model file of this many bytes (a hole: it costs the disk nothing) as the only one.
    fn only_model(app: &mut App, dir: &Path, name: &str, bytes: u64) {
        let folder = dir.join("models");
        std::fs::create_dir_all(&folder).unwrap();
        for old in std::fs::read_dir(&folder).unwrap() {
            std::fs::remove_file(old.unwrap().path()).unwrap();
        }
        std::fs::File::create(folder.join(name))
            .unwrap()
            .set_len(bytes)
            .unwrap();
        app.models = app.scan_models();
        app.selected = 0;
    }

    /// One frame of the whole window (the menu bar, the list of models, the page with its tabs, the status bar and the
    /// windows over them), in a window of the size tests use. `_whole` is what the frame of the old title row was asked:
    /// the window is drawn whole either way.
    fn frame(app: &mut App, ctx: &egui::Context, _whole: bool) -> egui::FullOutput {
        frame_with(app, ctx, true, Vec::new())
    }

    /// `frame`, with what the pointer and the keyboard did since the one before.
    fn frame_with(
        app: &mut App,
        ctx: &egui::Context,
        _whole: bool,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        frame_sized(app, ctx, egui::vec2(760.0, 560.0), events)
    }

    /// `frame_with`, in a window of `size`.
    pub(in crate::app) fn frame_sized(
        app: &mut App,
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            app.show_window(ui);
            // the windows of the main window (UI v2): Add a model, Connect an app, Help
            app.show_add_model_window(ui.ctx());
            app.show_connect_popover(ui.ctx());
            app.show_help_window(ui.ctx());
        });
        output.textures_delta.clear();
        output
    }

    pub(in crate::app) fn settled(
        app: &mut App,
        ctx: &egui::Context,
        whole: bool,
    ) -> egui::FullOutput {
        let mut output = frame(app, ctx, whole);
        for _ in 0..3 {
            output = frame(app, ctx, whole);
        }
        output
    }

    /// The person clicks `at`: the pointer goes there, presses and lets go, a frame each.
    pub(in crate::app) fn click(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            Vec::new(),
        ] {
            frame_with(app, ctx, true, events);
        }
    }

    /// The rectangle each text of a frame is drawn in, by text.
    pub(in crate::app) fn rects(output: &egui::FullOutput) -> BTreeMap<String, egui::Rect> {
        fn walk(shape: &egui::epaint::Shape, into: &mut BTreeMap<String, egui::Rect>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, into)),
                egui::epaint::Shape::Text(t) => {
                    into.insert(
                        t.galley.text().to_string(),
                        t.galley.rect.translate(t.pos.to_vec2()),
                    );
                }
                _ => {}
            }
        }
        let mut into = BTreeMap::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut into);
        }
        into
    }

    /// Every place `text` is drawn, in the order drawn: "This computer" is at the top of the list and in the status bar.
    fn rects_of(output: &egui::FullOutput, text: &str) -> Vec<egui::Rect> {
        fn walk(shape: &egui::epaint::Shape, text: &str, into: &mut Vec<egui::Rect>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, text, into)),
                egui::epaint::Shape::Text(t) if t.galley.text() == text => {
                    into.push(t.galley.rect.translate(t.pos.to_vec2()));
                }
                _ => {}
            }
        }
        let mut into = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, text, &mut into);
        }
        into
    }

    /// Where the page draws `name` as its heading: the name is in the list on the left too, and the heading is the one
    /// further right.
    fn heading_of(found: &BTreeMap<String, egui::Rect>, name: &str) -> egui::Rect {
        let rect = *found
            .get(name)
            .unwrap_or_else(|| panic!("{name}: {:?}", found.keys()));
        assert!(
            rect.left() > 170.0,
            "{name} is drawn only in the list: {rect:?}"
        );
        rect
    }

    /// The rectangles of a frame that are filled with this colour.
    fn filled_with(output: &egui::FullOutput, color: egui::Color32) -> Vec<egui::Rect> {
        fn walk(shape: &egui::epaint::Shape, color: egui::Color32, into: &mut Vec<egui::Rect>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, color, into)),
                egui::epaint::Shape::Rect(r) if r.fill == color => into.push(r.rect),
                _ => {}
            }
        }
        let mut into = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, color, &mut into);
        }
        into
    }

    /// What is filled with the accent, of the theme drawn (a context starts in dark): the green buttons.
    fn greens(output: &egui::FullOutput) -> Vec<egui::Rect> {
        [
            theme::palette_of(true).accent,
            theme::palette_of(false).accent,
        ]
        .iter()
        .flat_map(|c| filled_with(output, *c))
        .collect()
    }

    /// The green button on the row of `name`, at its right: Start, which is a picture.
    fn green_beside(output: &egui::FullOutput, name: egui::Rect) -> Option<egui::Rect> {
        greens(output)
            .into_iter()
            .find(|r| (r.center().y - name.center().y).abs() < 12.0 && r.left() > name.right())
    }

    /// I10 (C203): what the server is doing is said in the bar over the page, after the name, and where the models run at
    /// the top of the sidebar, with the log or the live traffic open under the page or not. There is no status bar.
    #[test]
    fn p3_i10_the_bar_says_what_the_server_is_doing_and_the_sidebar_where_it_runs() {
        let dir = scratch("z10");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let ctx = egui::Context::default();
        for (live, dock) in [(false, false), (false, true), (true, true)] {
            app.enable_traffic_proxy = live;
            app.dock_open = dock;
            app.active_tab = if live { Tab::Live } else { Tab::Main };
            let output = settled(&mut app, &ctx, false);
            let found = rects(&output);
            let state = *found
                .get("Stopped")
                .unwrap_or_else(|| panic!("Stopped ({live}, {dock}): {:?}", found.keys()));
            let name = heading_of(&found, "Small-Q4_K_M.gguf");
            assert!(
                state.center().y < 56.0 && (state.center().y - name.center().y).abs() < 6.0,
                "{live}, {dock}: {state:?} is not in the bar beside {name:?}"
            );
            assert!(state.left() > name.right(), "{state:?} {name:?}");
            // where the models run: the box at the top of the sidebar, and nowhere at the foot of the window
            let places = rects_of(&output, "This computer");
            assert!(!places.is_empty(), "{:?}", found.keys());
            assert!(
                places
                    .iter()
                    .all(|r| r.left() < 240.0 && r.center().y < 120.0),
                "{live}, {dock}: {places:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_i11_the_speed_of_the_model_is_a_word_of_its_row_in_the_list_and_not_under_its_name() {
        let dir = scratch("z11");
        let mut app = app_in(&dir, "llamacpp");
        let ctx = egui::Context::default();
        // a model a sixteenth of the memory is fast; one that is most of it is slower (C185: what is said of a model is
        // in its row of the list, coloured, and the head of the page is its name and how it runs)
        for (name, bytes, said) in [
            ("Small-Q4_K_M.gguf", GB, "fast"),
            ("Large-Q4_K_M.gguf", 12 * GB, "slower"),
        ] {
            only_model(&mut app, &dir, name, bytes);
            let found = rects(&settled(&mut app, &ctx, true));
            let row = found
                .iter()
                .find(|(text, _)| text.split(" · ").any(|word| word == said))
                .unwrap_or_else(|| panic!("{said}: {:?}", found.keys()))
                .1;
            assert!(row.left() < 170.0, "{name}: {row:?} is not in the list");
            assert!(
                !found.keys().any(|text| text.contains("on this computer")),
                "{name}: {:?}",
                found.keys()
            );
        }
        // an engine with no list of models to start has no model to say it of
        let mut comfy = app_in(&dir, "comfyui");
        let found = rects(&settled(&mut comfy, &ctx, true));
        assert!(
            !found
                .keys()
                .any(|text| text.split(" · ").any(|w| w == "fast" || w == "slower")),
            "{:?}",
            found.keys()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_i13_the_logo_is_made_smaller_without_a_dark_rim_at_the_edge_of_the_picture() {
        // a red pixel with a transparent one beside it is red and half as opaque, not a darker red
        assert_eq!(
            shrink(&[255, 0, 0, 255, 0, 0, 0, 0], 2, 1, 1),
            vec![255, 0, 0, 127]
        );
        // a picture of one colour stays that colour, and the size is the one asked for
        let blue: Vec<u8> = std::iter::repeat_n([10u8, 20, 200, 255], 16 * 16)
            .flatten()
            .collect();
        let small = shrink(&blue, 16, 16, 4);
        assert_eq!(small.len(), 4 * 4 * 4);
        assert!(small.chunks(4).all(|pixel| pixel == [10, 20, 200, 255]));
        // nothing at all stays nothing
        assert!(shrink(&[0u8; 8 * 8 * 4], 8, 8, 2)
            .iter()
            .all(|byte| *byte == 0));
    }

    #[test]
    fn p3_i12_while_the_server_is_stopped_the_one_green_button_is_start() {
        let dir = scratch("z12");
        let mut app = app_in(&dir, "llamacpp");
        let ctx = egui::Context::default();
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let output = settled(&mut app, &ctx, true);
        let found = rects(&output);
        // the one green button is Start: a play button, named when the pointer rests on it
        let green = greens(&output);
        assert_eq!(green.len(), 1, "{green:?}");
        let start = &green[0];
        // and Start is beside the model's name, at the right end of its row (UI v2: there is no toolbar)
        let name = heading_of(&found, &app.models[0].display);
        assert!(
            (start.center().y - name.center().y).abs() < 12.0 && start.left() > name.right(),
            "{start:?} is not beside {name:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_i12b_an_ollama_with_no_models_listed_yet_has_start_over_the_box_that_adds_one() {
        // Ollama lists its models once it runs: a first run has none, and Start must not be out of reach (UI v2 had only the
        // box that adds a model there, and no way to start Ollama to see the ones it has)
        let dir = scratch("z12b");
        let mut app = app_in(&dir, "ollama");
        std::fs::write(dir.join("ollama"), "").unwrap();
        app.binary = dir.join("ollama");
        app.models.clear();
        let ctx = egui::Context::default();
        let output = settled(&mut app, &ctx, true);
        let found = rects(&output);
        let name = heading_of(&found, "Ollama");
        let start = green_beside(&output, name)
            .unwrap_or_else(|| panic!("a green play button beside {name:?}: {:?}", found.keys()));
        assert!(
            (start.center().y - name.center().y).abs() < 12.0 && start.left() > name.right(),
            "{start:?} is not beside {name:?}"
        );
        let title = found
            .get("Add your first model")
            .unwrap_or_else(|| panic!("the box that adds a model: {:?}", found.keys()));
        assert!(start.bottom() < title.top(), "{start:?} {title:?}");
        // and its log under the page, from ︽ Log at its foot (C203, C208): the crash panel sends the person to it
        app.dock_open = true;
        let found = rects(&settled(&mut app, &ctx, true));
        let title = *found
            .get("Add your first model")
            .unwrap_or_else(|| panic!("the box that adds a model: {:?}", found.keys()));
        let log = found
            .get("Log")
            .unwrap_or_else(|| panic!("the log under the page: {:?}", found.keys()));
        assert!(log.top() > title.bottom(), "{log:?} {title:?}");
        // llama.cpp's first run has no Start: there is nothing to start until a model is added
        let mut llama = app_in(&dir, "llamacpp");
        llama.models.clear();
        let output = settled(&mut llama, &ctx, true);
        let found = rects(&output);
        let title = *found
            .get("Add your first model")
            .unwrap_or_else(|| panic!("{:?}", found.keys()));
        let green = greens(&output)
            .iter()
            .filter(|r| r.bottom() < title.top())
            .count();
        assert_eq!(
            green,
            0,
            "a green button over the title: {:?}",
            found.keys()
        );
        // the only Log is the strip's at the foot of the page, which brings the log up (C208)
        if let Some(log) = found.get("Log") {
            assert!(log.top() > title.bottom() + 100.0, "{log:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_i14_a_download_that_failed_says_so_under_the_box_it_was_asked_for_in_until_it_is_dismissed(
    ) {
        let dir = scratch("z14");
        let mut app = app_in(&dir, "llamacpp");
        let ctx = egui::Context::default();
        let said = |found: &BTreeMap<String, egui::Rect>| {
            found.keys().any(|text| text.starts_with("Download failed"))
        };
        assert!(!said(&rects(&settled(&mut app, &ctx, true))));

        // the log has it too: it is in a card under the box of Add a model (on the page of a first run, as here)
        app.catalog.note =
            Some("Download failed: tango-Q4_K_M.gguf does not match the checksum".into());
        let found = rects(&settled(&mut app, &ctx, true));
        let (_, note) = found
            .iter()
            .find(|(text, _)| text.starts_with("Download failed"))
            .unwrap_or_else(|| panic!("the failure in the window: {:?}", found.keys()));
        let get = found
            .get("Search, or paste a link or file path")
            .expect("the box it was asked for in");
        assert!(note.top() > get.bottom(), "{note:?} is not under {get:?}");

        // Dismiss takes it away
        let dismiss = found.get("Dismiss").expect("a button to dismiss it");
        click(&mut app, &ctx, dismiss.center());
        assert_eq!(app.catalog.note, None);
        assert!(!said(&rects(&settled(&mut app, &ctx, true))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A model of the picker, as an engine that lists its models, or the folder of the bundled ones, gave it.
    fn listed(name: &str, note: &str) -> crate::models::ModelEntry {
        crate::models::ModelEntry {
            filename: name.to_string(),
            path: std::path::PathBuf::new(),
            display: name.to_string(),
            note: note.to_string(),
            bundled: false,
            size_bytes: 6 * GB,
            companions: Vec::new(),
            mode: None,
        }
    }

    /// I24 (C185, C203): what is said of a listed model is in its row of the list; the bar is its name and what it is
    /// doing, and how it runs is in the panel at the right.
    #[test]
    fn p3_i24_what_is_said_of_a_listed_model_is_in_its_row_and_how_it_runs_in_the_panel() {
        let dir = scratch("z24");
        let mut app = app_in(&dir, "ollama");
        // an Ollama that is installed (a page of its own installs one that is not)
        std::fs::write(dir.join("ollama"), "").unwrap();
        app.binary = dir.join("ollama");
        let ctx = egui::Context::default();
        app.models = vec![listed("qwen3-vl:8b", "completion, vision, tools, thinking")];
        app.selected = 0;
        app.recommended_filename = Some("qwen3-vl:8b".to_string());
        app.named.stale = true;
        // the panel opened with the bar's button (the window of these tests is too narrow for it to show by itself)
        app.panel_open = true;
        app.panel_asked = true;
        let found = rects(&settled(&mut app, &ctx, true));
        let heading = heading_of(&found, "qwen3-vl:8b");
        assert!(heading.center().y < 56.0, "{heading:?} is not in the bar");
        // how it runs: the panel's Context (C212)
        let get = *found
            .get("Context")
            .unwrap_or_else(|| panic!("the panel's Context: {:?}", found.keys()));
        assert!(
            get.left() > heading.left() + 200.0 && get.top() > 56.0,
            "{get:?} is not in the panel at the right"
        );
        for text in [
            "vision",
            "tools",
            "thinking",
            "★ Recommended",
            "Fast on this computer",
        ] {
            assert!(
                !found.contains_key(text),
                "{text} is still a chip: {:?}",
                found.keys()
            );
        }
        // in the list: recommended in the row of the model, and that the list is from the last run at its head
        let row = found
            .iter()
            .find(|(text, _)| text.split(" · ").any(|w| w == "recommended"))
            .unwrap_or_else(|| panic!("the row's facts: {:?}", found.keys()))
            .1;
        assert!(row.left() < 170.0, "{row:?} is not in the list");
        let stale = found
            .get("· from the last run")
            .unwrap_or_else(|| panic!("from the last run: {:?}", found.keys()));
        assert!(
            stale.left() < 170.0 && stale.top() < row.top(),
            "{stale:?} {row:?}"
        );
        // and nothing says `completion`, which every model that chats can do
        assert!(
            !found.keys().any(|text| text.contains("completion")),
            "{:?}",
            found.keys()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_i25_a_note_is_cut_at_its_first_sentence_and_how_a_model_starts_is_a_word_of_its_row() {
        use super::super::shell::{first_sentence, split_mode};
        assert_eq!(first_sentence("A, b. C d."), "A, b.");
        assert_eq!(first_sentence("One sentence."), "One sentence.");
        assert_eq!(first_sentence("No stop at all"), "No stop at all");
        assert_eq!(first_sentence(""), "");
        let (note, mode) = split_mode("A note. Starts as an embedding server.");
        assert_eq!(
            (note, mode.map(|m| m.text)),
            ("A note.", Some("embedding server".to_string()))
        );
        let (note, mode) = split_mode("Only a note.");
        assert_eq!((note, mode.is_none()), ("Only a note.", true));

        let dir = scratch("z25");
        let mut app = app_in(&dir, "llamacpp");
        let ctx = egui::Context::default();
        let mut model = listed("Embed-Q8_0.gguf", "");
        model.note =
            "Turns text into numbers for the tests. Starts as an embedding server.".to_string();
        app.models = vec![model];
        app.selected = 0;
        // the note is the model's hover in the list, and is not drawn in the page (C185); how it starts is a word of
        // its row
        let found = rects(&settled(&mut app, &ctx, true));
        assert!(
            !found
                .keys()
                .any(|text| text.contains("Turns text into numbers") || text.contains("Starts as")),
            "{:?}",
            found.keys()
        );
        let detail = app.row_facts(&app.models[0], false, app.speed_basis());
        let hover = app.row_hover(&app.models[0], false, app.speed_basis());
        assert!(
            detail.iter().any(|(word, _)| word == "embedding server"),
            "{detail:?}"
        );
        assert!(
            hover.contains("Turns text into numbers for the tests.")
                && hover.contains("Starts as an embedding server."),
            "{hover}"
        );
        let row = found
            .iter()
            .find(|(text, _)| text.split(" · ").any(|w| w == "embedding server"))
            .unwrap_or_else(|| panic!("the row's words: {:?}", found.keys()))
            .1;
        assert!(row.left() < 170.0, "{row:?}");
        // a mode this engine does not have is said in its row, in the colour of a warning
        app.models[0].note =
            "It is meant to start in the mode `rerank`, which this engine does not have."
                .to_string();
        let detail = app.row_facts(&app.models[0], false, app.speed_basis());
        assert!(
            detail
                .iter()
                .any(|(word, color)| word == "mode this engine lacks" && color.is_some()),
            "{detail:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A look-up that is over and found `entries` of a card with the one row of buttons each: the first has
    /// `latest`, the second two sizes in the one row and a bundle in another.
    fn looked_up(app: &mut App, status: &str) {
        use quickai_core::lookup::present::{Entry, Fetch, Offer};
        let offer = |label: &str, bundle: Option<&str>| Offer {
            bundle: bundle.map(str::to_string),
            label: label.to_string(),
            hover: format!("Pull {label}"),
            bytes: Some(1),
            estimated: true,
            class: None,
            recommended: false,
            fetch: Fetch::Reference(label.to_string()),
        };
        let entry = |name: &str, offers: Vec<Offer>| Entry {
            key: format!("k:{name}"),
            name: name.to_string(),
            description: format!("What {name} is."),
            downloads: None,
            likes: None,
            tags: Vec::new(),
            model_type: Some("chat".to_string()),
            offers,
            card: None,
        };
        app.lookup.open = true;
        app.lookup.status = status.to_string();
        app.lookup.entries = vec![
            entry("plain", vec![offer("latest", None)]),
            entry(
                "bundled",
                vec![offer("Q4", None), offer("Q4 with eyes", Some("vision"))],
            ),
        ];
    }

    #[test]
    fn p3_i27_a_look_up_that_found_models_says_its_count_once_and_a_model_has_its_sizes_beside_its_name(
    ) {
        let dir = scratch("z27");
        // (llama.cpp, which is always there: the results are under the box of Add a model, on the page of a first run)
        let mut app = app_in(&dir, "llamacpp");
        let ctx = egui::Context::default();
        app.model_input = "qwen".to_string();
        looked_up(
            &mut app,
            "Found 2 models in ollama.com's library. There are more: type some words to narrow the search.",
        );
        app.lookup.words = "qwen".to_string();
        let found = rects(&settled(&mut app, &ctx, true));
        // the heading has the words and the count; the sentence that said it again is not drawn, and what it added is,
        // under the heading
        let heading = found
            .get("Results for \"qwen\"")
            .expect("the heading of the results");
        assert!(found.contains_key("· 2"), "{:?}", found.keys());
        assert!(
            !found.keys().any(|text| text.starts_with("Found ")),
            "{:?}",
            found.keys()
        );
        let more = found
            .get("There are more: type some words to narrow the search.")
            .expect("what the sentence added");
        assert!(more.top() > heading.bottom(), "{more:?} {heading:?}");
        // a model is a row: its name, what it is under it, and its Get on the line of its name, at the right
        let (name, said) = (found["plain"], found["What plain is."]);
        assert!(said.top() > name.bottom(), "{said:?} {name:?}");
        let (name, get) = (found["bundled"], found["Get"]);
        assert!(
            (get.center().y - name.center().y).abs() < 14.0 && get.left() > name.right(),
            "{get:?} is not beside {name:?}"
        );
        // the sizes are in the ▾ of the button, not on the page
        assert!(
            !found.contains_key("latest") && !found.contains_key("Q4 with eyes"),
            "{:?}",
            found.keys()
        );

        // when it could not look, or found nothing, its sentence is what is said
        app.lookup.status = "ollama.com did not answer.".to_string();
        app.lookup.failed = true;
        let found = rects(&settled(&mut app, &ctx, true));
        assert!(
            found.contains_key("ollama.com did not answer."),
            "{:?}",
            found.keys()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- UI v2 (C175 to C180) ---------------------------------------------------------------------------------

    /// A key pressed with Ctrl (Cmd on a Mac), as one frame of events.
    fn command_key(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]
    }

    /// C203, C206: there is no menu bar; the QuickAI menu at the top of the sidebar has Settings, Configurations and Quit,
    /// and the theme, Help, Report a problem and About are at the foot of the sidebar (the Models menu's in the + of the
    /// list).
    #[test]
    fn p3_i45_the_quickai_menu_has_settings_configurations_and_quit() {
        let dir = scratch("v3-menu");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let ctx = egui::Context::default();
        let found = rects(&settled(&mut app, &ctx, true));
        for gone in ["File", "Models", "View", "Server"] {
            assert!(!found.contains_key(gone), "{gone} is still drawn");
        }
        let menu = *found
            .get("QuickAI")
            .unwrap_or_else(|| panic!("QuickAI: {:?}", found.keys()));
        assert!(menu.left() < 240.0 && menu.center().y < 40.0, "{menu:?}");
        click(&mut app, &ctx, menu.center());
        let found = rects(&settled(&mut app, &ctx, true));
        for item in ["Settings…", "Configurations…", "Quit"] {
            assert!(found.contains_key(item), "{item}: {:?}", found.keys());
        }
        for gone in ["Theme", "Help…", "Report a problem…", "About QuickAI"] {
            assert!(
                !found.contains_key(gone),
                "{gone} is in it: {:?}",
                found.keys()
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// C203: the + of the list has what the Models menu had: Add a model, Recommended, the models folder and Refresh.
    #[test]
    fn p3_i45b_the_plus_of_the_list_has_what_the_models_menu_had() {
        let dir = scratch("v3-plus");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let ctx = egui::Context::default();
        let found = rects(&settled(&mut app, &ctx, true));
        let models = *found
            .get("MODELS")
            .unwrap_or_else(|| panic!("MODELS: {:?}", found.keys()));
        // the + is at the right end of the row of MODELS, in the sidebar
        click(
            &mut app,
            &ctx,
            egui::pos2(240.0 - 10.0 - 13.0, models.center().y),
        );
        let found = rects(&settled(&mut app, &ctx, true));
        for item in [
            "Add a model…",
            "Recommended…",
            "Open the models folder",
            "Refresh the list",
        ] {
            assert!(found.contains_key(item), "{item}: {:?}", found.keys());
        }
        click(&mut app, &ctx, found["Add a model…"].center());
        assert!(app.add_model_open, "Add a model opens");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One frame of the whole window at `width` (and 680 high, as the suites have it): what it drew, by text.
    fn at_width(app: &mut App, ctx: &egui::Context, width: f32) -> BTreeMap<String, egui::Rect> {
        let mut found = BTreeMap::new();
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 680.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| app.show_window(ui));
            output.textures_delta.clear();
            found = rects(&output);
        }
        found
    }

    /// Where the window marks `spot` in a frame of these tests (760 points wide): read in the frame, which is the only
    /// time a spot is known.
    fn spot(app: &mut App, ctx: &egui::Context, spot: super::super::help::Spot) -> egui::Rect {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(760.0, 560.0),
            )),
            ..Default::default()
        };
        let mut seen = None;
        let mut output = ctx.run_ui(raw, |ui| {
            app.show_window(ui);
            seen = super::super::help::spot_rect(ui.ctx(), spot);
        });
        output.textures_delta.clear();
        seen.unwrap_or_else(|| panic!("{spot:?} is not drawn"))
    }

    /// I42 (C203, H4): the panel at the right (how the model runs) shows by itself in a window wide enough for it, as the
    /// suites' 980 points are, and not in a narrower one, where the chat would have too little room; there « at the right
    /// end of the bar opens it, and » at the panel's own head puts it away, in a wide window too.
    #[test]
    fn p3_i42_the_panel_shows_by_itself_in_a_wide_window_and_the_bars_button_opens_it_in_a_narrow_one(
    ) {
        use super::super::help::Spot;
        let dir = scratch("u01");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let ctx = egui::Context::default();
        assert!(at_width(&mut app, &ctx, 980.0).contains_key("How it runs"));
        let narrow = at_width(&mut app, &ctx, 760.0);
        assert!(!narrow.contains_key("How it runs"), "{:?}", narrow.keys());
        // « at the right end of the bar opens it in the narrow window
        let show = spot(&mut app, &ctx, Spot::Change);
        assert!(
            show.center().y < 56.0 && show.right() > 760.0 - 40.0,
            "{show:?} is not at the right end of the bar"
        );
        click(&mut app, &ctx, show.center());
        let opened = at_width(&mut app, &ctx, 760.0);
        let title = *opened
            .get("How it runs")
            .unwrap_or_else(|| panic!("the panel, opened: {:?}", opened.keys()));
        assert!(
            title.left() > 760.0 - 460.0,
            "{title:?} is not at the right"
        );
        // » at the panel's head, beside its name, puts it away, and it stays away in the wide window too
        let hide = spot(&mut app, &ctx, Spot::Change);
        assert!(
            (hide.center().y - title.center().y).abs() < 14.0 && hide.left() > title.right(),
            "{hide:?} is not beside {title:?}"
        );
        click(&mut app, &ctx, hide.center());
        assert!(!at_width(&mut app, &ctx, 760.0).contains_key("How it runs"));
        assert!(!at_width(&mut app, &ctx, 980.0).contains_key("How it runs"));
        let show = spot(&mut app, &ctx, Spot::Change);
        assert!(show.center().y < 56.0, "{show:?} is not in the bar");
        click(&mut app, &ctx, show.center());
        assert!(at_width(&mut app, &ctx, 980.0).contains_key("How it runs"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// I43 (C203, C208): the log is under the page: ︽ Log in the strip at the page's foot brings it up (with the live
    /// traffic beside it when that is on) and ︾ at the right end of its tabs puts it away; a run that ends in a crash opens
    /// it by itself.
    #[test]
    fn p3_i43_the_log_opens_under_the_page_from_the_bar_and_by_itself_after_a_crash() {
        use super::super::help::Spot;
        let dir = scratch("u02");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        app.enable_traffic_proxy = true;
        let ctx = egui::Context::default();
        let found = rects(&settled(&mut app, &ctx, true));
        // put away, the log's tabs are not there; the only Log is the strip's, at the foot of the page
        assert!(!found.contains_key("Live traffic"));
        if let Some(log) = found.get("Log") {
            assert!(log.center().y > 560.0 - 28.0, "{log:?} is not the strip's");
        }
        let button = spot(&mut app, &ctx, Spot::LogTab);
        assert!(
            button.center().y > 560.0 - 28.0 && button.left() > 240.0,
            "{button:?} is not at the foot of the page"
        );
        click(&mut app, &ctx, button.center());
        let found = rects(&settled(&mut app, &ctx, true));
        let (log, live) = (found["Log"], found["Live traffic"]);
        assert!(
            log.top() > 280.0 && log.left() > 240.0,
            "{log:?} is not under the page"
        );
        assert!((log.center().y - live.center().y).abs() < 4.0 && log.right() < live.left());
        // ︾ at the right end of its tabs puts it away, and the strip is back
        click(
            &mut app,
            &ctx,
            egui::pos2(760.0 - 6.0 - 13.0, log.center().y),
        );
        assert!(!app.dock_open);
        let strip = spot(&mut app, &ctx, Spot::LogTab);
        assert!(strip.center().y > 560.0 - 28.0, "{strip:?}");
        // a run that ends in a crash: the log opens by itself, on the log
        app.active_tab = Tab::Live;
        app.session.report_start_failure(
            8080,
            "Small",
            "llama-server could not be found".into(),
            || {},
        );
        app.session.poll(&mut |_| {}, &mut |_| {});
        assert_eq!(app.session.state(), crate::events::ServerState::Crashed);
        app.follow_the_run();
        assert!(app.dock_open && app.active_tab == Tab::Main && app.log_unread);
        let found = rects(&settled(&mut app, &ctx, true));
        assert!(found.contains_key("Log"), "{:?}", found.keys());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// I44 (C203): Recommended and MCP servers in the sidebar are pages of the main window, in place of the chat, with the
    /// way back in the bar; Escape goes back too, and so does a model picked in the list.
    #[test]
    fn p3_i44_recommended_and_mcp_servers_are_pages_with_the_way_back_in_the_bar() {
        let dir = scratch("u03");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let ctx = egui::Context::default();
        // where Recommended is in the frame the click is made in (it is at the foot of the sidebar, C205)
        let found = rects(&settled(&mut app, &ctx, true));
        click(&mut app, &ctx, found["Recommended"].center());
        let page = at_width(&mut app, &ctx, 980.0);
        assert!(app.view == super::super::MainView::Recommended);
        assert!(
            page.contains_key("Recommended models") && page.contains_key("What do you want to do?"),
            "{:?}",
            page.keys()
        );
        assert!(
            page["Recommended models"].center().y < 56.0,
            "the page's name is in the bar"
        );
        assert!(!page.contains_key("How it runs"), "no panel on a page");
        // the way back, in the bar
        let back = egui::pos2(240.0 + 8.0 + 6.0 + 16.0, 28.0);
        click(&mut app, &ctx, back);
        assert!(
            app.view == super::super::MainView::Model,
            "the bar's way back"
        );
        // MCP servers, and Escape
        let found = rects(&settled(&mut app, &ctx, true));
        click(&mut app, &ctx, found["MCP servers"].center());
        let page = at_width(&mut app, &ctx, 980.0);
        assert!(app.view == super::super::MainView::Tools);
        assert!(
            page.contains_key("How to add and use them"),
            "{:?}",
            page.keys()
        );
        frame_with(
            &mut app,
            &ctx,
            true,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.view == super::super::MainView::Model, "Escape");
        // a model picked in the list shows its page
        app.view = super::super::MainView::Recommended;
        let found = at_width(&mut app, &ctx, 980.0);
        let row = found
            .iter()
            .find(|(t, r)| t.as_str() == "Small-Q4_K_M.gguf" && r.left() < 240.0)
            .map(|(_, r)| *r)
            .expect("the model in the list");
        click(&mut app, &ctx, row.center());
        assert!(app.view == super::super::MainView::Model, "a model picked");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_theme_is_changed_at_once_and_kept() {
        let dir = scratch("v2-theme");
        let mut app = app_in(&dir, "llamacpp");
        let ctx = egui::Context::default();
        let dark = app.dark_mode;
        app.set_dark_mode(&ctx, !dark);
        assert_eq!(app.dark_mode, !dark);
        assert_eq!(theme::is_dark(), !dark);
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(saved["dark_mode"], !dark, "{saved}");
        app.set_dark_mode(&ctx, dark);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ctrl_k_adds_a_model_and_ctrl_l_goes_to_the_chat() {
        let dir = scratch("v2-keys");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let ctx = egui::Context::default();
        app.active_tab = Tab::Main;
        settled(&mut app, &ctx, true);
        frame_with(&mut app, &ctx, true, command_key(egui::Key::K));
        assert!(app.add_model_open, "Ctrl+K opens Add a model");
        let found = rects(&settled(&mut app, &ctx, true));
        assert!(
            found.contains_key("Add a model") && found.contains_key("SUGGESTED FOR THIS COMPUTER"),
            "{:?}",
            found.keys()
        );
        app.add_model_open = false;
        // the chat is the page of the model (C203): from a page of the sidebar, Ctrl+L goes back to it
        app.view = super::super::MainView::Recommended;
        frame_with(&mut app, &ctx, true, command_key(egui::Key::L));
        assert!(
            app.view == super::super::MainView::Model,
            "Ctrl+L goes to the chat"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// I38 (C194, C203): Add a model, a model's details and About are windows of their own, as Settings and Help are, to be
    /// moved anywhere and made as big as the screen with the window manager's own buttons: a display that can open windows
    /// is asked for one of each, with its title and the application's icon, and the main window draws none of them. The
    /// recommended models are a page of the main window since UI v3 (C203). Escape in Add a model closes it; the window
    /// manager's close button closes each; asked for again while open, each comes to the front.
    #[test]
    fn p3_i38_add_a_model_recommended_details_and_about_are_windows_of_their_own() {
        use super::super::about_window::about_viewport;
        use super::super::add_model::add_model_viewport;
        use super::super::model_details::details_viewport;
        use std::cell::RefCell;
        use std::collections::{HashMap, HashSet};
        use std::rc::Rc;

        /// What a display that opens a window of its own for each viewport saw: what each window asked for and said, and
        /// what the person does in it (a key, its close button) in the next frame.
        #[derive(Default)]
        struct Display {
            windows: HashMap<egui::ViewportId, (egui::ViewportBuilder, String)>,
            keys: HashMap<egui::ViewportId, egui::Key>,
            closed: HashSet<egui::ViewportId>,
        }

        let dir = scratch("i38");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let ctx = egui::Context::default();
        let display = Rc::new(RefCell::new(Display::default()));
        ctx.set_embed_viewports(false);
        let inner = Rc::clone(&display);
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
            let egui::ImmediateViewport {
                ids,
                builder,
                mut viewport_ui_cb,
            } = viewport;
            let (key, closed) = {
                let mut display = inner.borrow_mut();
                (
                    display.keys.remove(&ids.this),
                    display.closed.remove(&ids.this),
                )
            };
            let mut info = egui::ViewportInfo::default();
            if closed {
                info.events.push(egui::ViewportEvent::Close);
            }
            let size = builder.inner_size.unwrap_or(egui::vec2(500.0, 500.0));
            let mut raw = egui::RawInput {
                viewport_id: ids.this,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events: key
                    .map(|key| {
                        vec![egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }]
                    })
                    .unwrap_or_default(),
                ..Default::default()
            };
            raw.viewports.insert(ids.this, info);
            let mut output = ctx.run_ui(raw, |ui| viewport_ui_cb(ui));
            output.textures_delta.clear();
            let said = rects(&output).into_keys().collect::<Vec<_>>().join("\n");
            inner.borrow_mut().windows.insert(ids.this, (builder, said));
        });
        // one frame of the main window with the four windows, as the application draws them: what the main window said
        let frame = |app: &mut App| {
            display.borrow_mut().windows.clear();
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(760.0, 560.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                app.show_window(ui);
                app.show_about_window(ui.ctx());
                app.show_model_details(ui.ctx());
                app.show_add_model_window(ui.ctx());
            });
            output.textures_delta.clear();
            rects(&output).into_keys().collect::<Vec<_>>().join("\n")
        };

        // closed, the display is asked for nothing
        frame(&mut app);
        assert!(display.borrow().windows.is_empty());

        // open, each is a window of its own with its title, the application's name and its icon, and says what it is for;
        // the main window says none of it
        app.open_add_model();
        app.open_catalog();
        app.details_of = Some("Small-Q4_K_M.gguf".into());
        app.show_about = true;
        let mut main = String::new();
        for _ in 0..4 {
            main = frame(&mut app);
        }
        let windows = [
            (
                add_model_viewport(),
                "Add a model",
                "SUGGESTED FOR THIS COMPUTER",
            ),
            (details_viewport(), "Details: ", "Quantization"),
            (about_viewport(), "About QuickAI", "Disclaimer"),
        ];
        {
            let shown = display.borrow();
            assert_eq!(shown.windows.len(), windows.len());
            for (id, title, says) in windows {
                let (builder, said) = &shown.windows[&id];
                assert!(
                    builder
                        .title
                        .as_deref()
                        .is_some_and(|t| t.starts_with(title)),
                    "{:?}",
                    builder.title
                );
                assert_eq!(builder.app_id.as_deref(), Some(crate::APP_ID));
                assert_eq!(builder.icon.is_some(), !cfg!(target_os = "macos"));
                assert!(said.contains(says), "{title}: {said}");
                assert!(!main.contains(says), "{says} is in the main window");
            }
        }
        assert!(
            main.contains("What do you want to do"),
            "the recommended models are a page of the main window: {main}"
        );

        assert_eq!(app.watched_now(), Some("another window of QuickAI"));

        // Escape in Add a model closes it and nothing else; in the recommended models, the same
        display
            .borrow_mut()
            .keys
            .insert(add_model_viewport(), egui::Key::Escape);
        frame(&mut app);
        assert!(!app.add_model_open, "Escape closes Add a model");
        assert!(app.catalog.open && app.details_of.is_some() && app.show_about);

        // the window manager's close button closes each
        app.open_add_model();
        frame(&mut app);
        for (id, _, _) in windows {
            display.borrow_mut().closed.insert(id);
        }
        frame(&mut app);
        assert!(
            !app.add_model_open && app.details_of.is_none() && !app.show_about,
            "each closed by its close button"
        );
        frame(&mut app);
        assert!(display.borrow().windows.is_empty(), "closed, none is drawn");
        // and the watcher of a window that stops answering goes on watching: a freeze as one closes leaves a record
        assert_eq!(app.watched_now(), Some("another window of QuickAI"));

        // asked for again while open, it comes to the front
        app.open_add_model();
        assert!(!app.raise_add_model, "just opened");
        app.open_add_model();
        assert!(app.raise_add_model, "open already");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// I39 (C192): under what Add a model suggests is the site its box searches, for a person to look there and bring back
    /// a link: Hugging Face's page of GGUF models for llama.cpp, ollama.com's search for Ollama (whose box takes a name).
    #[test]
    fn p3_i39_add_a_model_leads_to_the_site_its_box_searches() {
        let dir = scratch("i39");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let ctx = egui::Context::default();
        app.open_add_model();
        let found = rects(&settled(&mut app, &ctx, true));
        assert!(
            found.contains_key("Hugging Face")
                && found.contains_key("and paste its link in the box."),
            "{:?}",
            found.keys()
        );
        assert_eq!(
            app.browse_page(),
            Some((
                "Hugging Face".to_string(),
                "https://huggingface.co/models?library=gguf&sort=trending".to_string()
            ))
        );
        let _ = std::fs::remove_dir_all(&dir);
        let ollama = app_in(&dir, "ollama");
        let (site, address) = ollama.browse_page().expect("Ollama looks models up");
        assert_eq!(site, "ollama.com");
        assert!(
            address.starts_with("https://ollama.com/search"),
            "{address}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// I40 (C192, C206): Help is at the foot of the sidebar, under Recommended and MCP servers: its menu has Help, the
    /// tour, the keys and Report a problem (About is the picture beside it); the rest is in Help's window.
    #[test]
    fn p3_i40_help_is_at_the_foot_of_the_sidebar_with_its_menu() {
        let dir = scratch("i40");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        let ctx = egui::Context::default();
        let found = rects(&settled(&mut app, &ctx, true));
        let help = found["Help"];
        let mcp = found["MCP servers"];
        assert!(
            help.left() < 240.0 && help.top() > mcp.bottom(),
            "{help:?} {mcp:?}"
        );
        click(&mut app, &ctx, help.center());
        let found = rects(&settled(&mut app, &ctx, true));
        for item in ["Take the tour", "Keyboard shortcuts", "Report a problem…"] {
            assert!(found.contains_key(item), "{item}: {:?}", found.keys());
        }
        for gone in [
            "About QuickAI",
            "Getting started",
            "Online documentation",
            "Privacy policy",
            "QuickAI on the web",
        ] {
            assert!(!found.contains_key(gone), "{gone}");
        }
        // Keyboard shortcuts opens Help on its page
        click(&mut app, &ctx, found["Keyboard shortcuts"].center());
        assert!(app.help.open && app.help.page == super::super::help::HelpPage::Shortcuts);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_i41_a_row_whose_facts_do_not_fit_on_one_line_has_a_second_and_cuts_none_of_them() {
        let dir = scratch("i41");
        let mut app = app_in(&dir, "llamacpp");
        let ctx = egui::Context::default();
        // the shipped model's row said `1.1 GB · fast · recommended…`, "bundled" cut off; here a mode word makes sure the
        // facts are longer than the list is wide
        let mut shipped = listed("Ternary-Bonsai-2-4B-Q2_0.gguf", "");
        shipped.display = "Bonsai 2 4B (ternary Q2_0)".to_string();
        shipped.bundled = true;
        shipped.size_bytes = 1_200_000_000;
        shipped.note =
            "It is meant to start in the mode `rerank`, which this engine does not have."
                .to_string();
        app.models = vec![shipped, listed("other.gguf", "")];
        app.selected = 1;
        app.recommended_filename = Some("Ternary-Bonsai-2-4B-Q2_0.gguf".to_string());
        let detail: Vec<String> = app
            .row_facts(&app.models[0], false, app.speed_basis())
            .into_iter()
            .map(|(word, _)| word)
            .collect();
        assert!(
            detail.iter().any(|w| w == "bundled") && detail.iter().any(|w| w == "recommended"),
            "{detail:?}"
        );
        let output = settled(&mut app, &ctx, true);
        // every text drawn in the list of models, with whether it was cut short (a galley cut short still says its whole
        // text: `elided` is what tells)
        fn walk(shape: &egui::epaint::Shape, into: &mut Vec<(String, egui::Rect, bool)>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, into)),
                egui::epaint::Shape::Text(t) => into.push((
                    t.galley.text().to_string(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                    t.galley.elided,
                )),
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut texts);
        }
        texts.retain(|(_, rect, _)| rect.left() < 220.0 && rect.top() > 120.0);
        // the lines of the row are the texts made of its facts: together they are all of them, in order, each whole
        let mut lines: Vec<&(String, egui::Rect, bool)> = texts
            .iter()
            .filter(|(text, _, _)| text.split(" · ").all(|w| detail.iter().any(|d| d == w)))
            .collect();
        lines.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
        assert!(lines.len() >= 2, "one line for {detail:?}: {texts:?}");
        let drawn: Vec<&str> = lines
            .iter()
            .flat_map(|(text, _, _)| text.split(" · "))
            .collect();
        assert_eq!(drawn, detail.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(lines.iter().all(|(_, _, elided)| !elided), "{lines:?}");
        // the row is a line taller than one of a line, and the next one starts under it
        let top_of = |name: &str| {
            texts
                .iter()
                .find(|(text, _, _)| text == name)
                .unwrap_or_else(|| panic!("{name} in the list: {texts:?}"))
                .1
                .top()
        };
        let (first, next) = (top_of("Bonsai 2 4B (ternary Q2_0)"), top_of("other.gguf"));
        let last_line = lines.last().unwrap().1;
        assert!(next > last_line.bottom(), "{next} under {last_line:?}");
        assert!(
            next - first > super::super::shell::MODEL_ROW + last_line.height() - 1.0,
            "{first} {next}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn getting_started_ticks_its_steps_as_they_are_done() {
        let dir = scratch("v2-steps");
        let mut app = app_in(&dir, "llamacpp");
        let done = |app: &App| app.getting_started().map(|(_, d)| d);
        assert_eq!(
            done(&app),
            [true, false, false],
            "llama.cpp is ready; no model yet"
        );
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        assert_eq!(done(&app), [true, true, false]);
        app.chat
            .turns
            .extend([Turn::said(true, "Hello"), Turn::said(false, "Hi there")]);
        assert_eq!(done(&app), [true, true, true], "a reply is the last step");
        // and an engine that is not installed is the first step not done
        let mut ollama = app_in(&dir, "ollama");
        ollama.binary = dir.join("nowhere/ollama");
        assert!(!done(&ollama)[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_the_person_wrote_and_the_reply_are_both_drawn_each_on_its_side() {
        let dir = scratch("v2-chat");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        app.active_tab = Tab::Chat;
        app.chat.turns.extend([
            Turn::said(true, "Write a haiku about local AI"),
            Turn::said(false, "Quiet fans hum on"),
        ]);
        let ctx = egui::Context::default();
        let found = rects(&settled(&mut app, &ctx, true));
        // the person's message was drawn nowhere (a row laid from right to left, with no height): it is at the right
        let mine = *found
            .get("Write a haiku about local AI")
            .unwrap_or_else(|| panic!("the person's message: {:?}", found.keys()));
        let reply = *found
            .get("Quiet fans hum on")
            .unwrap_or_else(|| panic!("the reply: {:?}", found.keys()));
        assert!(mine.right() > 700.0, "{mine:?} is not at the right");
        assert!(reply.left() < 300.0, "{reply:?} is not at the left");
        assert!(mine.bottom() <= reply.top(), "{mine:?} {reply:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_port_in_use_is_said_as_such_for_llamacpp_and_its_button_opens_the_numbers() {
        let dir = scratch("v2-port");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        app.log_lines.push_back(
            "couldn't bind HTTP server socket, hostname: 127.0.0.1, port: 8080".to_string(),
        );
        let ctx = egui::Context::default();
        let raw = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(760.0, 560.0),
            )),
            ..Default::default()
        };
        let mut said = String::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(raw(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.show_diagnostics(ui, crate::events::ServerState::Crashed)
                });
            });
            output.textures_delta.clear();
            said = format!("{:?}", output.shapes);
        }
        assert!(
            said.contains("Another program is using port 8080")
                && said.contains("Go to the setting"),
            "{said}"
        );
        assert!(!said.contains("Choose another build"), "{said}");
        // the button goes to the port: on the Settings' page of how it starts, since the panel has no port (C212)
        app.invoke("focus_field:port");
        assert!(app.show_settings);
        assert_eq!(
            app.settings_page,
            super::super::settings_window::SettingsPage::Start
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_first_start_chooses_the_model_recommended_for_this_computer_and_then_the_one_chosen() {
        let dir = scratch("v2-first-pick");
        // two models before the window is made: a small one first by name, and a bigger one that suits 16 GB better
        let folder = dir.join("models");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, bytes) in [
            ("A-tiny-Q4_K_M.gguf", GB / 4),
            ("Z-chat-Q4_K_M.gguf", 2 * GB),
        ] {
            std::fs::File::create(folder.join(name))
                .unwrap()
                .set_len(bytes)
                .unwrap();
        }
        let app = app_in(&dir, "llamacpp");
        assert_eq!(
            app.recommended_filename.as_deref(),
            Some("Z-chat-Q4_K_M.gguf")
        );
        assert_eq!(app.models[app.selected].filename, "Z-chat-Q4_K_M.gguf");
        // the one chosen last time wins over the recommendation
        let settings = Settings {
            last_model_filename: Some("A-tiny-Q4_K_M.gguf".to_string()),
            models_dir_override: Some(folder.display().to_string()),
            ..Settings::default()
        };
        let app = App::build_in(
            settings,
            build_registry(&ConfigDirs::default()),
            16 * GB,
            Vec::new(),
            Some(dir.join("settings.json")),
            Some(dir.join("data").display().to_string()),
        );
        assert_eq!(app.models[app.selected].filename, "A-tiny-Q4_K_M.gguf");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_item_of_a_list_in_a_reply_wraps_inside_the_window() {
        let dir = scratch("v2-wrap");
        let mut app = app_in(&dir, "llamacpp");
        only_model(&mut app, &dir, "Small-Q4_K_M.gguf", GB);
        app.active_tab = Tab::Chat;
        let long = "word ".repeat(60);
        app.chat.turns.extend([
            Turn::said(true, "Three tips, please"),
            Turn::said(false, format!("1. **First**: {long}\n2. Second\n> {long}")),
        ]);
        let ctx = egui::Context::default();
        let output = settled(&mut app, &ctx, true);
        // every text the reply painted is inside the window (760 wide), and the long ones are on several lines
        let mut texts = Vec::new();
        fn walk(shape: &egui::epaint::Shape, into: &mut Vec<(String, egui::Rect, usize)>) {
            match shape {
                egui::epaint::Shape::Vec(inner) => inner.iter().for_each(|s| walk(s, into)),
                egui::epaint::Shape::Text(t) => into.push((
                    t.galley.text().to_string(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                    t.galley.rows.len(),
                )),
                _ => {}
            }
        }
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut texts);
        }
        let wordy: Vec<&(String, egui::Rect, usize)> = texts
            .iter()
            .filter(|(t, _, _)| t.contains("word word"))
            .collect();
        assert_eq!(wordy.len(), 2, "{texts:?}");
        for (_, rect, rows) in wordy {
            assert!(rect.right() <= 760.0, "{rect:?} runs out of the window");
            assert!(*rows > 1, "{rect:?} is one line");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_log_open_under_the_page_is_kept_for_the_next_start() {
        let dir = scratch("v2-tab");
        let mut app = app_in(&dir, "llamacpp");
        assert!(
            app.active_tab == Tab::Chat && !app.dock_open,
            "the chat alone, on a first start"
        );
        app.active_tab = Tab::Main;
        app.dock_open = true;
        app.save_settings();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(saved["values"]["app.tab"], "log", "{saved}");
        let stored: Settings = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(stored.tab().as_deref(), Some("log"));
        let again = App::build_in(
            stored,
            build_registry(&ConfigDirs::default()),
            16 * GB,
            Vec::new(),
            Some(dir.join("settings.json")),
            Some(dir.join("data").display().to_string()),
        );
        assert!(
            again.dock_open && again.active_tab == Tab::Main,
            "the log is open again"
        );
        // and the log closed takes the key away
        app.dock_open = false;
        app.save_settings();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap())
                .unwrap();
        assert!(saved["values"].get("app.tab").is_none(), "{saved}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
