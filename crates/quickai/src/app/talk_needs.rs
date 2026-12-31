//! Asking for what the voice needs (C246). The programs, speech models and voices are run in one version each
//! (`crate::voice::needs`), and none of them comes by itself: whatever is missing, or is here in an earlier version after
//! QuickAI was updated, is listed in one request with its size, and is downloaded together once the person agrees.
//!
//! - The request is a card over the microphone: when something is used that needs it (the microphone, hands-free, Read
//!   aloud), and once when QuickAI starts, for what is turned on already. Not now leaves everything as it is; the next
//!   use asks again.
//! - Settings › Voice lists the same under the setting it belongs to, with Download beside it.
//! - With voice off nothing is asked for and nothing is downloaded, whatever else is on; turned off while something is
//!   asked for or coming, the request goes and the download ends.

// without speech to text (feature `voice` off) what only hearing asks for is left unused, as in `talk`
#![cfg_attr(not(feature = "voice"), allow(dead_code))]

use std::sync::mpsc::Receiver;
use std::time::Duration;

use eframe::egui;

use super::icons::{self, Icon};
use super::talk::{Card, Purpose};
use super::theme::{self, Role};
use super::App;
use crate::jobs::Job;
use crate::paths;
use crate::voice::needs::{self, Need, Uses};
use crate::voice::settings::{Reader, SPEECH_MODELS, WAKE_MODEL};
use crate::voice::speak;
use crate::voice::voices::{self, Held, VoicePack};

/// What goes on once everything asked for is here.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Then {
    #[default]
    Nothing,
    /// The microphone was pressed: it listens.
    Listen(Purpose),
    /// Read aloud was pressed under this answer: it is read.
    Read(usize),
    /// Learn was pressed: it learns how the wake word is said (what was said that is not the word).
    Learn(Vec<Vec<f32>>),
}

/// A request to download, not answered yet.
pub(super) struct Request {
    pub(super) needs: Vec<Need>,
    /// The voice the settings offer to read with, which nothing needs yet, and whether it is wanted too.
    pub(super) also: Option<(&'static VoicePack, bool)>,
    pub(super) then: Then,
}

impl Request {
    /// All that is downloaded if the person agrees now.
    fn wanted(&self, settings: &crate::voice::settings::VoiceSettings) -> Vec<Need> {
        let mut all = self.needs.clone();
        if let Some((_, true)) = self.also {
            for need in needs::needs(settings, Uses::READ) {
                if !all.contains(&need) {
                    all.push(need);
                }
            }
        }
        all
    }
}

/// What the person agreed to, being downloaded and then unpacked.
pub(super) struct Fetch {
    needs: Vec<Need>,
    then: Then,
    going: Going,
}

enum Going {
    Down(Job<String>),
    Unpacking(Receiver<Result<(), String>>),
}

/// What was pressed on the request.
pub(super) enum Answer {
    Download,
    NotNow,
    Also(bool),
}

/// `11 MB`, `1.0 GB`.
fn size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{} MB", (bytes + 500_000) / 1_000_000)
    }
}

/// The things needed, a line each: what it is, its size, what it is for and what it replaces.
fn list(ui: &mut egui::Ui, wanted: &[Need]) {
    let p = theme::palette();
    ui.scope(|ui| {
        // lines of small print, not rows of buttons
        ui.spacing_mut().interact_size.y = 0.0;
        for need in wanted {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(egui::RichText::new(need.name()).small().color(p.text));
                ui.label(
                    theme::muted(format!("{} · {}", size(need.bytes()), need.about())).small(),
                );
            });
        }
    });
}

/// The request on its card: what is needed and why, all in one, and the answers to it.
pub(super) fn show_request(
    ui: &mut egui::Ui,
    request: &Request,
    settings: &crate::voice::settings::VoiceSettings,
) -> Option<Answer> {
    let p = theme::palette();
    let mut answer = None;
    let wanted = request.wanted(settings);
    let words = if wanted.iter().any(|n| n.replaces()) {
        "This version of QuickAI needs these for its voice, in exactly these versions. They stay on this computer."
    } else {
        "To talk with you, QuickAI needs these. They stay on this computer, like your models."
    };
    ui.label(theme::muted(words).small());
    ui.add_space(6.0);
    list(ui, &wanted);
    if needs::keeps_base(settings) {
        ui.add_space(4.0);
        ui.label(theme::muted(keeps_words(settings)).small());
    }
    if let Some((pack, on)) = request.also {
        ui.add_space(4.0);
        let mut ticked = on;
        let words = format!("Also a voice to read answers aloud: {}", pack.title());
        let words = if on {
            words
        } else {
            let more = Request {
                needs: request.needs.clone(),
                also: Some((pack, true)),
                then: Then::Nothing,
            };
            let more = needs::bytes(&more.wanted(settings)).saturating_sub(needs::bytes(&wanted));
            format!("{words} ({})", size(more))
        };
        if ui
            .checkbox(
                &mut ticked,
                egui::RichText::new(words).small().color(p.body),
            )
            .changed()
        {
            answer = Some(Answer::Also(ticked));
        }
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let words = format!("Download {}", size(needs::bytes(&wanted)));
        if theme::button_sized(ui, Role::Primary, true, words, egui::vec2(0.0, 28.0)).clicked() {
            answer = Some(Answer::Download);
        }
        if theme::button_sized(ui, Role::Quiet, true, "Not now", egui::vec2(0.0, 28.0)).clicked() {
            answer = Some(Answer::NotNow);
        }
    });
    answer
}

/// What the default speech model is offered for in place of Whisper base, and that Whisper base stays after Not now.
fn keeps_words(settings: &crate::voice::settings::VoiceSettings) -> String {
    let base = SPEECH_MODELS[0].name;
    format!(
        "{} is more accurate than {base}, which you have. With Not now, QuickAI goes on with {base}.",
        settings.speech_model().name
    )
}

impl App {
    /// What `uses` needs that is not here.
    pub(super) fn voice_needs(&self, uses: Uses) -> Vec<Need> {
        needs::needs(&self.talk.settings, uses)
    }

    /// What is asked for with `uses`: also what else the person has turned on lacks, so that there is one request and not
    /// one for each.
    fn needs_together(&self, uses: Uses) -> Vec<Need> {
        let settings = &self.talk.settings;
        let mut all = needs::needs(settings, uses.and(Uses::in_use(settings)));
        // what is not made for this system cannot be had: the rest still can
        all.retain(|n| needs::cannot(&[*n]).is_none());
        all
    }

    /// The microphone, for `purpose`: what it needs is asked for when it is not all here. True when it was, and nothing
    /// is recorded.
    pub(super) fn asked_to_listen(&mut self, purpose: Purpose) -> bool {
        let settings = &self.talk.settings;
        let uses = match purpose {
            // hands-free reads its answers, when there is a voice for it and it is not muted
            Purpose::HandsFree if !settings.hands_free_muted => Uses {
                read: Uses::in_use(settings).read,
                ..Uses::HEAR
            },
            _ => Uses::HEAR,
        };
        self.asked_for(uses, Then::Listen(purpose))
    }

    /// Asks for what `uses` needs, when it is not all here (or shows that it is coming): true then.
    pub(super) fn asked_for(&mut self, uses: Uses, then: Then) -> bool {
        if !self.talk.settings.enabled {
            return false;
        }
        let lacking = self.voice_needs(uses);
        if lacking.is_empty() {
            return false;
        }
        if self.talk.fetch.is_some() {
            self.talk.card = Some(Card::Fetching);
            return true;
        }
        if let Some(why) = needs::cannot(&lacking) {
            self.talk.card = Some(Card::Said {
                title: "QuickAI cannot do this by voice here".into(),
                words: why,
            });
            return true;
        }
        let needs = self.needs_together(uses);
        self.talk.card = Some(Card::Needs(Request {
            also: self.voice_offered(&needs),
            needs,
            then,
        }));
        true
    }

    /// The voice the settings read with, when it was never downloaded and is not among `needs`: offered with them.
    fn voice_offered(&self, needs: &[Need]) -> Option<(&'static VoicePack, bool)> {
        let Reader::Pack(id) = &self.talk.settings.reader else {
            return None;
        };
        let pack = voices::voice_pack(id)?;
        (pack.held() == Held::Not && !needs.contains(&Need::Voice(pack))).then_some((pack, false))
    }

    /// Once, when QuickAI starts: what the person has turned on and is not here in this QuickAI's versions (it was
    /// updated, or the person said Not now) is asked for.
    pub(super) fn ask_at_start(&mut self) {
        if std::mem::replace(&mut self.talk.asked_at_start, true) || self.talk.card.is_some() {
            return;
        }
        let needs = self.needs_together(Uses::default());
        if !needs.is_empty() {
            self.talk.card = Some(Card::Needs(Request {
                needs,
                also: None,
                then: Then::Nothing,
            }));
        }
    }

    /// The person answered the request on the card.
    pub(super) fn answer_request(&mut self, answer: Answer, ctx: &egui::Context) {
        match answer {
            Answer::Also(on) => {
                if let Some(Card::Needs(Request {
                    also: Some((_, wanted)),
                    ..
                })) = &mut self.talk.card
                {
                    *wanted = on;
                }
            }
            Answer::NotNow => {
                self.talk.card = None;
                // the default was offered in place of Whisper base, which they have: they keep it, and are not asked again
                if needs::keeps_base(&self.talk.settings) {
                    self.talk.settings.model = Some(SPEECH_MODELS[0].id.to_string());
                    self.voice_changed();
                }
            }
            Answer::Download => {
                if let Some(Card::Needs(request)) = self.talk.card.take() {
                    let wanted = request.wanted(&self.talk.settings);
                    self.fetch(wanted, request.then, ctx);
                    self.talk.card = self.talk.fetch.is_some().then_some(Card::Fetching);
                }
            }
        }
    }

    /// Downloads `needs`, which the person agreed to, in one download.
    pub(super) fn fetch(&mut self, needs: Vec<Need>, then: Then, ctx: &egui::Context) {
        if !self.talk.settings.enabled || self.talk.fetch.is_some() || needs.is_empty() {
            return;
        }
        let with = crate::downloader::FetchWith {
            strict_size: true,
            connections: self.stored.download_connections(),
            ..Default::default()
        };
        let names: Vec<String> = needs.iter().map(|n| n.name()).collect();
        self.push_log(format!("[voice] Downloading {}.", names.join(", ")));
        let job = crate::downloader::spawn_files_with(
            needs::download(&needs),
            paths::user_quickai_dir(),
            with,
            super::calm_wake(ctx.clone()),
        );
        self.talk.fetch_note = None;
        self.talk.fetch = Some(Fetch {
            needs,
            then,
            going: Going::Down(job),
        });
    }

    pub(super) fn cancel_fetch(&mut self) {
        // what is being unpacked is let finish: it takes a moment
        if let Some(Fetch {
            going: Going::Down(job),
            ..
        }) = &self.talk.fetch
        {
            job.cancel();
            self.talk.fetch = None;
        }
        if matches!(self.talk.card, Some(Card::Fetching)) {
            self.talk.card = None;
        }
    }

    /// Learning waits for what it needs to come.
    pub(super) fn fetching_to_learn(&self) -> bool {
        matches!(
            &self.talk.fetch,
            Some(Fetch {
                then: Then::Learn(_),
                ..
            })
        )
    }

    /// The download ended: what came is unpacked on a thread of its own (a voice is a few hundred MB), and then what
    /// waited for it goes on.
    pub(super) fn poll_fetch(&mut self, ctx: &egui::Context) {
        let Some(fetch) = &mut self.talk.fetch else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(250));
        let done = match &mut fetch.going {
            Going::Down(job) => match job.poll() {
                None => return,
                Some(Ok(_)) => {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let (wake, needs) = (ctx.clone(), fetch.needs.clone());
                    std::thread::spawn(move || {
                        let _ = tx.send(needs::install(&needs));
                        wake.request_repaint();
                    });
                    fetch.going = Going::Unpacking(rx);
                    return;
                }
                Some(Err(why)) => Err(why),
            },
            Going::Unpacking(rx) => match rx.try_recv() {
                Ok(done) => done,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => Err("it could not be unpacked".into()),
            },
        };
        let Some(Fetch { needs, then, .. }) = self.talk.fetch.take() else {
            return;
        };
        self.voice_came(&needs);
        let on_card = matches!(self.talk.card, Some(Card::Fetching));
        if on_card {
            self.talk.card = None;
        }
        match done {
            Ok(()) => {
                self.push_log("[voice] What the voice needs is on this computer.".to_string());
                match then {
                    Then::Nothing => {}
                    Then::Listen(Purpose::HandsFree) => self.start_hands_free(ctx),
                    // (holding Ctrl+Space is over by now)
                    Then::Listen(Purpose::Hold) => {}
                    Then::Listen(purpose) => {
                        if self.chat_ready() {
                            self.start_listening(purpose, ctx);
                        }
                    }
                    Then::Read(turn) => self.read_turn(turn, ctx),
                    #[cfg(feature = "voice")]
                    Then::Learn(other) => self.learn_your_voice(other, ctx),
                    #[cfg(not(feature = "voice"))]
                    Then::Learn(_) => {}
                }
            }
            Err(why) => {
                self.push_log(format!("[voice] The download failed: {why}"));
                if on_card {
                    self.talk.card = Some(Card::Said {
                        title: "What the voice needs could not be downloaded".into(),
                        words: why.clone(),
                    });
                }
                self.talk.fetch_note = Some(format!("The download failed: {why}"));
            }
        }
    }

    /// `needs` came (or some of them): what runs of them starts again as they are now.
    fn voice_came(&mut self, needs: &[Need]) {
        #[cfg(feature = "voice")]
        {
            self.talk.transcriber = None;
        }
        if needs
            .iter()
            .any(|n| matches!(n, Need::VoiceProgram | Need::Voice(_)))
        {
            self.stop_reading();
            self.talk.speaker = None;
        }
        self.talk.can_read = speak::backend_for(&self.talk.settings).is_ok();
        if needs
            .iter()
            .any(|n| matches!(n, Need::VoiceProgram) || *n == Need::Speech(&WAKE_MODEL))
        {
            self.voice_program_came();
        }
    }

    /// The card while what was asked for comes. True when Cancel was pressed.
    pub(super) fn show_fetch_card(&self, ui: &mut egui::Ui) -> bool {
        let p = theme::palette();
        let Some(fetch) = &self.talk.fetch else {
            return false;
        };
        let unpacking = matches!(fetch.going, Going::Unpacking(_));
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
            icons::paint(ui.painter(), r, Icon::Download, p.body);
            let title = if unpacking {
                "Unpacking what the voice needs"
            } else {
                "Downloading what the voice needs"
            };
            ui.label(
                egui::RichText::new(title)
                    .family(theme::semibold(ui))
                    .color(p.text),
            );
        });
        ui.add_space(4.0);
        list(ui, &fetch.needs);
        ui.add_space(6.0);
        show_progress(ui, fetch)
    }

    /// Settings › Voice: what `uses` needs that is not here, all of it with its size, and Download beside it; while it
    /// comes, how far it is. Nothing when everything is here.
    pub(super) fn show_needed(&mut self, ui: &mut egui::Ui, uses: Uses, ctx: &egui::Context) {
        let lacking = self.voice_needs(uses);
        if lacking.is_empty() {
            return;
        }
        ui.add_space(4.0);
        if let Some(fetch) = &self.talk.fetch {
            let mine = lacking.iter().any(|n| fetch.needs.contains(n));
            if mine {
                list(ui, &fetch.needs);
                ui.add_space(4.0);
                if show_progress(ui, fetch) {
                    self.cancel_fetch();
                }
                return;
            }
        }
        let p = theme::palette();
        if let Some(why) = needs::cannot(&lacking) {
            ui.label(egui::RichText::new(why).small().color(p.warn));
            return;
        }
        let wanted = self.needs_together(uses);
        ui.label(
            theme::muted(if wanted.iter().any(|n| n.replaces()) {
                "This version of QuickAI needs these, which are not on this computer yet:"
            } else {
                "Not on this computer yet:"
            })
            .small(),
        );
        list(ui, &wanted);
        if let Some(why) = &self.talk.fetch_note {
            ui.label(egui::RichText::new(why).small().color(p.warn));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let free = self.talk.fetch.is_none();
            if theme::button_sized(ui, Role::Primary, free, "Download", egui::vec2(96.0, 26.0))
                .clicked()
            {
                self.fetch(wanted.clone(), Then::Nothing, ctx);
            }
            if wanted.len() > 1 {
                ui.label(theme::muted(format!("{} in all", size(needs::bytes(&wanted)))).small());
            }
        });
        ui.add_space(4.0);
    }

    /// What learning how the wake word is said needs that is not here, for the button that downloads it and learns.
    pub(super) fn needs_to_learn(&self) -> Vec<Need> {
        if self.voice_needs(Uses::WAKE).is_empty() {
            Vec::new()
        } else {
            self.needs_together(Uses::WAKE)
        }
    }
}

/// `needs` in a sentence: "Voice program 0.6.1 (11 MB) and Whisper base (82 MB)".
pub(super) fn in_words(needs: &[Need]) -> String {
    let named: Vec<String> = needs
        .iter()
        .map(|n| format!("{} ({})", n.name(), size(n.bytes())))
        .collect();
    match named.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => named.concat(),
    }
}

/// How far `fetch` is, with Cancel while it can be: true when it was pressed.
fn show_progress(ui: &mut egui::Ui, fetch: &Fetch) -> bool {
    let p = theme::palette();
    let faint = |words: String| egui::RichText::new(words).small().color(p.faint);
    match &fetch.going {
        Going::Unpacking(_) => {
            ui.add(
                egui::ProgressBar::new(1.0)
                    .desired_height(6.0)
                    .animate(true),
            );
            ui.label(faint("Downloaded; unpacking it takes a moment.".into()));
            false
        }
        Going::Down(job) => {
            let total = needs::bytes(&fetch.needs).max(1);
            ui.add(
                egui::ProgressBar::new(job.downloaded as f32 / total as f32).desired_height(6.0),
            );
            ui.horizontal(|ui| {
                ui.label(faint(format!(
                    "{:.0} of {:.0} MB",
                    job.downloaded as f64 / 1e6,
                    total as f64 / 1e6
                )));
                theme::button_sized(ui, Role::Quiet, true, "Cancel", egui::vec2(0.0, 24.0))
                    .clicked()
            })
            .inner
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::settings::speech_model;

    fn app(name: &str) -> App {
        let dir = crate::testkit::scratch(name);
        let mut app = App::build_in(
            crate::settings::Settings::default(),
            crate::config::build_registry(&crate::config::ConfigDirs::default()),
            16 * 1024 * 1024 * 1024,
            Vec::new(),
            Some(dir.join("settings.json")),
            Some(dir.join("data").display().to_string()),
        );
        app.talk.settings.enabled = true;
        app
    }

    /// C246: with the wake word on, which fetched a newer voice program by itself before, nothing is downloaded however
    /// long QuickAI runs: it asks once when it starts, and Not now is taken for an answer until something is used.
    #[test]
    fn p3_i105_nothing_is_downloaded_until_the_person_says_so() {
        let mut app = app("needs-silent");
        let ctx = egui::Context::default();
        app.talk.settings.wake.enabled = true;
        app.talk.settings.read_answers = true;
        // the largest model: not in the home the tests run in, or here, and then nothing is asked
        app.talk.settings.model = Some("omnilingual-large".into());
        let lacks = !app.needs_together(Uses::default()).is_empty();
        for _ in 0..3 {
            app.poll_talk(&ctx);
            assert!(app.talk.fetch.is_none(), "it downloads by itself");
        }
        assert_eq!(matches!(app.talk.card, Some(Card::Needs(_))), lacks);
        if lacks {
            app.answer_request(Answer::NotNow, &ctx);
            app.poll_talk(&ctx);
            assert!(app.talk.card.is_none() && app.talk.fetch.is_none());
        }
    }

    /// With voice off nothing is asked for and nothing is downloaded: not at the start, not when something is used, and not
    /// by a request that was still on the screen when it was turned off.
    #[test]
    fn with_voice_off_nothing_is_asked_for_or_downloaded() {
        let mut app = app("needs-off");
        let ctx = egui::Context::default();
        app.talk.settings.enabled = false;
        app.talk.settings.wake.enabled = true;
        app.talk.settings.read_answers = true;
        app.talk.settings.model = Some("omnilingual-large".into());
        for _ in 0..3 {
            app.poll_talk(&ctx);
        }
        assert!(!app.asked_for(Uses::WAKE, Then::Nothing));
        assert!(app.talk.card.is_none() && app.talk.fetch.is_none());
        app.talk.card = Some(Card::Needs(Request {
            needs: vec![Need::VoiceProgram],
            also: None,
            then: Then::Nothing,
        }));
        app.answer_request(Answer::Download, &ctx);
        assert!(app.talk.fetch.is_none(), "it downloads with voice off");
        assert!(app.talk.card.is_none());
    }

    /// The voice the settings offer is not in what is asked for until it is ticked, and then with all that reads it.
    #[test]
    fn a_voice_that_is_only_offered_comes_when_it_is_ticked() {
        let mut app = app("needs-also");
        let ctx = egui::Context::default();
        let kokoro = voices::voice_pack("kokoro").unwrap();
        let model = Need::Speech(speech_model("parakeet").unwrap());
        app.talk.card = Some(Card::Needs(Request {
            needs: vec![model],
            also: Some((kokoro, false)),
            then: Then::Listen(Purpose::Box),
        }));
        let wanted = |app: &App| match &app.talk.card {
            Some(Card::Needs(r)) => r.wanted(&app.talk.settings),
            _ => panic!("no request"),
        };
        assert_eq!(wanted(&app), [model]);
        app.answer_request(Answer::Also(true), &ctx);
        let mut both = vec![model];
        both.extend(app.voice_needs(Uses::READ));
        assert_eq!(wanted(&app), both);
        app.answer_request(Answer::Also(false), &ctx);
        assert_eq!(wanted(&app), [model]);
        assert!(app.talk.fetch.is_none());
    }

    #[test]
    fn what_is_downloaded_is_named_with_its_size() {
        let base = Need::Speech(&SPEECH_MODELS[0]);
        let parakeet = Need::Speech(speech_model("parakeet").unwrap());
        assert_eq!(in_words(&[base]), "Whisper base (82 MB)");
        assert_eq!(
            in_words(&[base, parakeet]),
            "Whisper base (82 MB) and Parakeet Ultra (672 MB)"
        );
        assert_eq!(size(1_032_000_000), "1.0 GB");
    }
}
