//! The wake word (C231): QuickAI waits for a word ("Sebastian" unless the person chose another), then a spoken
//! conversation runs in the open chat, and it ends by itself. What waits and spots the word is
//! `crate::voice::standby` (quickai-voice `--wake`); when the conversation is over is `crate::voice::conversation`;
//! this is how the window uses them and shows them.
//!
//! - Waiting: a chip at the top right of the chat ("● Sebastian", click to pause) and a dot on the microphone (S2).
//!   Nothing is drawn again while it waits: its thread asks for a frame only when the word was heard.
//! - Woken: a short rising tone, then hands-free's cover, which says it woke; the recording that heard the word goes
//!   on, so that what was said right after the word is kept. What is written down must begin with the word (else it
//!   woke by mistake, and ends at once).
//! - After each answer it listens for more for a while (twice as long after a question) without the word; the word
//!   also interrupts an answer that is being read. It ends on closing words, the model's end mark, silence, Done or
//!   Esc, or a failure, with a falling tone and a note that says why.
//! - Behind other windows, a small panel stays on top while a conversation runs (M1); minimized, the window has no
//!   frames (eframe), and the conversation goes on by voice alone (`App::logic`).

// without speech to text (feature `voice` off) there is no waiting: the parts only it uses are left unused
#![cfg_attr(
    not(feature = "voice"),
    allow(dead_code, unused_imports, unused_variables)
)]

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui;

use super::talk::{Greeting, HandsFree, Phase, Purpose, CAN_HEAR};
use super::theme::{self, Role};
use super::App;
use crate::voice::conversation::{self, Ended};
use crate::voice::settings::{FOLLOW_UP_CHOICES, WAKE_MODEL};
use crate::voice::voices;
use crate::voice::wake_word;
#[cfg(feature = "voice")]
use crate::voice::{
    capture,
    standby::{self, Outcome, Parts, Spotter, Standby},
    vad::{Heard, Vad},
};

/// How long it waits for the question after the word alone ("Sebastian." and a pause), at least: from the greeting's
/// end, or from the word when there is no greeting; longer when the person chose a longer time to say more.
const AFTER_THE_WORD: Duration = Duration::from_secs(10);
/// What is listened to for the question begins this long after the word's end as the spotter tells it (it is known to
/// a tenth of a second or two): the word's own end does not count as the question.
const WORD_GUARD: f32 = 0.2;
/// How much of what came before the word's end is kept for the speech model: the word, and not what was said before it.
const BEFORE_THE_WORD_END: f32 = 2.0;
/// How long the note that a conversation ended stays in the chip.
const ENDED_SHOWN: Duration = Duration::from_secs(8);
/// The strip at the top of the chat that the chip takes (the conversation begins under it).
pub(super) const CHIP_STRIP: f32 = 34.0;
/// How long Try it records.
const TRY_FOR: Duration = Duration::from_millis(2500);

/// One of the wake word's switches in Settings: the setting it turns on and off.
type WakeSwitch = fn(&mut crate::voice::settings::WakeSettings) -> &mut bool;

/// What the window keeps of the wake word.
#[derive(Default)]
pub(super) struct WakeState {
    /// Paused from the chip, until it is clicked again (not kept).
    pub(super) paused: bool,
    /// Why it cannot wait (the program, the model, the word, the microphone): it tries again when a setting changes or
    /// the chip is clicked.
    pub(super) failed: Option<String>,
    /// The last conversation ended: when, and why.
    pub(super) ended: Option<(Instant, String)>,
    /// The waiting going on is the stricter one (a conversation runs, or an answer is read aloud).
    strict: bool,
    /// A setting changed: the waiting starts again with it.
    restart: bool,
    /// The microphone's cleaning failing was said in the log (C232).
    clean_failure_logged: bool,
    /// The voice program was found missing or older than the release QuickAI downloads, and its download asked for
    /// (once a run: QuickAI updated brings the new one by itself).
    program_asked: bool,
    /// A new voice program came: the spotter is started again with it.
    fresh_program: bool,
    /// The window is minimized (no frames are drawn).
    hidden: bool,
    /// Where the wake word's model is, looked for again every few seconds while it is not here.
    model: Option<PathBuf>,
    looked: Option<Instant>,
    /// The word's pieces of the model's vocabulary, from its `bpe.model`.
    tokenizer: Option<wake_word::Tokenizer>,
    /// The spotter being started on a thread (it loads its model).
    #[cfg(feature = "voice")]
    starting: Option<Receiver<Result<Spotter, String>>>,
    /// The tone being played.
    #[cfg(feature = "voice")]
    tone: Option<capture::Playback>,
    /// The word as it is typed in Settings › Voice, until it is taken, and why it was not.
    pub(super) typed: Option<String>,
    word_note: Option<String>,
    pub(super) trial: WakeTrial,
}

/// Settings › Voice › Try it (W2): the word said once, recorded, and how close it came to waking it.
#[derive(Default)]
pub(super) struct WakeTrial {
    #[cfg(feature = "voice")]
    recording: Option<(capture::Recording, Instant)>,
    scoring: Option<Receiver<Result<f32, String>>>,
    /// The tries' scores (the highest threshold that woke, 0 when none did), newest last, or why it could not.
    results: Vec<Result<f32, String>>,
}

impl WakeTrial {
    fn busy(&self) -> bool {
        #[cfg(feature = "voice")]
        let recording = self.recording.is_some();
        #[cfg(not(feature = "voice"))]
        let recording = false;
        recording || self.scoring.is_some()
    }
}

/// A short tone of two notes, rising when it wakes and falling when it ends: quiet, with soft edges.
fn tone(rising: bool) -> Vec<f32> {
    let rate = crate::voice::RATE as f32;
    let notes = if rising {
        [660.0, 880.0]
    } else {
        [880.0, 587.0]
    };
    let each = (rate * 0.09) as usize;
    let fade = (rate * 0.012) as usize;
    let mut out = Vec::with_capacity(each * 2);
    for f in notes {
        for i in 0..each {
            let edge = (i.min(each - 1 - i) as f32 / fade as f32).min(1.0);
            let t = i as f32 / rate;
            out.push((t * f * std::f32::consts::TAU).sin() * 0.16 * edge);
        }
    }
    out
}

impl App {
    /// A conversation the wake word started is running.
    pub(super) fn in_wake_conversation(&self) -> bool {
        self.talk.hands_free.as_ref().is_some_and(|hf| hf.woken)
    }

    /// What the request says too while a conversation the wake word started runs: answers that suit being read, and
    /// the end mark (when the model may end it).
    pub(super) fn spoken_note(&self) -> Option<String> {
        self.in_wake_conversation()
            .then(|| conversation::spoken_note(self.talk.settings.wake.model_ends))
    }

    /// It waits for the word now.
    pub(super) fn wake_waiting(&self) -> bool {
        #[cfg(feature = "voice")]
        {
            self.talk.standby.is_some()
        }
        #[cfg(not(feature = "voice"))]
        {
            false
        }
    }

    /// Whether it should wait now, and with the stricter threshold: not while the microphone is used for something
    /// else, nor without a model to answer.
    #[cfg(feature = "voice")]
    fn wake_wanted(&self) -> Option<bool> {
        let s = &self.talk.settings;
        let w = &self.talk.wake;
        if !CAN_HEAR
            || !s.enabled
            || !s.wake.enabled
            || w.paused
            || w.failed.is_some()
            || w.model.is_none()
            || w.trial.busy()
            || (w.hidden && !s.wake.minimized)
            || self.talk.listening.is_some()
            || self.talk.writing.is_some()
            || !self.chat_ready_for_wake()
        {
            return None;
        }
        // over an answer read aloud the word is heard more strictly, unless the answer is taken out of what the
        // microphone hears (C232: the microphone cleaned up, and quickai-voice says what it plays)
        let over_voice = !crate::voice::clean::cancels_echo();
        match &self.talk.hands_free {
            // while it answers, the word interrupts it
            Some(hf) if hf.woken && matches!(hf.phase, Phase::Waiting | Phase::Answering) => {
                Some(over_voice)
            }
            Some(_) => None,
            None => Some(self.talk.reading.is_some() && over_voice),
        }
    }

    fn chat_ready_for_wake(&self) -> bool {
        self.chat_running() && (self.chat_model().is_some() || self.setup_in_use().is_some())
    }

    /// Each frame (and each call of `App::logic` while minimized): the waiting started, stopped or looked at, the tone,
    /// and the end mark of the answer.
    pub(super) fn poll_wake(&mut self, ctx: &egui::Context) {
        #[cfg(feature = "voice")]
        {
            self.talk.wake.hidden = ctx.input(|i| i.viewport().minimized == Some(true));
            if self
                .talk
                .wake
                .tone
                .as_ref()
                .is_some_and(|t| t.finished().is_some())
            {
                self.talk.wake.tone = None;
            }
            self.take_end_mark();
            self.poll_wake_trial(ctx);
            if !self.talk.wake.clean_failure_logged {
                if let Some(why) = crate::voice::clean::failed() {
                    self.talk.wake.clean_failure_logged = true;
                    self.push_log(format!(
                        "[voice] The microphone is not cleaned up ({why}): it is used as it is."
                    ));
                }
            }
            if !self.talk.settings.enabled || !self.talk.settings.wake.enabled {
                self.stop_standby();
                return;
            }
            self.look_for_wake_model();
            self.update_voice_program(ctx);
            self.poll_spotter_start();
            // the waiting ended by itself: the word was heard, or something failed
            if self.talk.standby.as_ref().is_some_and(Standby::finished) {
                if let Some(parts) = self.talk.standby.take().and_then(Standby::stop) {
                    self.waiting_ended(parts, ctx);
                }
                return;
            }
            let wanted = self.wake_wanted();
            let restart = std::mem::take(&mut self.talk.wake.restart);
            match (self.talk.standby.is_some(), wanted) {
                (true, None) => self.stop_standby(),
                (true, Some(strict)) if restart || strict != self.talk.wake.strict => {
                    let rec = self.take_standby_recording();
                    self.start_standby(if restart { None } else { rec }, strict, ctx);
                }
                (false, Some(strict)) => self.start_standby(None, strict, ctx),
                _ => {}
            }
        }
        #[cfg(not(feature = "voice"))]
        let _ = ctx;
    }

    /// QuickAI updated wants a newer voice program than the one here (or there is none): it is downloaded by itself,
    /// once a run, since turning the wake word on asked for it. An older one still listens meanwhile.
    #[cfg(feature = "voice")]
    fn update_voice_program(&mut self, ctx: &egui::Context) {
        if self.talk.wake.program_asked
            || self.talk.wake.model.is_none()
            || voices::program_current()
            || self.speech_download_busy()
        {
            return;
        }
        self.talk.wake.program_asked = true;
        self.push_log(format!(
            "[voice] Downloading QuickAI's voice program {} for the wake word.",
            voices::VOICE_PROGRAM.version
        ));
        self.download_speech_model(&WAKE_MODEL, None, ctx);
    }

    /// QuickAI's voice program came (with a model, or alone): a wake word that waits starts again with it, and one
    /// that failed for want of it tries again.
    pub(super) fn voice_program_came(&mut self) {
        let w = &mut self.talk.wake;
        w.fresh_program = true;
        w.restart = true;
        w.failed = None;
    }

    /// Looks for the wake word's model: at once when it was not looked for, then every few seconds while it is not
    /// here (it may be downloading).
    #[cfg(feature = "voice")]
    fn look_for_wake_model(&mut self) {
        let w = &mut self.talk.wake;
        if w.model.is_some()
            || w.looked
                .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
        {
            return;
        }
        w.looked = Some(Instant::now());
        w.model = standby::model_dir();
    }

    /// The keyword lines for the word chosen, from the model's vocabulary.
    fn wake_keywords(&mut self, dir: &std::path::Path) -> Result<String, String> {
        if self.talk.wake.tokenizer.is_none() {
            let t = wake_word::Tokenizer::load(&dir.join(WAKE_MODEL.files[4].name))?;
            self.talk.wake.tokenizer = Some(t);
        }
        let word = self.talk.settings.wake.word.clone();
        if let Some(why) = wake_word::unusable(&word) {
            return Err(why);
        }
        self.talk
            .wake
            .tokenizer
            .as_ref()
            .map_or(Err("the wake word's model is not here".into()), |t| {
                t.keyword_lines(&word)
            })
    }

    /// Starts waiting: the spotter (started on a thread the first time), the word, and the microphone (`rec`, the one
    /// it had, else opened).
    #[cfg(feature = "voice")]
    fn start_standby(
        &mut self,
        rec: Option<capture::Recording>,
        strict: bool,
        ctx: &egui::Context,
    ) {
        let Some(dir) = self.talk.wake.model.clone() else {
            return;
        };
        let lines = match self.wake_keywords(&dir) {
            Ok(lines) => lines,
            Err(why) => {
                return self.wake_failed(format!("“{}”: {why}", self.talk.settings.wake.word))
            }
        };
        if std::mem::take(&mut self.talk.wake.fresh_program) {
            self.talk.spotter = None;
            self.talk.wake.starting = None;
        }
        let Some(mut spotter) = self.talk.spotter.take() else {
            // the first time, the program starts and loads its model on a thread of its own
            if self.talk.wake.starting.is_none() {
                let Some(program) = voices::program() else {
                    return self.wake_failed(
                        "QuickAI's voice program, which hears the wake word, is not on this computer yet. Turn the \
                         wake word off and on in Settings › Voice to download it."
                            .into(),
                    );
                };
                let (tx, rx) = std::sync::mpsc::channel();
                let wake = ctx.clone();
                std::thread::spawn(move || {
                    let started = Spotter::start(&program, &dir).and_then(|mut s| {
                        s.set_keywords(&lines)?;
                        Ok(s)
                    });
                    let _ = tx.send(started);
                    wake.request_repaint();
                });
                self.talk.wake.starting = Some(rx);
            }
            return;
        };
        if spotter.keywords.as_deref() != Some(lines.as_str()) {
            if let Err(why) = spotter.set_keywords(&lines) {
                self.talk.spotter = Some(spotter);
                return self.wake_failed(format!("“{}”: {why}", self.talk.settings.wake.word));
            }
        }
        let rec = match rec {
            Some(rec) => rec,
            None => match capture::start(self.talk.settings.microphone.as_deref()) {
                Ok(rec) => rec,
                Err(e) => {
                    self.talk.spotter = Some(spotter);
                    return self
                        .wake_failed(format!("The microphone does not work: {}", e.detail()));
                }
            },
        };
        let threshold = wake_word::threshold(self.talk.settings.wake.sensitivity, strict);
        let wake = ctx.clone();
        self.talk.standby = Some(Standby::start(rec, spotter, threshold, move || {
            wake.request_repaint()
        }));
        self.talk.wake.strict = strict;
    }

    /// The spotter that was started on a thread is ready (or failed): waiting begins on the next frame.
    #[cfg(feature = "voice")]
    fn poll_spotter_start(&mut self) {
        let Some(rx) = &self.talk.wake.starting else {
            return;
        };
        let Ok(started) = rx.try_recv() else {
            return;
        };
        self.talk.wake.starting = None;
        match started {
            Ok(spotter) => self.talk.spotter = Some(spotter),
            Err(why) => self.wake_failed(why),
        }
    }

    fn wake_failed(&mut self, why: String) {
        if self.talk.wake.failed.as_deref() != Some(why.as_str()) {
            self.push_log(format!("[voice] The wake word is not listened for: {why}"));
        }
        self.talk.wake.failed = Some(why);
    }

    /// Stops waiting; the spotter is kept for the next time, the microphone closed.
    #[cfg(feature = "voice")]
    pub(super) fn stop_standby(&mut self) {
        drop(self.take_standby_recording());
    }

    /// Stops waiting and gives its microphone, still recording, for something else to use.
    #[cfg(feature = "voice")]
    pub(super) fn take_standby_recording(&mut self) -> Option<capture::Recording> {
        let parts = self.talk.standby.take()?.stop()?;
        let Parts { rec, spotter, .. } = parts;
        self.talk.spotter = Some(spotter);
        let _ = rec.take();
        Some(rec)
    }

    /// The waiting ended by itself.
    #[cfg(feature = "voice")]
    fn waiting_ended(&mut self, parts: Parts, ctx: &egui::Context) {
        let Parts {
            rec,
            spotter,
            outcome,
        } = parts;
        match outcome {
            Outcome::Stopped => self.talk.spotter = Some(spotter),
            Outcome::Woke { samples, word_end } => {
                self.talk.spotter = Some(spotter);
                self.woke(rec, samples, word_end, ctx);
            }
            // the program may have stopped: it is started again the next time
            Outcome::Failed(why) => self.wake_failed(why),
            Outcome::Microphone(e) => {
                self.talk.spotter = Some(spotter);
                self.wake_failed(format!("The microphone stopped: {}", e.detail()));
            }
        }
    }

    /// How long it waits for the question after the word.
    pub(super) fn after_the_word(&self) -> Duration {
        Duration::from_secs(u64::from(self.talk.settings.wake.follow_up_s)).max(AFTER_THE_WORD)
    }

    /// The word was heard in `samples` (ending at `word_end`): a conversation begins, or the answer being given stops,
    /// and what is said next is listened to on the same recording. The question is waited for from after the word: a
    /// pause after it ("Sebastian." then the question) does not end what was said, and nothing said is lost.
    #[cfg(feature = "voice")]
    fn woke(
        &mut self,
        rec: capture::Recording,
        samples: Vec<f32>,
        word_end: usize,
        ctx: &egui::Context,
    ) {
        let rate = crate::voice::RATE as f32;
        let word = self.talk.settings.wake.word.clone();
        let after_the_word = self.after_the_word();
        let interrupting = self.talk.hands_free.is_some();
        // the room from the stretch the word was heard in, and then only what came after the word
        let mut vad = Vad::new(self.talk.settings.pause_ms);
        vad.learn_room(&samples);
        let listen_from = (word_end + (WORD_GUARD * rate) as usize).min(samples.len());
        let before = vad.push(&samples[listen_from..]);
        let fresh = rec.take();
        let now = vad.push(&fresh);
        // the question came with the word ("Sebastian, what time is it")
        let asking = vad.talking() || before != Heard::Nothing || now != Heard::Nothing;
        let mut kept = if interrupting {
            // the answer stops; what is said after the word is the next question (no tone: the voice stopping says it)
            if self.chat.replying() {
                self.chat.stop();
                self.poll_chat();
            }
            self.stop_reading();
            let last_reply = self.chat.turns.iter().rposition(|t| !t.from_person);
            if let Some(hf) = &mut self.talk.hands_free {
                hf.read_turn = last_reply;
                hf.phase = Phase::Listening;
                hf.check_wake = false;
                hf.model_closed = false;
                hf.note = None;
                hf.greeting = None;
                hf.follow_up = (!asking).then(|| (Instant::now(), after_the_word));
            }
            samples[word_end.min(samples.len())..].to_vec()
        } else {
            // the answer of the box being read is not heard over
            self.stop_reading();
            let greeting = if asking { None } else { self.say_greeting(ctx) };
            if greeting.is_none() {
                self.play_tone(true);
            }
            self.active_tab = super::Tab::Chat;
            self.talk.wake.ended = None;
            self.talk.card = None;
            self.talk.hands_free = Some(HandsFree {
                woken: true,
                follow_up: Some((Instant::now(), after_the_word)),
                check_wake: true,
                greeting,
                ..HandsFree::new(Phase::Listening)
            });
            let from = word_end.saturating_sub((BEFORE_THE_WORD_END * rate) as usize);
            samples[from.min(samples.len())..].to_vec()
        };
        if let Some(hf) = &mut self.talk.hands_free {
            hf.spoke = asking;
        }
        self.push_log(format!("[voice] Heard “{word}”."));
        // the recording that heard the word listens on: what was said right after the word is in it already
        kept.extend(fresh);
        self.talk.listening = Some(super::talk::Listening {
            rec,
            purpose: Purpose::HandsFree,
            started: Instant::now(),
            samples: kept,
            vad,
            // what holds the word is kept for the speech model, whether or not the question has begun
            voiced: true,
            levels: Default::default(),
        });
        ctx.request_repaint();
    }

    /// Says the greeting (Settings › Voice), when it is on and something reads aloud here: what it is saying, or
    /// `None` (the tone is played instead).
    fn say_greeting(&mut self, ctx: &egui::Context) -> Option<Greeting> {
        let s = &self.talk.settings;
        let text = s.wake.greeting.trim().to_string();
        if !s.wake.greet || text.is_empty() || !self.talk.can_read || s.hands_free_muted {
            return None;
        }
        let (voice, speed, symbols) = (s.voice.clone(), s.speed, s.read_symbols);
        if self.speaker(ctx).available().is_err() {
            return None;
        }
        self.talk.next += 1;
        let utterance = self.talk.next;
        let sentences = crate::voice::spoken::sentences(&text)
            .iter()
            .map(|t| crate::voice::spoken::voiced(t, symbols))
            .collect::<Vec<_>>();
        if sentences.is_empty() {
            return None;
        }
        self.speaker(ctx)
            .say(utterance, sentences, false, voice, speed);
        Some(Greeting {
            utterance,
            since: Instant::now(),
            until: None,
        })
    }

    /// The voice said `utterance` (or could not, `failed`): when it is the greeting, the question is listened for once
    /// its last sound is gone.
    pub(super) fn greeting_said(&mut self, utterance: u64, failed: Option<&str>) {
        let Some(hf) = &mut self.talk.hands_free else {
            return;
        };
        let Some(g) = hf.greeting.as_mut().filter(|g| g.utterance == utterance) else {
            return;
        };
        g.until = Some(Instant::now() + super::talk::GREETING_ECHO);
        if let Some(why) = failed {
            self.push_log(format!("[voice] The greeting could not be said: {why}"));
            self.play_tone(true);
        }
    }

    fn play_tone(&mut self, rising: bool) {
        #[cfg(feature = "voice")]
        if self.talk.settings.wake.tones {
            self.talk.wake.tone = Some(capture::play(tone(rising)));
        }
    }

    /// What a conversation the wake word started heard, before it is sent: the word taken off (and checked: what does
    /// not begin with it was not for QuickAI), and what only ends it or only noise made. `None` when nothing is sent.
    pub(super) fn wake_heard(&mut self, text: String, ctx: &egui::Context) -> Option<String> {
        let Some(hf) = &mut self.talk.hands_free else {
            return Some(text);
        };
        if !hf.woken {
            return Some(text);
        }
        let word = self.talk.settings.wake.word.clone();
        let base = Duration::from_secs(u64::from(self.talk.settings.wake.follow_up_s));
        let mut text = text;
        if std::mem::take(&mut hf.check_wake) {
            let Some(rest) = wake_word::after_wake_word(&text, &word) else {
                self.push_log(format!(
                    "[voice] “{}” did not begin with “{word}”.",
                    text.trim()
                ));
                self.end_conversation(Ended::NotMeant, ctx);
                return None;
            };
            text = rest;
            // the word alone: it listens for the question
            if conversation::made_up(&text) {
                hf.note = None;
                hf.follow_up = Some((Instant::now(), base.max(AFTER_THE_WORD)));
                self.listen_again_woken(ctx);
                return None;
            }
        } else if let Some(rest) = wake_word::after_wake_word(&text, &word) {
            // the word said again while it listened for more: it is taken off, and said alone, it is answered as at the
            // start (the greeting, or the tone) and the question waited for
            text = rest;
            if conversation::made_up(&text) {
                hf.note = None;
                hf.check_wake = false;
                self.push_log(format!("[voice] Heard “{word}” again."));
                let greeting = self.say_greeting(ctx);
                if greeting.is_none() {
                    self.play_tone(true);
                }
                let after = self.after_the_word();
                if let Some(hf) = &mut self.talk.hands_free {
                    hf.greeting = greeting;
                    hf.follow_up = Some((Instant::now(), after));
                }
                self.listen_again_woken(ctx);
                return None;
            }
        } else if conversation::made_up(&text) {
            // noise, or what whisper writes for it: nothing more was said
            self.end_conversation(Ended::Quiet, ctx);
            return None;
        }
        if self.talk.settings.wake.end_on_words {
            if let Some(said) = conversation::closing(&text, &word) {
                self.end_conversation(Ended::Said(said), ctx);
                return None;
            }
        }
        Some(text)
    }

    fn listen_again_woken(&mut self, ctx: &egui::Context) {
        if let Some(hf) = &mut self.talk.hands_free {
            hf.phase = Phase::Listening;
        }
        self.start_listening(Purpose::HandsFree, ctx);
    }

    /// The answer in a conversation the wake word started was given (and read): it ends, or listens for more for a
    /// while.
    pub(super) fn after_spoken_answer(&mut self, error: Option<String>, ctx: &egui::Context) {
        self.take_end_mark();
        if let Some(why) = error {
            self.end_conversation(Ended::Failed(why), ctx);
            return;
        }
        let closed = self
            .talk
            .hands_free
            .as_ref()
            .is_some_and(|hf| hf.model_closed);
        if closed && self.talk.settings.wake.model_ends {
            self.end_conversation(Ended::Model, ctx);
            return;
        }
        let answer = self
            .chat
            .turns
            .iter()
            .rev()
            .find(|t| !t.from_person)
            .map(|t| t.text.clone())
            .unwrap_or_default();
        let base = Duration::from_secs(u64::from(self.talk.settings.wake.follow_up_s));
        if let Some(hf) = &mut self.talk.hands_free {
            hf.follow_up = Some((Instant::now(), conversation::follow_up(&answer, base)));
            hf.check_wake = false;
        }
        self.listen_again_woken(ctx);
    }

    /// The answer's end mark comes out of the chat once the answer is whole, and says the model closed the
    /// conversation.
    fn take_end_mark(&mut self) {
        let Some(hf) = &mut self.talk.hands_free else {
            return;
        };
        if !hf.woken || self.chat.replying() {
            return;
        }
        let Some(after) = hf.after else {
            return;
        };
        let Some(i) = self.chat.turns.iter().rposition(|t| !t.from_person) else {
            return;
        };
        if i <= after {
            return;
        }
        let (text, marked) = conversation::without_end_mark(&self.chat.turns[i].text, true);
        if marked {
            self.chat.turns[i].text = text;
            hf.model_closed = true;
        }
    }

    /// The time to say more ran out: what was said is written down, or, when nothing was said after the word or the
    /// answer, the conversation ends.
    pub(super) fn follow_up_over(&mut self, ctx: &egui::Context) {
        let spoke = self.talk.hands_free.as_ref().is_some_and(|hf| hf.spoke);
        if spoke {
            self.stop_listening(true, ctx);
        } else {
            self.end_conversation(Ended::Quiet, ctx);
        }
    }

    /// Back to chat, Esc or Ctrl+Shift+Space: a conversation the wake word started ends (and it waits again).
    pub(super) fn leave_hands_free(&mut self, ctx: &egui::Context) {
        if self.in_wake_conversation() {
            self.end_conversation(Ended::Person, ctx);
        } else {
            self.end_hands_free(ctx);
        }
    }

    /// The conversation ends: a falling tone, and a note of why in the chip and the log.
    pub(super) fn end_conversation(&mut self, why: Ended, ctx: &egui::Context) {
        let words = why.words();
        self.end_hands_free(ctx);
        self.play_tone(false);
        self.talk.wake.ended = Some((Instant::now(), words.clone()));
        self.push_log(format!("[voice] The conversation ended: {words}."));
        ctx.request_repaint();
        ctx.request_repaint_after(ENDED_SHOWN);
    }

    // ---- what is drawn ------------------------------------------------------------------------------------------

    /// The chip at the top right of the chat (S2): waiting for the word (click to pause), paused, why not, or why the
    /// last conversation ended.
    pub(super) fn show_wake_chip(&mut self, ctx: &egui::Context, chat_rect: egui::Rect) {
        if !self.wake_chip_shown() {
            return;
        }
        let s = &self.talk.settings;
        let p = theme::palette();
        let word = s.wake.word.clone();
        let w = &self.talk.wake;
        let ended = w
            .ended
            .as_ref()
            .filter(|(at, _)| at.elapsed() < ENDED_SHOWN)
            .map(|(_, why)| why.clone());
        let waiting = self.wake_waiting();
        let talking = self.in_wake_conversation();
        let (dot, label, hover): (egui::Color32, String, String) = if talking {
            (
                p.bad,
                word.clone(),
                "A conversation is running. Say “thanks” or press Esc to end it.".into(),
            )
        } else if w.paused {
            (
                p.muted.gamma_multiply(0.5),
                "Paused".into(),
                format!("Not listening for “{word}”. Click to listen again."),
            )
        } else if let Some(why) = &w.failed {
            (
                p.muted.gamma_multiply(0.5),
                word.clone(),
                format!("Not listening for “{word}”: {why}\nClick to try again."),
            )
        } else if waiting {
            let label = ended
                .as_ref()
                .map_or(word.clone(), |why| format!("Ended · {why}"));
            (
                p.ok,
                label,
                format!("Waiting for “{word}”. Click to pause. While it waits, the sound stays on this computer and is not kept."),
            )
        } else if w.model.is_none() {
            (
                p.muted.gamma_multiply(0.5),
                word.clone(),
                "The wake word's model is not on this computer yet: Settings › Voice downloads it."
                    .into(),
            )
        } else if !self.chat_ready_for_wake() {
            (
                p.muted.gamma_multiply(0.5),
                word.clone(),
                format!("It listens for “{word}” once a model is running to answer."),
            )
        } else {
            (
                p.muted.gamma_multiply(0.5),
                word.clone(),
                format!("“{word}” is not listened for while the microphone is in use."),
            )
        };
        let mut clicked = false;
        egui::Area::new(egui::Id::new("wake_chip"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(chat_rect.right_top() + egui::vec2(-14.0, 8.0))
            .show(ctx, |ui| {
                let font = egui::TextStyle::Small.resolve(ui.style());
                let galley = ui.painter().layout_no_wrap(label.clone(), font, p.body);
                let size = egui::vec2(galley.size().x + 30.0, 22.0);
                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                let fill = if response.hovered() {
                    p.card.lerp_to_gamma(p.line, 0.5)
                } else {
                    p.card
                };
                ui.painter().rect(
                    rect,
                    11.0,
                    fill,
                    egui::Stroke::new(1.0, p.line),
                    egui::StrokeKind::Inside,
                );
                let centre = egui::pos2(rect.left() + 12.0, rect.center().y);
                ui.painter().circle_filled(centre, 4.0, dot);
                ui.painter().galley(
                    egui::pos2(rect.left() + 21.0, rect.center().y - galley.size().y / 2.0),
                    galley,
                    p.body,
                );
                if response
                    .on_hover_text(hover)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    clicked = true;
                }
            });
        if clicked && !talking {
            let w = &mut self.talk.wake;
            if w.failed.take().is_none() {
                w.paused = !w.paused;
            } else {
                w.paused = false;
                w.model = None;
                w.looked = None;
            }
            w.ended = None;
            ctx.request_repaint();
        }
    }

    /// The chip is shown: voice and the wake word are on.
    pub(super) fn wake_chip_shown(&self) -> bool {
        let s = &self.talk.settings;
        CAN_HEAR && s.enabled && s.wake.enabled
    }

    /// The dot on the microphone while it waits for the word (S2).
    pub(super) fn paint_wake_dot(&self, painter: &egui::Painter, mic: egui::Rect) {
        if self.wake_waiting() && !self.in_wake_conversation() {
            let p = theme::palette();
            let at = mic.right_top() + egui::vec2(-7.0, 7.0);
            painter.circle_filled(at, 3.5, p.ok);
        }
    }

    /// What the hands-free cover says in a conversation the wake word started: its title and the line under it.
    pub(super) fn wake_cover_words(&self, phase: Phase) -> Option<(String, String)> {
        let hf = self.talk.hands_free.as_ref().filter(|hf| hf.woken)?;
        let word = &self.talk.settings.wake.word;
        Some(match phase {
            Phase::Listening if hf.greeting.is_some() => (
                "Listening…".into(),
                format!("“{}”", self.talk.settings.wake.greeting.trim()),
            ),
            Phase::Listening if hf.check_wake => (
                "Listening…".into(),
                format!("Heard “{word}”. Ask anything."),
            ),
            Phase::Listening if hf.follow_up.is_some() => (
                "Anything else?".into(),
                format!("Just speak, no need for “{word}”. Nothing more ends the conversation."),
            ),
            Phase::Listening => ("Listening…".into(), String::new()),
            Phase::Writing => ("Writing it down…".into(), "A moment.".into()),
            Phase::Waiting => ("Thinking…".into(), format!("“{}”", hf.heard)),
            Phase::Answering => ("Answering".into(), String::new()),
        })
    }

    /// The part of the time to say more that is left (1 to 0), for the ring of "Anything else?".
    pub(super) fn follow_up_left(&self) -> Option<f32> {
        let hf = self
            .talk
            .hands_free
            .as_ref()
            .filter(|hf| hf.woken && !hf.check_wake)?;
        let (since, within) = hf.follow_up?;
        if hf.phase != Phase::Listening {
            return None;
        }
        Some(1.0 - (since.elapsed().as_secs_f32() / within.as_secs_f32()).clamp(0.0, 1.0))
    }

    /// The small panel on top while a conversation runs and QuickAI's window is behind others (M1): what it is doing,
    /// what was heard or is read, and × to end it.
    pub(super) fn show_wake_panel(&mut self, ctx: &egui::Context) {
        let Some(hf) = self.talk.hands_free.as_ref().filter(|hf| hf.woken) else {
            return;
        };
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if focused {
            return;
        }
        let phase = hf.phase;
        let (title, mut line) = self
            .wake_cover_words(phase)
            .unwrap_or_else(|| ("Listening…".into(), String::new()));
        if phase == Phase::Answering {
            if let Some(s) = self
                .talk
                .reading
                .as_ref()
                .filter(|r| r.hands_free)
                .and_then(|r| r.sentence())
            {
                line = format!("“{s}”");
            }
        }
        let left = self.follow_up_left();
        let size = egui::vec2(340.0, 96.0);
        let mut builder = egui::ViewportBuilder::default()
            .with_title("QuickAI")
            .with_inner_size(size)
            .with_resizable(false)
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false);
        if let Some(screen) = ctx.input(|i| i.viewport().monitor_size) {
            builder = builder.with_position(egui::pos2(
                screen.x - size.x - 24.0,
                screen.y - size.y - 64.0,
            ));
        }
        let mut end = false;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("wake_panel"),
            builder,
            |ui, _class| {
                let p = theme::palette();
                egui::Frame::new()
                    .fill(p.card)
                    .stroke(egui::Stroke::new(1.0, p.line))
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ui.horizontal(|ui| {
                            let colour = match phase {
                                Phase::Listening => p.bad,
                                Phase::Answering => p.accent_text,
                                _ => p.muted,
                            };
                            let (dot, _) = ui
                                .allocate_exact_size(egui::vec2(16.0, 18.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot.center(), 5.0, colour);
                            if let Some(part) = left {
                                ring(ui.painter(), dot.center(), 8.0, part, colour);
                            }
                            ui.label(
                                egui::RichText::new(&title)
                                    .family(theme::semibold(ui))
                                    .color(p.text),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if theme::button_sized(
                                        ui,
                                        Role::Quiet,
                                        true,
                                        "×",
                                        egui::vec2(24.0, 22.0),
                                    )
                                    .on_hover_text("End the conversation (Esc).")
                                    .clicked()
                                    {
                                        end = true;
                                    }
                                },
                            );
                        });
                        if !line.is_empty() {
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(theme::muted(&line).small()).truncate());
                        }
                    });
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    end = true;
                }
            },
        );
        if end {
            self.end_conversation(Ended::Person, ctx);
        }
    }

    // ---- Settings › Voice › Wake word (W1, W2) ------------------------------------------------------------------

    /// The wake word's section of Settings › Voice; whether a setting changed.
    pub(super) fn show_wake_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        use super::settings_window::{group, row_line, setting_row, switch_row};
        if !CAN_HEAR {
            return false;
        }
        let p = theme::palette();
        let mut changed = false;
        ui.add_space(14.0);
        ui.label(theme::muted("WAKE WORD").small());
        ui.add_space(4.0);
        group(ui, |ui| {
            let mut on = self.talk.settings.wake.enabled;
            if switch_row(
                ui,
                "Listen for a wake word",
                Some("Say the word, then talk: a spoken conversation in the open chat, which ends by itself."),
                Some(
                    "While it waits, the microphone's sound stays on this computer. Only the last two seconds are kept, \
                     in memory, and nothing is written down or sent. After the wake word, what you say is written down \
                     on this computer, and the words go to the model that answers, wherever it runs. The system's \
                     microphone light stays on while it waits.",
                ),
                &mut on,
                true,
            ) {
                self.talk.settings.wake.enabled = on;
                self.talk.wake.failed = None;
                self.talk.wake.paused = false;
                changed = true;
                // the first time, its model (and the voice program that runs it) come; and the program alone, when
                // it is missing or older than the release this QuickAI downloads
                if on && (standby_model_missing() || !wake_program_current()) {
                    self.download_speech_model(&WAKE_MODEL, None, ctx);
                }
            }
            if !self.talk.settings.wake.enabled {
                ui.label(
                    theme::muted(format!(
                        "Off until you turn it on. The first time, a wake-word model of {} is downloaded.",
                        WAKE_MODEL.size_words()
                    ))
                    .small(),
                );
                return;
            }
            if standby_model_missing() {
                ui.horizontal(|ui| {
                    ui.label(
                        theme::muted("The wake word's model is not on this computer yet.").small(),
                    );
                    let busy = self.speech_download_busy();
                    if theme::button_sized(
                        ui,
                        Role::Normal,
                        !busy,
                        if busy { "Downloading…" } else { "Download" },
                        egui::vec2(0.0, 24.0),
                    )
                    .clicked()
                    {
                        self.download_speech_model(&WAKE_MODEL, None, ctx);
                    }
                });
            }
            if let Some(why) = &self.talk.wake.failed {
                ui.label(egui::RichText::new(why).small().color(p.warn));
            }
            row_line(ui);
            // the word: taken when it is whole (Enter, or the box left), and only when the model can spot it
            let mut typed = self
                .talk
                .wake
                .typed
                .clone()
                .unwrap_or_else(|| self.talk.settings.wake.word.clone());
            let mut trial = false;
            setting_row(
                ui,
                "Wake word",
                Some("A name of two or three syllables works best. English words only, for now."),
                None,
                |ui| {
                    ui.horizontal(|ui| {
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut typed)
                                .desired_width(140.0)
                                .hint_text(crate::voice::settings::DEFAULT_WAKE_WORD),
                        );
                        if edit.changed() {
                            self.talk.wake.typed = Some(typed.clone());
                        }
                        if edit.lost_focus() {
                            changed |= self.take_typed_word();
                        }
                        let can = !self.talk.wake.trial.busy() && !standby_model_missing();
                        if theme::button_sized(ui, Role::Normal, can, "Try it", egui::vec2(0.0, 24.0))
                            .on_hover_text("Say the word once, as you would across the room: it shows how close it came to waking.")
                            .clicked()
                        {
                            trial = true;
                        }
                    });
                },
            );
            if let Some(typed) = &self.talk.wake.typed {
                if let Some(why) = wake_word::unusable(typed) {
                    ui.label(egui::RichText::new(why).small().color(p.warn));
                }
            }
            if let Some(why) = &self.talk.wake.word_note {
                ui.label(egui::RichText::new(why).small().color(p.warn));
            }
            let word = self.talk.settings.wake.word.clone();
            if wake_word::short(&word) {
                ui.label(
                    theme::muted(format!(
                        "“{word}” is short: short words wake by mistake more often. Two or three syllables work best."
                    ))
                    .small(),
                );
            }
            if trial {
                self.start_wake_trial(ctx);
            }
            self.show_wake_trial(ui);
            row_line(ui);
            let mut sensitivity = self.talk.settings.wake.sensitivity;
            setting_row(
                ui,
                "Wakes",
                None,
                Some("Towards Easily, it misses the word less often and wakes by mistake more often."),
                |ui| {
                    // the row is laid out from the right: "Easily" is the slider's right end (1), and the slider's left
                    // end (0) is "Seldom by mistake"
                    ui.horizontal(|ui| {
                        ui.label(theme::muted("Easily").small());
                        let slider = ui.add(
                            egui::Slider::new(&mut sensitivity, 0.0..=1.0)
                                .show_value(false)
                                .step_by(0.05),
                        );
                        ui.label(theme::muted("Seldom by mistake").small());
                        if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                            changed = true;
                        }
                    });
                },
            );
            self.talk.settings.wake.sensitivity = sensitivity;
            row_line(ui);
            let follow = self.talk.settings.wake.follow_up_s;
            setting_row(
                ui,
                "After an answer, listen for more",
                None,
                Some("For this long it listens without the wake word; twice as long when the answer asked something."),
                |ui| {
                    egui::ComboBox::from_id_salt("wake_follow_up")
                        .selected_text(format!("{follow} seconds"))
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            for s in FOLLOW_UP_CHOICES {
                                if ui.selectable_label(s == follow, format!("{s} seconds")).clicked() {
                                    self.talk.settings.wake.follow_up_s = s;
                                    changed = true;
                                }
                            }
                        });
                },
            );
            // the greeting: what it answers to the word said alone
            row_line(ui);
            let mut greet = self.talk.settings.wake.greet;
            if switch_row(
                ui,
                "Answer when I say the word alone",
                None,
                Some("Say the word and pause, and QuickAI answers aloud before it listens for your question. Said together with the question, the word is not answered."),
                &mut greet,
                true,
            ) {
                self.talk.settings.wake.greet = greet;
                changed = true;
            }
            if greet {
                setting_row(ui, "What it says", None, None, |ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.talk.settings.wake.greeting)
                            .desired_width(220.0)
                            .hint_text(crate::voice::settings::DEFAULT_GREETING),
                    );
                    if edit.lost_focus() {
                        let text = self.talk.settings.wake.greeting.trim().to_string();
                        self.talk.settings.wake.greeting = if text.is_empty() {
                            crate::voice::settings::DEFAULT_GREETING.into()
                        } else {
                            text
                        };
                        changed = true;
                    }
                });
                if !self.talk.can_read || self.talk.settings.hands_free_muted {
                    ui.label(
                        theme::muted(
                            "Nothing reads aloud now, so the rising tone answers instead. Choose a voice under ANSWERS to hear it.",
                        )
                        .small(),
                    );
                }
            }
            let switches: [(&str, &str, WakeSwitch); 4] = [
                (
                    "End when I say “thanks” or “goodbye”",
                    "A short “thanks”, “that's all”, “goodbye” or “okay” after an answer ends the conversation. English only, for now.",
                    |w| &mut w.end_on_words,
                ),
                (
                    "Let the model end the conversation",
                    "The model is asked to say when you need nothing more; it ends the conversation after its answer.",
                    |w| &mut w.model_ends,
                ),
                (
                    "Tones when it wakes and ends",
                    "A short rising tone when it hears the word, and a falling one when the conversation ends.",
                    |w| &mut w.tones,
                ),
                (
                    "Also while the window is minimized",
                    "Minimized, the conversation is by voice alone; behind other windows, a small panel stays on top.",
                    |w| &mut w.minimized,
                ),
            ];
            for (title, hover, field) in switches {
                row_line(ui);
                let mut v = *field(&mut self.talk.settings.wake);
                if switch_row(ui, title, None, Some(hover), &mut v, true) {
                    *field(&mut self.talk.settings.wake) = v;
                    changed = true;
                }
            }
            ui.add_space(6.0);
            ui.label(
                theme::muted(
                    "While it waits, the microphone's sound stays on this computer. Only the last two seconds are kept, \
                     in memory, and nothing is written down or sent. After the wake word, what you say is written down on \
                     this computer, and the words go to the model that answers, wherever it runs. The system's \
                     microphone light stays on while it waits.",
                )
                .small(),
            );
        });
        changed
    }

    /// The word typed is taken, when the model can spot it; whether it changed.
    fn take_typed_word(&mut self) -> bool {
        let Some(typed) = self.talk.wake.typed.clone() else {
            return false;
        };
        let word = typed.split_whitespace().collect::<Vec<_>>().join(" ");
        if word.is_empty() {
            self.talk.wake.typed = None;
            return false;
        }
        if wake_word::unusable(&word).is_some() {
            return false;
        }
        // the model must have the pieces of it (it spells a rare word from letters, which it hears badly)
        if let Some(dir) = self.talk.wake.model.clone().or_else(wake_model_dir) {
            if self.talk.wake.tokenizer.is_none() {
                self.talk.wake.tokenizer =
                    wake_word::Tokenizer::load(&dir.join(WAKE_MODEL.files[4].name)).ok();
            }
            if let Some(Err(why)) = self
                .talk
                .wake
                .tokenizer
                .as_ref()
                .map(|t| t.keyword_lines(&word))
            {
                self.talk.wake.word_note = Some(format!(
                    "“{word}” cannot be used: {why}. The word in use stays “{}”.",
                    self.talk.settings.wake.word
                ));
                return false;
            }
        }
        self.talk.wake.typed = None;
        self.talk.wake.word_note = None;
        if word == self.talk.settings.wake.word {
            return false;
        }
        self.talk.settings.wake.word = word;
        self.talk.wake.failed = None;
        self.talk.wake.trial.results.clear();
        true
    }

    /// A setting of voice changed: the waiting starts again with it, and what failed is tried again.
    pub(super) fn wake_settings_changed(&mut self) {
        self.talk.wake.failed = None;
        self.talk.wake.restart = true;
    }

    fn start_wake_trial(&mut self, ctx: &egui::Context) {
        #[cfg(feature = "voice")]
        {
            // the waiting gives its microphone to the try
            let rec = match self.take_standby_recording() {
                Some(rec) => Ok(rec),
                None => capture::start(self.talk.settings.microphone.as_deref()),
            };
            match rec {
                Ok(rec) => {
                    let _ = rec.take();
                    self.talk.wake.trial.recording = Some((rec, Instant::now()));
                    ctx.request_repaint();
                }
                Err(e) => self
                    .talk
                    .wake
                    .trial
                    .results
                    .push(Err(format!("The microphone does not work: {}", e.detail()))),
            }
        }
    }

    /// Try it: the recording ends after a few seconds and is scored on a thread, by a spotter of its own.
    #[cfg(feature = "voice")]
    fn poll_wake_trial(&mut self, ctx: &egui::Context) {
        let trial = &mut self.talk.wake.trial;
        if let Some(rx) = &trial.scoring {
            if let Ok(score) = rx.try_recv() {
                trial.scoring = None;
                trial.results.push(score);
                let over = trial.results.len().saturating_sub(3);
                trial.results.drain(..over);
            }
            return;
        }
        let Some((rec, since)) = &trial.recording else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(100));
        if since.elapsed() < TRY_FOR {
            return;
        }
        let samples = rec.take();
        trial.recording = None;
        let Some(dir) = self.talk.wake.model.clone().or_else(wake_model_dir) else {
            return;
        };
        let lines = match self.wake_keywords(&dir) {
            Ok(lines) => lines,
            Err(why) => {
                self.talk.wake.trial.results.push(Err(why));
                return;
            }
        };
        let Some(program) = voices::program() else {
            self.talk.wake.trial.results.push(Err(
                "QuickAI's voice program is not on this computer.".into(),
            ));
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let score = Spotter::start(&program, &dir).and_then(|mut s| {
                s.set_keywords(&lines)?;
                s.score(&samples)
            });
            let _ = tx.send(score);
            wake.request_repaint();
        });
        self.talk.wake.trial.scoring = Some(rx);
    }

    #[cfg(not(feature = "voice"))]
    fn poll_wake_trial(&mut self, _ctx: &egui::Context) {}

    /// Try it's tries: how close each came to waking it, against the line where it wakes now.
    fn show_wake_trial(&self, ui: &mut egui::Ui) {
        let p = theme::palette();
        let trial = &self.talk.wake.trial;
        let word = &self.talk.settings.wake.word;
        #[cfg(feature = "voice")]
        if trial.recording.is_some() {
            ui.label(egui::RichText::new(format!("Say “{word}” now…")).color(p.text));
            return;
        }
        if trial.scoring.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(theme::muted("Listening to it…").small());
            });
            return;
        }
        if trial.results.is_empty() {
            return;
        }
        let line = wake_word::threshold(self.talk.settings.wake.sensitivity, false);
        let mut missed = false;
        for (k, result) in trial.results.iter().enumerate() {
            ui.horizontal(|ui| {
                match result {
                    Ok(score) => {
                        let woke = *score >= line - 1e-3;
                        missed |= !woke;
                        // a bar of how close it came, with the line where it wakes
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(120.0, 10.0), egui::Sense::hover());
                        let painter = ui.painter();
                        painter.rect_filled(rect, 3.0, p.line);
                        // a lower threshold wakes more easily: how close is shown as 1 - threshold
                        let part = |t: f32| ((0.95 - t) / 0.9).clamp(0.0, 1.0);
                        let reached = if *score > 0.0 {
                            1.0 - part(*score)
                        } else {
                            0.0
                        };
                        let mut fill = rect;
                        fill.set_width(rect.width() * reached.max(0.02));
                        painter.rect_filled(fill, 3.0, if woke { p.ok } else { p.muted });
                        let x = rect.left() + rect.width() * (1.0 - part(line));
                        painter.vline(
                            x,
                            rect.y_range().expand(3.0),
                            egui::Stroke::new(2.0, p.text),
                        );
                        ui.label(
                            theme::muted(format!(
                                "{} · {}",
                                k + 1,
                                if woke { "woke" } else { "missed" }
                            ))
                            .small(),
                        );
                    }
                    Err(why) => {
                        ui.label(egui::RichText::new(why).small().color(p.warn));
                    }
                }
            });
        }
        if missed {
            ui.label(
                theme::muted("It missed: moving Wakes towards Easily would help, or say it a little more clearly.")
                    .small(),
            );
        }
    }
}

/// The wake word's model is not all here (looked for now: Settings only).
fn wake_program_current() -> bool {
    #[cfg(feature = "voice")]
    {
        voices::program_current()
    }
    #[cfg(not(feature = "voice"))]
    {
        true
    }
}

fn standby_model_missing() -> bool {
    wake_model_dir().is_none()
}

fn wake_model_dir() -> Option<PathBuf> {
    #[cfg(feature = "voice")]
    {
        standby::model_dir()
    }
    #[cfg(not(feature = "voice"))]
    {
        None
    }
}

/// A ring round `centre`, `part` of the way round from the top, clockwise.
fn ring(
    painter: &egui::Painter,
    centre: egui::Pos2,
    radius: f32,
    part: f32,
    colour: egui::Color32,
) {
    let part = part.clamp(0.0, 1.0);
    let steps = 40;
    let points: Vec<egui::Pos2> = (0..=steps)
        .map(|k| {
            let angle = -std::f32::consts::FRAC_PI_2
                + part * std::f32::consts::TAU * k as f32 / steps as f32;
            centre + egui::vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::line(points, egui::Stroke::new(2.0, colour)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::chat::Turn;

    /// A window of its own, with voice and the wake word on and its tones off (a test plays nothing).
    fn quiet_app(name: &str) -> App {
        let dir = crate::testkit::scratch(name);
        let mut app = App::build_in(
            crate::settings::Settings::default(),
            crate::config::build_registry(&crate::config::ConfigDirs::default()),
            16 * 1024 * 1024 * 1024,
            Vec::new(),
            Some(dir.join("settings.json")),
            Some(dir.join("data").display().to_string()),
        );
        app.talk.settings.wake.enabled = true;
        app.talk.settings.wake.tones = false;
        app
    }

    /// A conversation the wake word started, at `phase`; the word was just heard when `check_wake`.
    fn woken(app: &mut App, phase: Phase, check_wake: bool) {
        app.talk.hands_free = Some(HandsFree {
            woken: true,
            check_wake,
            ..HandsFree::new(phase)
        });
    }

    fn ended(app: &App) -> Option<String> {
        app.talk.wake.ended.as_ref().map(|(_, why)| why.clone())
    }

    /// C231: what was written down after a wake must begin with the word: the word is taken off, and what does not
    /// begin with it ends the conversation at once, as not meant for QuickAI, and is not sent.
    #[test]
    fn p3_i82_the_word_is_taken_off_and_a_wake_by_mistake_ends_at_once() {
        let mut app = quiet_app("wake-heard");
        let ctx = egui::Context::default();
        woken(&mut app, Phase::Writing, true);
        assert_eq!(
            app.wake_heard("Sebastian, what time is it?".into(), &ctx)
                .as_deref(),
            Some("what time is it?")
        );
        assert!(
            !app.talk.hands_free.as_ref().unwrap().check_wake,
            "the word is checked once"
        );
        // after an answer, what is said needs no word
        assert_eq!(
            app.wake_heard("And tomorrow?".into(), &ctx).as_deref(),
            Some("And tomorrow?")
        );
        woken(&mut app, Phase::Writing, true);
        assert_eq!(
            app.wake_heard("Okay, so where are the keys?".into(), &ctx),
            None
        );
        assert!(app.talk.hands_free.is_none());
        assert_eq!(ended(&app).as_deref(), Some("it was not for QuickAI"));
        assert!(app.chat.turns.is_empty(), "nothing was sent");
        // hands-free the person started is not touched
        app.talk.hands_free = Some(HandsFree::new(Phase::Writing));
        assert_eq!(
            app.wake_heard("Okay, so where are the keys?".into(), &ctx)
                .as_deref(),
            Some("Okay, so where are the keys?")
        );
    }

    /// C231: the word alone listens for the question; a short closing ends the conversation, with what was said; noise
    /// after an answer ends it as nothing more said.
    #[test]
    fn the_word_alone_listens_and_closing_words_or_noise_end_it() {
        let mut app = quiet_app("wake-closing");
        let ctx = egui::Context::default();
        woken(&mut app, Phase::Writing, true);
        assert_eq!(app.wake_heard("Sebastian.".into(), &ctx), None);
        let hf = app.talk.hands_free.as_ref().expect("it goes on");
        assert_eq!(hf.phase, Phase::Listening);
        assert!(!hf.check_wake);
        assert!(hf
            .follow_up
            .is_some_and(|(_, within)| within >= AFTER_THE_WORD));
        assert_eq!(app.wake_heard("Thanks, Sebastian.".into(), &ctx), None);
        assert!(app.talk.hands_free.is_none());
        assert_eq!(ended(&app).as_deref(), Some("you said “Thanks, Sebastian”"));
        // "Sebastian, thanks" closes it too
        woken(&mut app, Phase::Writing, true);
        assert_eq!(app.wake_heard("Sebastian, that's all.".into(), &ctx), None);
        assert_eq!(ended(&app).as_deref(), Some("you said “that's all”"));
        // noise, as whisper writes it
        woken(&mut app, Phase::Writing, false);
        assert_eq!(app.wake_heard("Thanks for watching!".into(), &ctx), None);
        assert_eq!(ended(&app).as_deref(), Some("nothing more was said"));
        // with closing words off, "thanks" is sent
        app.talk.settings.wake.end_on_words = false;
        woken(&mut app, Phase::Writing, false);
        assert_eq!(
            app.wake_heard("Thanks.".into(), &ctx).as_deref(),
            Some("Thanks.")
        );
    }

    /// C231: after an answer it listens for more (twice as long after a question); the model's end mark ends the
    /// conversation and never stays in the chat; a failed answer ends it with why.
    #[test]
    fn after_an_answer_it_listens_for_more_or_ends() {
        let mut app = quiet_app("wake-answer");
        let ctx = egui::Context::default();
        let base = Duration::from_secs(u64::from(app.talk.settings.wake.follow_up_s));
        let answered = |app: &mut App, answer: &str| {
            app.chat.turns = vec![
                Turn::said(true, "What time is it?"),
                Turn::said(false, answer),
            ];
            woken(app, Phase::Answering, false);
            app.talk.hands_free.as_mut().unwrap().after = Some(0);
            app.after_spoken_answer(None, &ctx);
        };
        answered(&mut app, "It is ten o'clock.");
        let hf = app.talk.hands_free.as_ref().expect("it listens for more");
        assert_eq!(hf.phase, Phase::Listening);
        assert_eq!(hf.follow_up.map(|(_, within)| within), Some(base));
        answered(&mut app, "Shall I set a timer?");
        let hf = app.talk.hands_free.as_ref().unwrap();
        assert_eq!(hf.follow_up.map(|(_, within)| within), Some(base * 2));
        // the model closed it
        answered(&mut app, "You are welcome. Goodbye! [[end]]");
        assert!(app.talk.hands_free.is_none());
        assert_eq!(ended(&app).as_deref(), Some("the model closed it"));
        assert_eq!(app.chat.turns[1].text, "You are welcome. Goodbye!");
        // when the model may not end it, the mark is still taken out, and it listens for more
        app.talk.settings.wake.model_ends = false;
        answered(&mut app, "Goodbye! [[end]]");
        assert!(app.talk.hands_free.is_some());
        assert_eq!(app.chat.turns[1].text, "Goodbye!");
        // the answer failed
        woken(&mut app, Phase::Waiting, false);
        app.after_spoken_answer(Some("the engine stopped".into()), &ctx);
        assert!(app.talk.hands_free.is_none());
        assert_eq!(ended(&app).as_deref(), Some("the engine stopped"));
    }

    /// C231: the time to say more runs out: it ends when nothing was said (after an answer, or after the word), and
    /// what was being said is written down; Back to chat ends a conversation the word started with a note, and
    /// hands-free the person started without one.
    #[test]
    fn silence_and_back_to_chat_end_it() {
        let mut app = quiet_app("wake-quiet");
        let ctx = egui::Context::default();
        woken(&mut app, Phase::Listening, false);
        app.follow_up_over(&ctx);
        assert!(app.talk.hands_free.is_none());
        assert_eq!(ended(&app).as_deref(), Some("nothing more was said"));
        // the word, and nothing after it
        woken(&mut app, Phase::Listening, true);
        app.follow_up_over(&ctx);
        assert!(app.talk.hands_free.is_none());
        assert_eq!(ended(&app).as_deref(), Some("nothing more was said"));
        // the question had begun
        woken(&mut app, Phase::Listening, true);
        app.talk.hands_free.as_mut().unwrap().spoke = true;
        app.follow_up_over(&ctx);
        assert!(
            app.talk.hands_free.is_some(),
            "what was said is written down first"
        );
        woken(&mut app, Phase::Answering, false);
        app.leave_hands_free(&ctx);
        assert!(app.talk.hands_free.is_none());
        assert_eq!(ended(&app).as_deref(), Some("you ended it"));
        app.talk.wake.ended = None;
        app.talk.hands_free = Some(HandsFree::new(Phase::Listening));
        app.leave_hands_free(&ctx);
        assert!(app.talk.hands_free.is_none());
        assert_eq!(ended(&app), None);
    }

    /// C231: the request asks for spoken answers (and the end mark, when the model may end it) only while a
    /// conversation the word started runs, after the person's own instructions.
    #[test]
    fn a_spoken_conversation_asks_for_spoken_answers() {
        let mut app = quiet_app("wake-note");
        let instructions = |app: &App| app.reply_options().instructions.unwrap_or_default();
        assert!(!instructions(&app).contains("spoken"));
        app.chat.instructions = "Answer in French.".into();
        woken(&mut app, Phase::Waiting, false);
        let said = instructions(&app);
        assert!(said.starts_with("Answer in French."), "{said}");
        assert!(
            said.contains("read aloud") && said.contains(conversation::END_MARK),
            "{said}"
        );
        app.talk.settings.wake.model_ends = false;
        assert!(!instructions(&app).contains(conversation::END_MARK));
        app.talk.hands_free = Some(HandsFree::new(Phase::Waiting));
        assert_eq!(instructions(&app), "Answer in French.");
    }

    /// C231: woken, the recording that heard the word goes on into the conversation, with what was said from shortly
    /// before the word's end; woken during an answer, the answer stops and only what came after the word is kept.
    #[cfg(feature = "voice")]
    #[test]
    fn the_recording_that_heard_the_word_listens_on() {
        let mut app = quiet_app("wake-woke");
        let ctx = egui::Context::default();
        let rate = crate::voice::RATE as usize;
        // four seconds of sound, the word ending at 3 s
        let samples: Vec<f32> = (0..rate * 4)
            .map(|i| if i < rate { 0.0 } else { 0.4 })
            .collect();
        app.active_tab = super::super::Tab::Main;
        app.woke(
            capture::Recording::of_samples(Vec::new()),
            samples.clone(),
            rate * 3,
            &ctx,
        );
        let hf = app.talk.hands_free.as_ref().expect("a conversation began");
        assert!(hf.woken && hf.check_wake && hf.phase == Phase::Listening);
        assert!(
            app.active_tab == super::super::Tab::Chat,
            "the chat is shown"
        );
        let l = app
            .talk
            .listening
            .as_ref()
            .expect("it listens on the same recording");
        assert_eq!(l.purpose, Purpose::HandsFree);
        let kept = rate * 3 - (BEFORE_THE_WORD_END * rate as f32) as usize;
        assert!(l.samples.len() >= rate * 4 - kept, "{}", l.samples.len());
        assert!(l.voiced);
        // the word during an answer
        app.talk.listening = None;
        app.chat.turns = vec![
            Turn::said(true, "Tell me a story"),
            Turn::said(false, "Once upon a time"),
        ];
        woken(&mut app, Phase::Answering, false);
        app.talk.hands_free.as_mut().unwrap().after = Some(0);
        app.woke(
            capture::Recording::of_samples(Vec::new()),
            samples,
            rate * 3,
            &ctx,
        );
        let hf = app.talk.hands_free.as_ref().unwrap();
        assert!(!hf.check_wake && hf.phase == Phase::Listening);
        assert_eq!(hf.read_turn, Some(1), "the answer is not read again");
        // the question came right after the word: no clock, it is listened to until it ends
        assert!(hf.spoke && hf.follow_up.is_none());
        let l = app.talk.listening.as_ref().unwrap();
        assert!(
            l.samples.len() < rate + rate / 2,
            "only what came after the word: {}",
            l.samples.len()
        );
        // the word alone during an answer: the question is waited for as long as at the start
        app.talk.listening = None;
        woken(&mut app, Phase::Answering, false);
        let mut alone = sound(0.6, false);
        alone.extend(sound(0.7, true));
        alone.extend(sound(0.5, false));
        app.woke(
            capture::Recording::of_samples(Vec::new()),
            alone,
            rate * 13 / 10,
            &ctx,
        );
        let hf = app.talk.hands_free.as_ref().unwrap();
        assert!(!hf.spoke);
        assert_eq!(
            hf.follow_up.map(|(_, within)| within),
            Some(app.after_the_word())
        );
    }

    /// `secs` of silence, or of a voice as loud as talking.
    fn sound(secs: f32, loud: bool) -> Vec<f32> {
        let n = (crate::voice::RATE as f32 * secs) as usize;
        (0..n)
            .map(|i| {
                if loud {
                    0.2 * (i as f32 * 0.07).sin()
                } else {
                    0.0
                }
            })
            .collect()
    }

    /// C231 (the person's report, 2026-12-05: "it pops up and quickly disconnects"): after the word said alone, the
    /// pause before the question does not end what is said (the word is not taken as the question), the question is
    /// waited for at least 10 s, and it is listened to on the same recording until it ends.
    #[cfg(feature = "voice")]
    #[test]
    fn p3_i83_after_the_word_alone_the_question_is_waited_for() {
        let mut app = quiet_app("wake-pause");
        let ctx = egui::Context::default();
        let rate = crate::voice::RATE as usize;
        // "Sebastian." in a quiet room, told 0.4 s after its end
        let mut heard = sound(0.6, false);
        heard.extend(sound(0.7, true));
        heard.extend(sound(0.5, false));
        // then a pause of 1.6 s (longer than the pause that ends what is said), the question, and quiet
        let mut then = sound(1.6, false);
        then.extend(sound(1.0, true));
        then.extend(sound(3.0, false));
        app.woke(
            capture::Recording::of_samples(then),
            heard,
            rate * 13 / 10,
            &ctx,
        );
        let hf = app.talk.hands_free.as_ref().expect("a conversation began");
        assert!(hf.check_wake && !hf.spoke);
        assert!(
            hf.greeting.is_none(),
            "nothing reads aloud in a test: the tone"
        );
        let within = hf.follow_up.map(|(_, w)| w).unwrap();
        assert!(within >= Duration::from_secs(10), "{within:?}");
        std::thread::sleep(Duration::from_millis(1400));
        app.poll_listening(&ctx);
        assert!(
            app.talk.listening.is_some(),
            "the pause after the word does not end it"
        );
        assert!(!app.talk.hands_free.as_ref().unwrap().spoke);
        std::thread::sleep(Duration::from_millis(900));
        app.poll_listening(&ctx);
        assert!(
            app.talk.hands_free.as_ref().unwrap().spoke,
            "the question began"
        );
        let before = app.talk.listening.as_ref().unwrap().samples.len();
        assert!(
            before > rate * 3,
            "the word and the question are one recording: {before}"
        );
        std::thread::sleep(Duration::from_millis(2000));
        app.poll_listening(&ctx);
        assert!(
            app.talk.listening.is_none(),
            "the question ended: it is written down"
        );
        // the same said in one breath: the question has begun when the word is heard, and nothing answers the word
        let mut breath = sound(0.6, false);
        breath.extend(sound(1.6, true));
        app.talk.hands_free = None;
        app.woke(
            capture::Recording::of_samples(Vec::new()),
            breath,
            rate * 13 / 10,
            &ctx,
        );
        assert!(app.talk.hands_free.as_ref().unwrap().spoke);
    }

    /// C231: while the greeting is said, what the microphone hears is its voice and is not kept; once it is over (and
    /// its echo), the time to ask begins. The word said again while it listens for more is answered and taken off.
    #[cfg(feature = "voice")]
    #[test]
    fn the_greeting_is_not_heard_and_the_word_again_is_answered() {
        let mut app = quiet_app("wake-greeting");
        let ctx = egui::Context::default();
        woken(&mut app, Phase::Listening, true);
        app.talk.hands_free.as_mut().unwrap().greeting = Some(Greeting {
            utterance: 7,
            since: Instant::now(),
            until: None,
        });
        app.talk.listening = Some(super::super::talk::Listening {
            rec: capture::Recording::of_samples(sound(1.0, true)),
            purpose: Purpose::HandsFree,
            started: Instant::now(),
            samples: Vec::new(),
            vad: Vad::new(1200),
            voiced: true,
            levels: Default::default(),
        });
        std::thread::sleep(Duration::from_millis(300));
        app.poll_listening(&ctx);
        assert!(app.talk.listening.as_ref().unwrap().samples.is_empty());
        app.greeting_said(8, None);
        assert!(
            app.talk
                .hands_free
                .as_ref()
                .unwrap()
                .greeting
                .unwrap()
                .until
                .is_none(),
            "another utterance"
        );
        app.greeting_said(7, None);
        std::thread::sleep(Duration::from_millis(350));
        app.poll_listening(&ctx);
        let hf = app.talk.hands_free.as_ref().unwrap();
        assert!(hf.greeting.is_none());
        assert_eq!(
            hf.follow_up.map(|(_, within)| within),
            Some(app.after_the_word())
        );
        // the word again, while it listens for more after an answer
        app.talk.listening = None;
        woken(&mut app, Phase::Writing, false);
        assert_eq!(app.wake_heard("Sebastian.".into(), &ctx), None);
        let hf = app.talk.hands_free.as_ref().expect("it goes on");
        assert_eq!(
            hf.follow_up.map(|(_, within)| within),
            Some(app.after_the_word())
        );
        assert_eq!(ended(&app), None);
        woken(&mut app, Phase::Writing, false);
        assert_eq!(
            app.wake_heard("Hey Sebastian, and tomorrow?".into(), &ctx)
                .as_deref(),
            Some("and tomorrow?")
        );
    }

    /// C231: it waits only when it may: voice and the wake word on, not paused, nothing failed, its model here, the
    /// microphone not in use, and a model running to answer.
    #[cfg(feature = "voice")]
    #[test]
    fn it_waits_only_when_it_may() {
        let mut app = quiet_app("wake-wanted");
        app.talk.settings.enabled = true;
        app.talk.wake.model = Some(std::path::PathBuf::from("/nowhere"));
        // no model runs here
        assert_eq!(app.wake_wanted(), None);
        assert!(!app.chat_ready_for_wake());
        app.talk.wake.paused = true;
        assert_eq!(app.wake_wanted(), None);
    }

    #[test]
    fn the_tones_are_short_quiet_and_soft_at_the_edges() {
        for rising in [true, false] {
            let t = tone(rising);
            let secs = t.len() as f32 / crate::voice::RATE as f32;
            assert!((0.15..0.25).contains(&secs), "{secs}");
            assert!(t.iter().all(|s| s.abs() <= 0.16));
            assert!(t[0].abs() < 0.01 && t[t.len() - 1].abs() < 0.02);
        }
    }
}
