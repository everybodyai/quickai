//! Settings › Voice › Your voice (C234): the person says the wake word a few times, holding a button while they do (or
//! marks it in Try it), and QuickAI learns how they say it (`crate::voice::wake_learn`): the ways the wake word's model
//! hears it that are close to the word are listened for too. What was learnt is said plainly, checked on the
//! recordings themselves, and can be forgotten.
//!
//! Since C237 four recordings or more also make the word known by the sound of the person's voice (`wake_sound`): learnt
//! from the files on a thread whenever they change and waiting starts, with nothing more kept. Settings says how many of
//! them the others recognise and marks one far from all the others. Learn also has the speech model write each down,
//! and the ways it wrote them are accepted by the check after a wake.
//!
//! - The microphone opens when the pointer comes over the button, so that the start of the word is not lost; what came
//!   in the last moment before the press is kept, and a little after the release. It closes a few seconds after the
//!   pointer leaves. While it is open, the wake word does not wait (`WakeTrial::busy`).
//! - Each recording is cut to the sound in it and kept in `~/.quickai/voice/wake-voice/<word>`, on this computer.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui;

use super::icons::{self, Icon};
use super::settings_window::{row_line, setting_row, switch_row};
use super::theme::{self, Role};
use super::App;
use crate::voice::settings::WAKE_MODEL;
use crate::voice::standby::Spotter;
use crate::voice::wake_sound::{Matcher, Voice};
use crate::voice::wake_try::{Checker, TrySound};
use crate::voice::{capture, transcribe, voices, wake_learn, wake_try, wake_word, RATE};

/// What is kept from before the button was pressed: the word may begin as it is pressed.
const BEFORE_PRESS: f32 = 0.35;
/// How long it goes on recording after the button is let go: the word may end as it is let go.
const AFTER_RELEASE: Duration = Duration::from_millis(300);
/// The microphone opened for the button is closed this long after the pointer left it.
const MIC_KEPT: Duration = Duration::from_secs(3);
/// A press longer than this is let go by itself: one word is said, not a sentence.
const LONGEST_HOLD: f32 = 8.0;
/// Learning needs this many recordings at least (each is checked against what the others teach).
const FEWEST: usize = 2;
/// The recordings suggested: enough for the sound of the person's voice (`Voice::LEAST` at least) to know the word well.
const SUGGESTED: usize = 8;
/// The recordings shown, the newest.
const SHOWN: usize = 12;

/// The learning job's answer: the spotter back, and what was learnt (with why the wake word's model could not, when it
/// could not).
type Learning = Receiver<(
    Option<Spotter>,
    Result<(wake_learn::Learnt, Option<String>), String>,
)>;

/// The word known by the sound of the person's voice (C237): learnt from their recordings on a thread, again when they
/// change, and nothing of it kept.
#[derive(Default)]
pub(super) struct OwnVoiceState {
    /// What it was learnt from (the word and its recordings), and what came of it.
    built: Option<(String, wake_learn::OwnVoice)>,
    /// Being learnt from that.
    building: Option<(String, Receiver<wake_learn::OwnVoice>)>,
    /// It changed since waiting began: waiting starts again with it.
    pub(super) fresh: bool,
    /// What was recorded before C237 was made the person's alone, this run.
    private: bool,
}

impl OwnVoiceState {
    /// The person's voice, when four recordings or more hold the word (and it is listened for).
    pub(super) fn voice(&self) -> Option<&Voice> {
        self.built.as_ref().and_then(|(_, own)| own.voice.as_ref())
    }

    fn own(&self) -> Option<&wake_learn::OwnVoice> {
        self.built.as_ref().map(|(_, own)| own)
    }
}

/// Your voice, as the window keeps it.
#[derive(Default)]
pub(super) struct Teach {
    /// The microphone, open while the pointer is over the button (and a little after), or being opened.
    mic: Option<capture::Recording>,
    opening: Option<Receiver<Result<capture::Recording, String>>>,
    /// The last moment of sound before a press.
    before: Vec<f32>,
    /// The pointer was last over the button then.
    wanted: Option<Instant>,
    /// The word being said: what was recorded since the press (and just before), and when the button was let go.
    held: Option<(Vec<f32>, Option<Instant>)>,
    /// The word's recordings, looked at again when they changed.
    list: Option<(String, Vec<PathBuf>)>,
    /// The recording playing.
    playing: Option<(PathBuf, capture::Playback)>,
    pub(super) learning: Option<Learning>,
    /// Learning waits for the newer voice program (it learns with `spell`, 0.5.0), being downloaded: what was not the
    /// word, to learn with once it came.
    after_program: Option<Vec<Vec<f32>>>,
    /// What the last thing done says (a recording with nothing in it, a failure).
    pub(super) note: Option<String>,
}

/// What the buttons of Your voice ask for.
enum Ask {
    Nothing,
    /// The pointer is over the hold button.
    Warm,
    Press,
    Release,
    Play(PathBuf),
    Remove(PathBuf),
    Learn,
    Forget,
}

impl Teach {
    /// The microphone is open for it, or something plays or learns: the wake word does not wait meanwhile.
    pub(super) fn busy(&self) -> bool {
        self.mic.is_some()
            || self.opening.is_some()
            || self.held.is_some()
            || self.playing.is_some()
            || self.learning.is_some()
            || self.after_program.is_some()
    }

    /// The word changed: its recordings are another's.
    pub(super) fn forget(&mut self) {
        self.list = None;
        self.note = None;
        self.playing = None;
    }

    fn recordings(&mut self, word: &str) -> &[PathBuf] {
        if self.list.as_ref().is_none_or(|(w, _)| w != word) {
            self.list = Some((word.to_string(), wake_learn::recordings(word)));
        }
        self.list.as_ref().map_or(&[], |(_, l)| l.as_slice())
    }
}

impl App {
    /// What was learnt of how the person says the word in use, when anything was (read once a word).
    pub(super) fn learnt_now(&mut self) -> Option<&wake_learn::Learnt> {
        let word = &self.talk.settings.wake.word;
        if self
            .talk
            .wake
            .learnt
            .as_ref()
            .is_none_or(|(w, _)| w != word)
        {
            self.talk.wake.learnt = Some((word.clone(), wake_learn::load(word)));
        }
        self.talk.wake.learnt.as_ref().and_then(|(_, l)| l.as_ref())
    }

    /// The ways the speech model wrote the person's recordings of the word in use (C237), and those that saying it again
    /// confirmed in this run, when they are listened for: the check after a wake accepts them besides the word.
    pub(super) fn learnt_written(&mut self) -> Vec<String> {
        if !self.talk.settings.wake.learnt {
            return Vec::new();
        }
        let word = self.talk.settings.wake.word.clone();
        let mut written = self
            .learnt_now()
            .map(|l| l.written.clone())
            .unwrap_or_default();
        for (w, spelling) in &self.talk.wake.said_again {
            if *w == word && !written.contains(spelling) {
                written.push(spelling.clone());
            }
        }
        written
    }

    /// The person's voice is learnt again from their recordings when they changed (or the word did), on a thread; it
    /// is forgotten when it is not listened for, or there are too few.
    fn poll_own_voice(&mut self, ctx: &egui::Context) {
        let word = self.talk.settings.wake.word.clone();
        let on = self.talk.settings.wake.learnt;
        let paths = self.talk.wake.trial.teach.recordings(&word).to_vec();
        let own = &mut self.talk.wake.own;
        if !on || paths.len() < Voice::LEAST {
            own.building = None;
            if own.built.take().is_some_and(|(_, o)| o.voice.is_some()) {
                own.fresh = true;
            }
            return;
        }
        let key = std::iter::once(word.as_str())
            .chain(paths.iter().filter_map(|p| p.to_str()))
            .collect::<Vec<_>>()
            .join("\n");
        let came = own
            .building
            .as_ref()
            .map(|(k, rx)| (k.clone(), rx.try_recv()));
        match came {
            Some((k, Ok(built))) => {
                // waiting goes on with it when either is a voice
                own.fresh = own.voice().is_some() || built.voice.is_some();
                own.built = Some((k, built));
                own.building = None;
                ctx.request_repaint();
            }
            Some((_, Err(std::sync::mpsc::TryRecvError::Empty))) => {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
            Some((_, Err(std::sync::mpsc::TryRecvError::Disconnected))) => own.building = None,
            None => {}
        }
        let current = own.built.as_ref().is_some_and(|(k, _)| *k == key)
            || own.building.as_ref().is_some_and(|(k, _)| *k == key);
        if !current {
            let (tx, rx) = std::sync::mpsc::channel();
            let wake = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(wake_learn::own_voice(&paths));
                wake.request_repaint();
            });
            own.building = Some((key, rx));
        }
    }

    /// What Try it listens with besides the spotter (C237): the person's voice, when it is known, and the speech model
    /// that checks what is not sure.
    pub(super) fn try_sound(&mut self) -> Option<TrySound> {
        let voice = self.talk.wake.own.voice()?.clone();
        let word = self.talk.settings.wake.word.clone();
        let written = self.learnt_written();
        let check = self
            .speech_to_text()
            .map(|(engine, model, language)| Checker {
                engine,
                model,
                language,
                word,
                written,
            });
        Some(TrySound {
            threshold: voice.threshold_at(self.talk.settings.wake.sensitivity),
            matcher: Matcher::new(voice),
            check,
        })
    }

    /// The keyword lines learnt for the word in use, when they are listened for.
    pub(super) fn learnt_keywords(&mut self) -> String {
        if !self.talk.settings.wake.learnt {
            return String::new();
        }
        self.learnt_now()
            .map(|l| l.lines.concat())
            .unwrap_or_default()
    }

    /// Each frame: the microphone opened or closed, the word held recorded and kept, the playing and the learning
    /// followed.
    pub(super) fn poll_your_voice(&mut self, ctx: &egui::Context) {
        if !std::mem::replace(&mut self.talk.wake.own.private, true) {
            // the recordings and tries kept before C237 have the usual modes: once a run, on a thread, they are made the
            // person's alone (what cannot be changed stays as it was; nothing depends on it)
            std::thread::spawn(|| {
                let _ = wake_learn::keep_private();
                let _ = wake_try::keep_private();
            });
        }
        self.poll_own_voice(ctx);
        let word = self.talk.settings.wake.word.clone();
        let t = &mut self.talk.wake.trial.teach;
        if let Some(rx) = &t.opening {
            if let Ok(opened) = rx.try_recv() {
                t.opening = None;
                match opened {
                    Ok(rec) => t.mic = Some(rec),
                    Err(why) => {
                        t.note = Some(format!("The microphone does not work: {why}"));
                        t.held = None;
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        if let Some(why) = t.mic.as_ref().and_then(capture::Recording::error) {
            t.note = Some(format!("The microphone does not work: {}", why.detail()));
            t.mic = None;
            t.held = None;
        }
        let mut finished = None;
        if let Some((samples, released)) = &mut t.held {
            if let Some(rec) = &t.mic {
                samples.extend(rec.take());
            }
            if released.is_none() && samples.len() as f32 > LONGEST_HOLD * RATE as f32 {
                *released = Some(Instant::now());
                t.note =
                    Some("Hold the button only while you say the word: one word is kept, not a sentence.".into());
            }
            if released.is_some_and(|at| at.elapsed() >= AFTER_RELEASE) {
                finished = t.held.take().map(|(s, _)| s);
                t.wanted = Some(Instant::now());
            } else if t.mic.is_none() && t.opening.is_none() {
                t.held = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(30));
            }
        } else if let Some(rec) = &t.mic {
            // only the last moment is kept until a press
            t.before.extend(rec.take());
            let keep = (BEFORE_PRESS * RATE as f32) as usize;
            if t.before.len() > keep {
                t.before.drain(..t.before.len() - keep);
            }
            if t.wanted.is_none_or(|at| at.elapsed() > MIC_KEPT) {
                t.mic = None;
                t.before.clear();
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        } else if t.opening.is_none() {
            t.before.clear();
        }
        if let Some(samples) = finished {
            t.note = None;
            match wake_learn::word_span(&samples) {
                Some((from, to)) if to - from >= RATE as usize / 5 => {
                    if let Err(why) = wake_learn::keep(&word, &samples[from..to]) {
                        t.note = Some(format!("It could not be kept: {why}"));
                    }
                    t.list = None;
                }
                _ => {
                    t.note = Some(format!(
                        "Nothing was heard. Hold the button down while you say “{word}”, and let go after it."
                    ));
                }
            }
        }
        if let Some((_, playback)) = &t.playing {
            if let Some(result) = playback.finished() {
                if let Err(why) = result {
                    t.note = Some(format!("It could not be played: {why}"));
                }
                t.playing = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if t.after_program.is_some() && !self.speech_download_busy() {
            let other = self
                .talk
                .wake
                .trial
                .teach
                .after_program
                .take()
                .unwrap_or_default();
            if voices::program_current() {
                self.learn_your_voice(other, ctx);
            } else {
                self.talk.wake.trial.teach.note = Some(format!(
                    "QuickAI's voice program {}, which learns how you say it, could not be downloaded. Press Learn to \
                     try again.",
                    voices::VOICE_PROGRAM.version
                ));
            }
            return;
        }
        let t = &mut self.talk.wake.trial.teach;
        if let Some(rx) = &t.learning {
            if let Ok((spotter, learnt)) = rx.try_recv() {
                t.learning = None;
                if self.talk.spotter.is_none() {
                    self.talk.spotter = spotter;
                }
                match learnt {
                    Ok((l, why)) => {
                        if l.spelt {
                            self.push_log(format!(
                                "[voice] Learnt how “{}” is said from {} recordings: {} ways heard, it wakes on {} of \
                                 them (before, {}); {} ways written.",
                                l.word,
                                l.samples,
                                l.lines.len(),
                                l.after,
                                l.before,
                                l.written.len()
                            ));
                        } else {
                            self.push_log(format!(
                                "[voice] Learnt how “{}” is written from {} recordings: {} ways{}.",
                                l.word,
                                l.samples,
                                l.written.len(),
                                why.as_deref()
                                    .map(|w| format!("; the wake word's model did not learn: {w}"))
                                    .unwrap_or_default()
                            ));
                        }
                        self.talk.wake.trial.teach.note = why.map(|w| {
                            format!(
                                "The wake word's model could not learn from them ({w}). Your voice is still known by \
                                 its sound."
                            )
                        });
                        self.talk.wake.learnt = Some((word, Some(l)));
                        self.wake_keywords_changed(ctx);
                    }
                    Err(why) => {
                        self.talk.wake.trial.teach.note =
                            Some(format!("It could not learn: {why}"));
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
        }
    }

    /// The pointer is over the hold button: the microphone is opened (the waiting's, when it waits, else a new one on a
    /// thread), so that it is recording when the button is pressed.
    fn warm_teach_mic(&mut self, ctx: &egui::Context) {
        self.talk.wake.trial.teach.wanted = Some(Instant::now());
        let t = &self.talk.wake.trial.teach;
        if t.mic.is_some() || t.opening.is_some() {
            return;
        }
        if let Some(rec) = self.take_standby_recording() {
            self.talk.wake.trial.teach.mic = Some(rec);
            return;
        }
        let microphone = self.talk.settings.microphone.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let opened = capture::start(microphone.as_deref()).map_err(|e| e.detail().to_string());
            let _ = tx.send(opened);
            wake.request_repaint();
        });
        self.talk.wake.trial.teach.opening = Some(rx);
    }

    /// The person recorded the word, or marked it, enough times: what is learnt from the recordings is worked out on a
    /// thread, with the spotter that is not in use (or one started for it). `other` is what they said that was not
    /// the word (the unmarked rest of a try), for what is learnt not to wake on it.
    pub(super) fn learn_your_voice(&mut self, other: Vec<Vec<f32>>, ctx: &egui::Context) {
        let word = self.talk.settings.wake.word.clone();
        let Some(dir) = self
            .talk
            .wake
            .model
            .clone()
            .or_else(super::wake::wake_model_dir)
        else {
            return;
        };
        let stock = match self.stock_keywords(&dir) {
            Ok(lines) => lines,
            Err(why) => {
                self.talk.wake.trial.teach.note = Some(why);
                return;
            }
        };
        let paths = wake_learn::recordings(&word);
        if paths.len() < FEWEST {
            self.talk.wake.trial.teach.note = Some(format!(
                "Record “{word}” at least {FEWEST} times first: each is checked against what the others teach."
            ));
            return;
        }
        // the voice program that learns (0.5.0) comes first, by itself, when the one here is older or missing; learning
        // begins once it came
        if !voices::program_current() {
            self.talk.wake.trial.teach.note = None;
            self.talk.wake.trial.teach.after_program = Some(other);
            if !self.speech_download_busy() {
                self.push_log(format!(
                    "[voice] Downloading QuickAI's voice program {}, which learns how the wake word is said.",
                    voices::VOICE_PROGRAM.version
                ));
                self.download_speech_model(&WAKE_MODEL, None, ctx);
            }
            return;
        }
        let Some(program) = voices::program() else {
            self.talk.wake.trial.teach.note =
                Some("QuickAI's voice program is not on this computer yet.".into());
            return;
        };
        // the waiting gives its spotter back
        self.stop_standby();
        let spotter = self.talk.spotter.take();
        let threshold = wake_word::threshold(self.talk.settings.wake.sensitivity, false);
        // the speech model that checks a wake writes each recording down too (C237)
        let speech = self.speech_to_text();
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let recordings: Vec<Vec<f32>> = paths
                .iter()
                .filter_map(|p| capture::read_wav(p).ok())
                .collect();
            let written: Vec<String> = match &speech {
                Some((engine, model, language)) => {
                    let given: Vec<Vec<f32>> = recordings
                        .iter()
                        .map(|r| wake_learn::for_writing(r))
                        .collect();
                    transcribe::write_each(*engine, model, &given, language.clone())
                        .into_iter()
                        .flatten()
                        .collect()
                }
                None => Vec::new(),
            };
            // a spotter of an older program (it ran before the new one came) cannot spell: a new one is started
            let mut spotter = match spotter {
                Some(s) if s.can_spell() => Ok(s),
                _ => Spotter::start(&program, &dir),
            };
            // without the wake word's model, what was written is still learnt, and the voice is still known by its sound
            let learnt = wake_learn::learn(
                spotter.as_mut().ok(),
                &word,
                &stock,
                threshold,
                &recordings,
                &other,
                &written,
            )
            .map(|(l, why)| (l, why.or_else(|| spotter.as_ref().err().cloned())));
            let _ = tx.send((spotter.ok(), learnt));
            wake.request_repaint();
        });
        let t = &mut self.talk.wake.trial.teach;
        t.note = None;
        t.learning = Some(rx);
    }

    /// Your voice, under Try it; true when a setting changed.
    pub(super) fn show_your_voice(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let p = theme::palette();
        let word = self.talk.settings.wake.word.clone();
        let mut ask = Ask::Nothing;
        let mut changed = false;
        let can = !super::wake::standby_model_missing()
            && !self.talk.wake.trial.recording()
            && self.talk.wake.trial.teach.learning.is_none();
        row_line(ui);
        let held = self.talk.wake.trial.teach.held.is_some();
        setting_row(
            ui,
            "Your voice",
            Some(
                "Hold the button while you say the word, about 8 times, from where you usually sit. A few more on \
                 another day help most. QuickAI learns how you say it, on this computer.",
            ),
            None,
            |ui| {
                let label = if held {
                    egui::RichText::new("●  Let go after the word").color(p.bad)
                } else {
                    egui::RichText::new(format!("Hold to say “{word}”"))
                };
                // no hover text: it would cover the recordings while the button is held
                let r = theme::button_sized(ui, Role::Normal, can, label, egui::vec2(0.0, 24.0));
                let down = r.is_pointer_button_down_on();
                if can && (r.hovered() || down) {
                    ask = Ask::Warm;
                }
                if can && down && !held {
                    ask = Ask::Press;
                } else if held && !down {
                    ask = Ask::Release;
                }
            },
        );
        match ask {
            Ask::Warm => self.warm_teach_mic(ctx),
            Ask::Press => {
                self.warm_teach_mic(ctx);
                let t = &mut self.talk.wake.trial.teach;
                let mut before = std::mem::take(&mut t.before);
                if let Some(rec) = &t.mic {
                    before.extend(rec.take());
                }
                let keep = (BEFORE_PRESS * RATE as f32) as usize;
                if before.len() > keep {
                    before.drain(..before.len() - keep);
                }
                t.held = Some((before, None));
                t.note = None;
                ctx.request_repaint();
            }
            Ask::Release => {
                if let Some((_, released)) = &mut self.talk.wake.trial.teach.held {
                    released.get_or_insert_with(Instant::now);
                }
                ctx.request_repaint();
            }
            _ => {}
        }
        ask = Ask::Nothing;
        if let Some(why) = &self.talk.wake.trial.teach.note {
            ui.label(egui::RichText::new(why.as_str()).small().color(p.warn));
        }
        let list: Vec<PathBuf> = self.talk.wake.trial.teach.recordings(&word).to_vec();
        // the recordings far from all the others (C237): likely cut short, or another word
        let far: Vec<PathBuf> = self
            .talk
            .wake
            .own
            .own()
            .map(|o| o.far().into_iter().map(PathBuf::from).collect())
            .unwrap_or_default();
        let playing = self
            .talk
            .wake
            .trial
            .teach
            .playing
            .as_ref()
            .map(|(path, _)| path.clone());
        if !list.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::muted(format!("Recordings ({}):", list.len())).small());
                let skip = list.len().saturating_sub(SHOWN);
                for (k, path) in list.iter().enumerate().skip(skip) {
                    let size = egui::vec2(24.0, 20.0);
                    let on = playing.as_ref() == Some(path);
                    let icon = if on { Icon::Stop } else { Icon::Play };
                    if icons::icon_button(ui, icon, size, !held, on)
                        .on_hover_text(format!("Play recording {}", k + 1))
                        .clicked()
                    {
                        ask = Ask::Play(path.clone());
                    }
                    ui.label(theme::muted(format!("{}", k + 1)).small());
                    if far.contains(path) {
                        ui.label(theme::muted("ⓘ").small()).on_hover_text(
                            "Far from all your other recordings: it may be cut short, or another word. Play it, and \
                             remove it if so.",
                        );
                    }
                    if icons::icon_button(ui, Icon::Close, egui::vec2(18.0, 20.0), !held, false)
                        .on_hover_text("Remove this recording")
                        .clicked()
                    {
                        ask = Ask::Remove(path.clone());
                    }
                    ui.add_space(4.0);
                }
            });
        }
        let learning = self.talk.wake.trial.teach.learning.is_some();
        let fetching = self.talk.wake.trial.teach.after_program.is_some();
        let learnt = self.learnt_now().cloned();
        let listening_for_it = self.talk.settings.wake.learnt;
        // the sound of the person's voice (C237)
        let own = &self.talk.wake.own;
        let voice_line = match (own.voice(), own.own()) {
            _ if !listening_for_it || list.is_empty() => None,
            (Some(v), Some(o)) => {
                let mut line = format!(
                    "Known by the sound of your voice: the others recognise {} of {} recordings.",
                    v.recognised,
                    v.recordings()
                );
                match o.far().len() {
                    0 => {}
                    1 => line.push_str(" The one marked ⓘ is far from all the others."),
                    n => line.push_str(&format!(" The {n} marked ⓘ are far from all the others.")),
                }
                if list.len() < SUGGESTED {
                    line.push_str(&format!(" About {SUGGESTED} work well."));
                }
                Some(line)
            }
            (None, Some(_)) if own.building.is_none() => Some(format!(
                "Fewer than {} of your recordings hold the word clearly: record it a few more times.",
                Voice::LEAST
            )),
            _ if list.len() < Voice::LEAST => Some(format!(
                "With {} recordings or more, QuickAI also knows the word by the sound of your voice ({} so far; about \
                 {SUGGESTED} work well).",
                Voice::LEAST,
                list.len()
            )),
            _ => None,
        };
        if let Some(line) = voice_line {
            ui.label(egui::RichText::new(line).small().color(p.text));
        }
        if fetching {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0).color(p.muted));
                ui.label(
                    theme::muted(format!(
                        "Downloading QuickAI's voice program {}, which learns how you say it; it learns once that is done…",
                        voices::VOICE_PROGRAM.version
                    ))
                    .small(),
                );
            });
        } else if learning {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0).color(p.muted));
                ui.label(theme::muted(format!("Learning how you say “{word}”…")).small());
            });
        } else if let Some(l) = &learnt {
            if l.spelt {
                let mut said = if l.lines.is_empty() {
                    format!(
                        "The wake word's model learnt nothing new from {} recordings: it already hears “{word}” as \
                         expected, or heard something too far from it.",
                        l.samples
                    )
                } else {
                    format!(
                        "The wake word's model learnt how you say “{word}” from {} recordings. Checked one at a time \
                         against what the others taught, it now wakes on {} of {} (before, {} of {}).",
                        l.samples, l.after, l.samples, l.before, l.samples
                    )
                };
                if l.dropped > 0 {
                    said.push_str(&format!(
                        " {} of the ways it heard you were left out: they also woke on the rest of your try.",
                        l.dropped
                    ));
                }
                ui.label(egui::RichText::new(said).small().color(p.text));
            }
            if !l.written.is_empty() {
                let shown: Vec<String> =
                    l.written.iter().take(4).map(|w| format!("“{w}”")).collect();
                let more = l.written.len().saturating_sub(4);
                ui.label(
                    egui::RichText::new(format!(
                        "The speech model writes it as {}{}: after a sound like your voice, those count as the word \
                         too.",
                        shown.join(", "),
                        if more > 0 { format!(" and {more} more") } else { String::new() }
                    ))
                    .small()
                    .color(p.text),
                );
            }
        } else if list.len() < FEWEST {
            ui.label(
                theme::muted(format!(
                    "Say it as you would to wake QuickAI. After {FEWEST} recordings or more, QuickAI can learn from them."
                ))
                .small(),
            );
        }
        // the switch, once anything was learnt or the voice is known
        let anything = learnt
            .as_ref()
            .is_some_and(|l| !l.lines.is_empty() || !l.written.is_empty())
            || list.len() >= Voice::LEAST;
        if anything && !learning && !fetching {
            let mut on = self.talk.settings.wake.learnt;
            if switch_row(
                ui,
                "Also listen for how I say it",
                None,
                Some(
                    "Off, only the usual way of saying the word wakes it: not the sound of your voice, nor the ways \
                     you were heard and written.",
                ),
                &mut on,
                true,
            ) {
                self.talk.settings.wake.learnt = on;
                changed = true;
                self.wake_keywords_changed(ctx);
            }
        }
        ui.horizontal(|ui| {
            let enough = list.len() >= FEWEST;
            let learn_label = if learnt.is_some() {
                format!("Learn again from {}", list.len())
            } else {
                format!("Learn from {}", list.len())
            };
            if !list.is_empty()
                && theme::button_sized(
                    ui,
                    Role::Normal,
                    enough && !learning && !fetching && !held,
                    learn_label,
                    egui::vec2(0.0, 22.0),
                )
                .on_hover_text(if enough {
                    "Has the wake word's model and the speech model hear each recording, and listens too for the ways \
                     they heard you that are close to the word. The sound of your voice needs no learning: it is known \
                     from the recordings."
                } else {
                    "Record the word once more first: each recording is checked against what the others teach."
                })
                .clicked()
            {
                ask = Ask::Learn;
            }
            if (learnt.is_some() || !list.is_empty())
                && theme::button_sized(ui, Role::Quiet, !learning, "Forget it", egui::vec2(0.0, 22.0))
                    .on_hover_text("Deletes these recordings and everything learnt from them.")
                    .clicked()
            {
                ask = Ask::Forget;
            }
            if !list.is_empty()
                && theme::button_sized(ui, Role::Quiet, true, "Open the folder", egui::vec2(0.0, 22.0))
                    .clicked()
            {
                let dir = wake_learn::dir_of(&word);
                let _ = std::fs::create_dir_all(&dir);
                super::workbench::open_folder(&dir);
            }
        });
        match ask {
            Ask::Play(path) => {
                let t = &mut self.talk.wake.trial.teach;
                let again = t.playing.as_ref().is_some_and(|(p, _)| *p == path);
                t.playing = None;
                if !again {
                    match capture::read_wav(&path) {
                        Ok(samples) => t.playing = Some((path, capture::play(samples))),
                        Err(why) => t.note = Some(format!("It could not be played: {why}")),
                    }
                }
                ctx.request_repaint();
            }
            Ask::Remove(path) => {
                let t = &mut self.talk.wake.trial.teach;
                if let Err(e) = std::fs::remove_file(&path) {
                    t.note = Some(format!("It could not be removed: {e}"));
                }
                t.list = None;
            }
            Ask::Learn => self.learn_your_voice(self.unmarked_of_try(), ctx),
            Ask::Forget => {
                if let Err(why) = wake_learn::forget(&word) {
                    self.talk.wake.trial.teach.note =
                        Some(format!("It could not all be deleted: {why}"));
                }
                self.talk.wake.trial.teach.list = None;
                self.talk.wake.said_again.retain(|(w, _)| *w != word);
                self.talk.wake.learnt = Some((word, None));
                self.wake_keywords_changed(ctx);
            }
            _ => {}
        }
        changed
    }
}
