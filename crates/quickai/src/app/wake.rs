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
//! - Known by the sound of the person's own voice (C237), the word is sure when very like their recordings, and goes on as
//!   above; merely like them, it is checked quietly first (`wake_check`), since words that sound alike come near too.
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

use super::icons::{self, Icon};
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
    standby::{self, By, Outcome, Parts, Sound, Spotter, Standby},
    vad::{Heard, Vad},
    wake_learn,
    wake_sound::Matcher,
    wake_try,
};

/// How long it waits for the question after the word alone ("Sebastian." and a pause), at least: from the greeting's
/// end (or the tone's), the clock stopped while the person talks. Shorter than the time to say more after an answer
/// (the person who said the word has the question ready; after a long answer they may think): half of that, when the
/// person chose a long one.
const AFTER_THE_WORD: Duration = Duration::from_secs(6);
/// What is listened to for the question begins this long after the word's end as the spotter tells it (it is known to
/// a tenth of a second or two): the word's own end does not count as the question.
pub(super) const WORD_GUARD: f32 = 0.2;
/// How much of what came before the word's end is kept for the speech model: the word, and not what was said before it.
pub(super) const BEFORE_THE_WORD_END: f32 = 2.0;
/// While an answer is read aloud (and its echo is not taken out), the person's voice must come this much nearer to wake
/// it (C237), as the spotter's threshold is raised then.
#[cfg(feature = "voice")]
const STRICTER_BY_SOUND: f32 = 0.04;
/// How long the note that a conversation ended stays in the chip.
const ENDED_SHOWN: Duration = Duration::from_secs(8);
/// How long the note that it woke by mistake stays: it was waiting for the word again all along.
const MISTAKE_SHOWN: Duration = Duration::from_secs(4);
/// The strip at the top of the chat that the chip takes (the conversation begins under it).
pub(super) const CHIP_STRIP: f32 = 34.0;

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
    pub(super) ended: Option<(Instant, String, Duration)>,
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
    pub(super) model: Option<PathBuf>,
    looked: Option<Instant>,
    /// The word's pieces of the model's vocabulary, from its `bpe.model`.
    tokenizer: Option<wake_word::Tokenizer>,
    /// The spotter being started on a thread (it loads its model).
    #[cfg(feature = "voice")]
    starting: Option<Receiver<Result<Spotter, String>>>,
    /// The tone being played.
    #[cfg(feature = "voice")]
    pub(super) tone: Option<capture::Playback>,
    /// The word as it is typed in Settings › Voice, until it is taken, and why it was not.
    pub(super) typed: Option<String>,
    word_note: Option<String>,
    pub(super) trial: WakeTrial,
    /// What was learnt of how the person says the word (C234), read once a word: the word, and what (if anything).
    #[cfg(feature = "voice")]
    pub(super) learnt: Option<(String, Option<wake_learn::Learnt>)>,
    /// The word known by the sound of the person's voice (C237), learnt from their recordings when they change.
    #[cfg(feature = "voice")]
    pub(super) own: super::wake_voice::OwnVoiceState,
    /// A wake that was not sure, being checked by the speech model before anything shows (C237).
    #[cfg(feature = "voice")]
    pub(super) check: Option<super::wake_check::Check>,
    /// What the speech model wrote of the last check it did not confirm, and when (C237): the word said again soon
    /// after and written the same way was the word. In memory only, and only until the next check.
    #[cfg(feature = "voice")]
    pub(super) rejected: Option<(Instant, String)>,
    /// The ways the speech model wrote the word that saying it again confirmed (C237), each with its word: the check
    /// accepts them until QuickAI closes. They are never stored.
    #[cfg(feature = "voice")]
    pub(super) said_again: Vec<(String, String)>,
    /// The microphone waiting goes on with (a check gave it back, or the spotter was still starting).
    #[cfg(feature = "voice")]
    pub(super) spare: Option<capture::Recording>,
}

/// Settings › Voice › Try it (C233): the word said as often as one likes in one recording, heard as it comes; then
/// played back and marked where the word was said.
#[derive(Default)]
pub(super) struct WakeTrial {
    #[cfg(feature = "voice")]
    live: Option<wake_try::Listening>,
    #[cfg(feature = "voice")]
    done: Option<TryShown>,
    /// Why the last try could not be made.
    note: Option<String>,
    /// Your voice (C234): the word held and said, and what is learnt from it.
    #[cfg(feature = "voice")]
    pub(super) teach: super::wake_voice::Teach,
}

/// A whole try, as Settings shows it.
#[cfg(feature = "voice")]
struct TryShown {
    t: wake_try::Try,
    levels: Vec<f32>,
    /// Where it is kept (none when it could not be).
    folder: Option<PathBuf>,
    /// The threshold it was heard at.
    threshold: f32,
    marks: Vec<wake_try::Mark>,
    playing: Option<(capture::Playback, Instant)>,
    /// Where a drag across the strip began, in seconds.
    drag: Option<f64>,
    /// The marks as they are were kept as recordings of the person's voice (C234): not again until they change.
    marks_kept: bool,
    /// The marks being scored: the spotter back (to be kept), and each mark's score.
    #[allow(clippy::type_complexity)]
    scoring: Option<Receiver<(Option<Spotter>, Vec<(usize, Result<f32, String>)>)>>,
}

impl WakeTrial {
    /// Recording, playing back or scoring: the waiting is paused (played back, the word would wake it).
    fn busy(&self) -> bool {
        #[cfg(feature = "voice")]
        {
            self.live.is_some()
                || self.teach.busy()
                || self
                    .done
                    .as_ref()
                    .is_some_and(|d| d.playing.is_some() || d.scoring.is_some())
        }
        #[cfg(not(feature = "voice"))]
        false
    }

    /// Recording (or opening the microphone, or hearing the last of it).
    pub(super) fn recording(&self) -> bool {
        #[cfg(feature = "voice")]
        {
            self.live.is_some()
        }
        #[cfg(not(feature = "voice"))]
        false
    }

    /// Forgets the try shown (the word changed: what was heard and marked was for another).
    fn forget(&mut self) {
        #[cfg(feature = "voice")]
        {
            self.done = None;
            self.teach.forget();
        }
        self.note = None;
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

    /// It waits for the word now (a wake being checked is still waiting, as far as anything shows).
    pub(super) fn wake_waiting(&self) -> bool {
        #[cfg(feature = "voice")]
        {
            self.talk.standby.is_some() || self.checking()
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
            self.forget_rejected();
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
            // a wake being checked holds the microphone until the speech model has said (C237)
            if self.checking() {
                if wanted.is_none() {
                    self.stop_standby();
                } else {
                    self.poll_check(ctx);
                }
                return;
            }
            let restart = std::mem::take(&mut self.talk.wake.restart);
            // the person's voice was learnt again (their recordings changed): waiting goes on with it
            let new_voice = std::mem::take(&mut self.talk.wake.own.fresh);
            match (self.talk.standby.is_some(), wanted) {
                (true, None) => self.stop_standby(),
                (true, Some(strict)) if restart || new_voice || strict != self.talk.wake.strict => {
                    let rec = self.take_standby_recording();
                    self.start_standby(if restart { None } else { rec }, strict, ctx);
                }
                (false, Some(strict)) => {
                    let rec = self.talk.wake.spare.take();
                    self.start_standby(rec, strict, ctx);
                }
                (false, None) => self.talk.wake.spare = None,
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

    /// The keyword lines for the word chosen: from the model's vocabulary, and the ways the person was heard saying it
    /// (C234) when those are listened for.
    fn wake_keywords(&mut self, dir: &std::path::Path) -> Result<String, String> {
        let stock = self.stock_keywords(dir)?;
        #[cfg(feature = "voice")]
        return Ok(stock + &self.learnt_keywords());
        #[cfg(not(feature = "voice"))]
        Ok(stock)
    }

    /// The keyword line for the word chosen, from the model's vocabulary alone.
    pub(super) fn stock_keywords(&mut self, dir: &std::path::Path) -> Result<String, String> {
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
            // the microphone given waits with it
            self.talk.wake.spare = rec;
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
        let sensitivity = self.talk.settings.wake.sensitivity;
        let threshold = wake_word::threshold(sensitivity, strict);
        // the person's own voice, when it is known (C237): a matcher of its own for each waiting
        let sound = self.talk.wake.own.voice().map(|v| Sound {
            threshold: v.threshold_at(sensitivity) - if strict { STRICTER_BY_SOUND } else { 0.0 },
            matcher: Matcher::new(v.clone()),
        });
        let wake = ctx.clone();
        self.talk.standby = Some(Standby::start(rec, spotter, threshold, sound, move || {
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

    /// Stops waiting (and a wake being checked, C237) and gives its microphone, still recording, for something else to
    /// use.
    #[cfg(feature = "voice")]
    pub(super) fn take_standby_recording(&mut self) -> Option<capture::Recording> {
        let rec = if let Some(standby) = self.talk.standby.take() {
            let Parts { rec, spotter, .. } = standby.stop()?;
            self.talk.spotter = Some(spotter);
            Some(rec)
        } else if self.checking() {
            self.take_check_microphone()
        } else {
            self.talk.wake.spare.take()
        };
        if let Some(rec) = &rec {
            let _ = rec.take();
        }
        rec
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
            Outcome::Woke {
                samples,
                word_end,
                by,
                sure,
            } => {
                self.talk.spotter = Some(spotter);
                if sure {
                    self.woke(rec, samples, word_end, by, ctx);
                } else {
                    // a sound merely like the person's recordings: nothing shows until it is checked (C237)
                    self.begin_check(rec, samples, word_end, ctx);
                }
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
        (Duration::from_secs(u64::from(self.talk.settings.wake.follow_up_s)) / 2)
            .max(AFTER_THE_WORD)
    }

    /// The word was heard in `samples` (ending at `word_end`), surely (`by` the model, or a sound very like the person's
    /// recordings): a conversation begins, or the answer being given stops, and what is said next is listened to on the
    /// same recording. The question is waited for from after the word: a pause after it ("Sebastian." then the
    /// question) does not end what was said, and nothing said is lost.
    #[cfg(feature = "voice")]
    fn woke(
        &mut self,
        rec: capture::Recording,
        samples: Vec<f32>,
        word_end: usize,
        by: By,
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
                by_sound: matches!(by, By::Sound(_)),
                ..HandsFree::new(Phase::Listening)
            });
            let from = word_end.saturating_sub((BEFORE_THE_WORD_END * rate) as usize);
            samples[from.min(samples.len())..].to_vec()
        };
        if let Some(hf) = &mut self.talk.hands_free {
            hf.spoke = asking;
        }
        self.push_log(match by {
            By::Model => format!("[voice] Heard “{word}”."),
            By::Sound(_) => format!("[voice] Heard “{word}” by the sound of your voice."),
        });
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
        self.prepare_to_write(ctx);
        ctx.request_repaint();
    }

    /// Says the greeting (Settings › Voice), when it is on and something reads aloud here: what it is saying, or
    /// `None` (the tone is played instead).
    pub(super) fn say_greeting(&mut self, ctx: &egui::Context) -> Option<Greeting> {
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
            began: None,
            longest: super::talk::longest_greeting(&text),
            until: None,
        })
    }

    /// The voice began to say a sentence of `utterance`: when it is the greeting, how long it is still heard is counted
    /// from now (what came before was the voice being loaded, or its sentences before this one).
    pub(super) fn greeting_began(&mut self, utterance: u64) {
        if let Some(g) = self
            .talk
            .hands_free
            .as_mut()
            .and_then(|hf| hf.greeting.as_mut())
            .filter(|g| g.utterance == utterance)
        {
            g.began = Some(Instant::now());
        }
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

    pub(super) fn play_tone(&mut self, rising: bool) {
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
        let after_the_word = self.after_the_word();
        // the word, or a way the person's recordings of it were written (C237)
        #[cfg(feature = "voice")]
        let spellings = self.learnt_written();
        #[cfg(not(feature = "voice"))]
        let spellings: Vec<String> = Vec::new();
        let Some(hf) = &mut self.talk.hands_free else {
            return Some(text);
        };
        let mut text = text;
        if std::mem::take(&mut hf.check_wake) {
            let rest = match wake_word::after_wake_word_or(&text, &word, &spellings) {
                Some(rest) => rest,
                // woken by a sound very like the person's own recordings: it was the word, however it was written
                None if hf.by_sound => text.trim().to_string(),
                None => {
                    self.push_log(format!(
                        "[voice] “{}” did not begin with “{word}”.",
                        text.trim()
                    ));
                    self.end_conversation(Ended::NotMeant, ctx);
                    return None;
                }
            };
            text = rest;
            // the word alone: it listens for the question
            if conversation::made_up(&text) {
                hf.note = None;
                hf.follow_up = Some((Instant::now(), after_the_word));
                self.listen_again_woken(ctx);
                return None;
            }
        } else if let Some(rest) = wake_word::after_wake_word_or(&text, &word, &spellings) {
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
        // woken by mistake: it waits for the word again at once, and says so only briefly
        let shown = if why == Ended::NotMeant {
            MISTAKE_SHOWN
        } else {
            ENDED_SHOWN
        };
        self.play_tone(false);
        self.talk.wake.ended = Some((Instant::now(), words.clone(), shown));
        self.push_log(format!("[voice] The conversation ended: {words}."));
        ctx.request_repaint();
        ctx.request_repaint_after(shown);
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
            .filter(|(at, _, shown)| at.elapsed() < *shown)
            .map(|(at, why, shown)| {
                // drawn again when the note is over (nothing else may draw the window then)
                ctx.request_repaint_after(
                    shown.saturating_sub(at.elapsed()) + Duration::from_millis(50),
                );
                why.clone()
            });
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
            let mut trial = TrialAsk::Nothing;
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
                        trial = self.wake_trial_buttons(ui);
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
            match trial {
                TrialAsk::Start => self.start_wake_trial(ctx),
                TrialAsk::Stop => self.stop_wake_trial(),
                TrialAsk::Play => self.play_wake_trial(ctx),
                TrialAsk::Nothing => {}
            }
            changed |= self.show_wake_trial(ui, ctx);
            #[cfg(feature = "voice")]
            {
                changed |= self.show_your_voice(ui, ctx);
            }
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
        self.talk.wake.trial.forget();
        true
    }

    /// A setting of voice changed: the waiting starts again with it, and what failed is tried again.
    pub(super) fn wake_settings_changed(&mut self) {
        self.talk.wake.failed = None;
        self.talk.wake.restart = true;
    }

    /// Try it's buttons, beside the word: record (Stop while it does), and play the recording back.
    fn wake_trial_buttons(&mut self, ui: &mut egui::Ui) -> TrialAsk {
        // the row is laid out from the right: the first added is the rightmost, so play, then record, then the label
        // read "Try it  record  play" before the word
        let size = egui::vec2(30.0, 24.0);
        let trial = &self.talk.wake.trial;
        let mut ask = TrialAsk::Nothing;
        #[cfg(feature = "voice")]
        {
            let done = trial.done.as_ref();
            if done.is_some_and(|d| d.playing.is_some()) {
                if icons::icon_button(ui, Icon::Stop, size, true, true)
                    .on_hover_text("Stop playing")
                    .clicked()
                {
                    ask = TrialAsk::Play;
                }
            } else if icons::icon_button(
                ui,
                Icon::Play,
                size,
                done.is_some() && !trial.recording(),
                false,
            )
            .on_hover_text("Play the recording: what the wake word heard")
            .clicked()
            {
                ask = TrialAsk::Play;
            }
        }
        if trial.recording() {
            if icons::icon_button(ui, Icon::Stop, size, true, true)
                .on_hover_text("Stop recording")
                .clicked()
            {
                ask = TrialAsk::Stop;
            }
        } else {
            let can = !trial.busy() && !standby_model_missing();
            if icons::icon_button(ui, Icon::Mic, size, can, false)
                .on_hover_text(
                    "Say the word as often as you like, until you stop. Each time it would wake is marked, and you \
                     can play the recording back.",
                )
                .clicked()
            {
                ask = TrialAsk::Start;
            }
        }
        ui.label(theme::muted("Try it").small());
        ask
    }

    /// Starts a try at once: the waiting gives its microphone and spotter, else both are opened on the try's thread.
    fn start_wake_trial(&mut self, ctx: &egui::Context) {
        #[cfg(feature = "voice")]
        {
            let trial = &mut self.talk.wake.trial;
            trial.note = None;
            trial.done = None;
            let Some(dir) = self.talk.wake.model.clone().or_else(wake_model_dir) else {
                return;
            };
            let keywords = match self.wake_keywords(&dir) {
                Ok(lines) => lines,
                Err(why) => {
                    self.talk.wake.trial.note = Some(why);
                    return;
                }
            };
            let Some(program) = voices::program() else {
                self.talk.wake.trial.note =
                    Some("QuickAI's voice program is not on this computer yet.".into());
                return;
            };
            let rec = self.take_standby_recording();
            let spotter = self.talk.spotter.take();
            let threshold = wake_word::threshold(self.talk.settings.wake.sensitivity, false);
            let sound = self.try_sound();
            let wake = ctx.clone();
            self.talk.wake.trial.live = Some(wake_try::Listening::start(
                rec,
                self.talk.settings.microphone.clone(),
                spotter,
                wake_try::SpotterFrom { program, dir },
                keywords,
                threshold,
                sound,
                move || wake.request_repaint(),
            ));
            ctx.request_repaint();
        }
        #[cfg(not(feature = "voice"))]
        let _ = ctx;
    }

    fn stop_wake_trial(&mut self) {
        #[cfg(feature = "voice")]
        if let Some(live) = &self.talk.wake.trial.live {
            live.stop();
        }
    }

    /// Plays the recording back, or stops it playing.
    fn play_wake_trial(&mut self, ctx: &egui::Context) {
        #[cfg(feature = "voice")]
        if let Some(done) = &mut self.talk.wake.trial.done {
            if done.playing.take().is_none() {
                done.playing = Some((capture::play(done.t.samples.clone()), Instant::now()));
                ctx.request_repaint();
            }
        }
        #[cfg(not(feature = "voice"))]
        let _ = ctx;
    }

    /// Try it, each frame: the try that ended is kept and shown; the playing and the scoring of marks are followed.
    #[cfg(feature = "voice")]
    fn poll_wake_trial(&mut self, ctx: &egui::Context) {
        self.poll_your_voice(ctx);
        let threshold = wake_word::threshold(self.talk.settings.wake.sensitivity, false);
        let word = self.talk.settings.wake.word.clone();
        let trial = &mut self.talk.wake.trial;
        if trial
            .live
            .as_ref()
            .is_some_and(wake_try::Listening::finished)
        {
            if let Some(live) = trial.live.take() {
                let (t, spotter) = live.take();
                if spotter.is_some() {
                    self.talk.spotter = spotter;
                }
                match t {
                    Ok(t) => {
                        let folder =
                            wake_try::save_in(&wake_try::tries_dir(), &t, &word, threshold);
                        if let Err(why) = &folder {
                            self.push_log(format!("[voice] The try was not kept: {why}"));
                        }
                        self.talk.wake.trial.done = Some(TryShown {
                            levels: wake_try::levels_of(&t.samples),
                            t,
                            folder: folder.ok(),
                            threshold,
                            marks: Vec::new(),
                            playing: None,
                            drag: None,
                            marks_kept: false,
                            scoring: None,
                        });
                    }
                    Err(why) => self.talk.wake.trial.note = Some(why),
                }
            }
            return;
        }
        if trial.live.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        let Some(done) = &mut trial.done else {
            return;
        };
        if let Some((playback, _)) = &done.playing {
            ctx.request_repaint_after(Duration::from_millis(30));
            if let Some(result) = playback.finished() {
                done.playing = None;
                if let Err(why) = result {
                    trial.note = Some(format!("It could not be played: {why}"));
                }
            }
        }
        let Some(done) = &mut trial.done else {
            return;
        };
        if let Some(rx) = &done.scoring {
            if let Ok((spotter, scores)) = rx.try_recv() {
                done.scoring = None;
                for (k, score) in scores {
                    if let Some(m) = done.marks.get_mut(k) {
                        m.score = Some(score);
                    }
                }
                if let Some(folder) = &done.folder {
                    let _ =
                        wake_try::write_marks(folder, &done.t, &word, done.threshold, &done.marks);
                }
                if self.talk.spotter.is_none() {
                    self.talk.spotter = spotter;
                }
                self.score_marks(ctx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    #[cfg(not(feature = "voice"))]
    fn poll_wake_trial(&mut self, _ctx: &egui::Context) {}

    /// The words listened for changed (something was learnt or forgotten, or it is no longer listened for): the
    /// waiting starts again with them, and the try's marks are scored again.
    #[cfg(feature = "voice")]
    pub(super) fn wake_keywords_changed(&mut self, ctx: &egui::Context) {
        self.talk.wake.restart = true;
        if let Some(done) = &mut self.talk.wake.trial.done {
            if done.scoring.is_none() {
                for m in &mut done.marks {
                    m.score = None;
                }
            }
        }
        self.score_marks(ctx);
    }

    /// What was said in the try shown that was not the word: its unmarked stretches, when the person marked any.
    #[cfg(feature = "voice")]
    pub(super) fn unmarked_of_try(&self) -> Vec<Vec<f32>> {
        match &self.talk.wake.trial.done {
            Some(done) if !done.marks.is_empty() => done.t.unmarked(&done.marks),
            _ => Vec::new(),
        }
    }

    /// Scores the marks not scored yet, on a thread, with the spotter that is not in use (or one started for it).
    #[cfg(feature = "voice")]
    fn score_marks(&mut self, ctx: &egui::Context) {
        let Some(done) = &self.talk.wake.trial.done else {
            return;
        };
        if done.scoring.is_some() {
            return;
        }
        let todo: Vec<(usize, Vec<f32>)> = done
            .marks
            .iter()
            .enumerate()
            .filter(|(_, m)| m.score.is_none())
            .map(|(k, m)| (k, done.t.stretch(m.from, m.to)))
            .collect();
        if todo.is_empty() {
            return;
        }
        let Some(dir) = self.talk.wake.model.clone().or_else(wake_model_dir) else {
            return;
        };
        let keywords = match self.wake_keywords(&dir) {
            Ok(lines) => lines,
            Err(_) => return,
        };
        let program = voices::program();
        // the waiting's spotter, when it is not waiting with it
        let spotter = if self.talk.standby.is_none() {
            self.talk.spotter.take()
        } else {
            None
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let mut spotter = match spotter {
                Some(s) => Ok(s),
                None => program
                    .ok_or_else(|| "QuickAI's voice program is not on this computer".to_string())
                    .and_then(|p| Spotter::start(&p, &dir)),
            };
            let mut scores = Vec::new();
            for (k, samples) in todo {
                let score = match &mut spotter {
                    Ok(s) => if s.keywords.as_deref() == Some(keywords.as_str()) {
                        Ok(())
                    } else {
                        s.set_keywords(&keywords)
                    }
                    .and_then(|()| s.score(&samples)),
                    Err(why) => Err(why.clone()),
                };
                scores.push((k, score));
            }
            let _ = tx.send((spotter.ok(), scores));
            wake.request_repaint();
        });
        if let Some(done) = &mut self.talk.wake.trial.done {
            done.scoring = Some(rx);
        }
    }

    /// Try it under the word: the recording as it comes and after, where it would have woken, and the marks; true when
    /// a setting changed (Wakes, set from the marks).
    fn show_wake_trial(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let p = theme::palette();
        let word = self.talk.settings.wake.word.clone();
        if let Some(why) = &self.talk.wake.trial.note {
            ui.label(egui::RichText::new(why.as_str()).small().color(p.warn));
        }
        #[cfg(feature = "voice")]
        {
            if let Some(live) = &self.talk.wake.trial.live {
                let view = live.view();
                match view.phase {
                    wake_try::Phase::Opening => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(12.0).color(p.muted));
                            ui.label(theme::muted("Opening the microphone…").small());
                        });
                    }
                    wake_try::Phase::Listening => {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("●").small().color(p.bad));
                            ui.label(
                                egui::RichText::new(format!(
                                    "Listening: say “{word}” as often as you like, then stop."
                                ))
                                .small()
                                .color(p.text),
                            );
                            ui.label(theme::muted(clock(view.seconds)).small());
                        });
                    }
                    wake_try::Phase::Finishing | wake_try::Phase::Done => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(12.0).color(p.muted));
                            ui.label(theme::muted("Hearing the last of it…").small());
                        });
                    }
                }
                let scale = view.seconds.max(8.0);
                // the person's voice (C237): what is sure wakes, what is not is checked once the try is over
                let (woke, unsure) = wakes_of(&view.heard, &view.sounds);
                strip(
                    ui,
                    &view.levels,
                    scale,
                    &woke,
                    &unsure,
                    &[],
                    None,
                    None,
                    false,
                );
                let mut said = if view.phase == wake_try::Phase::Listening && !view.hearing {
                    "The wake word's program is starting; it hears this too.".to_string()
                } else if woke.is_empty() {
                    "Not woken yet.".to_string()
                } else {
                    format!("Woke {} (green).", times(woke.len()))
                };
                if !unsure.is_empty() {
                    said.push_str(&format!(
                        " Heard {} more by the sound of your voice (grey): the speech model checks them once you stop.",
                        times(unsure.len())
                    ));
                }
                ui.label(theme::muted(said).small());
                if let Some(why) = &view.error {
                    ui.label(egui::RichText::new(why.as_str()).small().color(p.warn));
                }
                return false;
            }
            let sensitivity = self.talk.settings.wake.sensitivity;
            let voice_known = self.talk.wake.own.voice().is_some();
            let mut set_to = None;
            let mut delete = false;
            let mut learn_marked = false;
            let mut marks_changed = false;
            let mut add_missed = false;
            let Some(done) = &mut self.talk.wake.trial.done else {
                return false;
            };
            let seconds = done.t.seconds();
            let playhead = done
                .playing
                .as_ref()
                .map(|(_, since)| since.elapsed().as_secs_f64().min(seconds));
            let drag_preview = done.drag;
            let (woke, not_woken) = wakes_of(&done.t.heard, &done.t.sounds);
            let response = strip(
                ui,
                &done.levels,
                seconds,
                &woke,
                &not_woken,
                &done.marks,
                playhead,
                drag_preview,
                true,
            );
            // marking: a drag across the strip marks that stretch; a click marks a second around it, or takes away
            // the mark clicked
            let at = |pos: egui::Pos2| {
                f64::from((pos.x - response.rect.left()) / response.rect.width()).clamp(0.0, 1.0)
                    * seconds
            };
            if response.drag_started() {
                // where it was pressed: the drag is seen only once the pointer moved a few pixels
                done.drag = ui
                    .input(|i| i.pointer.press_origin())
                    .or(response.interact_pointer_pos())
                    .map(at);
            }
            if response.drag_stopped() {
                if let (Some(from), Some(pos)) = (done.drag.take(), response.interact_pointer_pos())
                {
                    let to = at(pos);
                    let (from, to) = (from.min(to), from.max(to));
                    if to - from >= 0.15 {
                        done.marks.push(wake_try::Mark {
                            from,
                            to,
                            score: None,
                        });
                        marks_changed = true;
                    }
                }
            } else if response.clicked() {
                if let Some(pos) = response.interact_pointer_pos() {
                    let t = at(pos);
                    if let Some(k) = done.marks.iter().position(|m| t >= m.from && t <= m.to) {
                        done.marks.remove(k);
                    } else {
                        // the word under the click, else a second around it
                        let (from, to) = wake_try::word_at(&done.levels, t)
                            .unwrap_or(((t - 0.5).max(0.0), (t + 0.5).min(seconds)));
                        done.marks.push(wake_try::Mark {
                            from,
                            to,
                            score: None,
                        });
                    }
                    marks_changed = true;
                }
            }
            if marks_changed {
                done.marks.sort_by(|a, b| a.from.total_cmp(&b.from));
            }
            ui.label(
                theme::muted(format!(
                    "{} recorded · it would have woken {} (green). Drag across the strip where you said “{word}” to \
                     mark it (blue), or click the word; click a mark to take it away.",
                    clock(seconds),
                    times(woke.len())
                ))
                .small(),
            );
            // each time the word was said (the marks, else each word heard), and what came of it (C237)
            let said_at: Vec<(f64, f64)> = if done.marks.is_empty() {
                wake_try::words_in(&done.levels)
            } else {
                done.marks.iter().map(|m| (m.from, m.to)).collect()
            };
            let outcomes = wake_try::outcomes(&done.t, &said_at);
            let missed = outcomes
                .iter()
                .filter(|o| **o == wake_try::Said::Missed)
                .count();
            if (voice_known || !done.t.sounds.is_empty()) && !outcomes.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(theme::muted("Each time you said it:").small());
                    for (k, o) in outcomes.iter().enumerate() {
                        let (what, colour) = match o {
                            wake_try::Said::Model => ("woke by the model", p.ok),
                            wake_try::Said::Voice => ("woke by your voice", p.ok),
                            wake_try::Said::Rejected => ("rejected by the speech model", p.muted),
                            wake_try::Said::Unchecked => {
                                ("heard by your voice, not checked", p.muted)
                            }
                            wake_try::Said::Missed => ("missed", p.text),
                        };
                        let sep = if k + 1 < outcomes.len() { " ·" } else { "" };
                        ui.label(
                            egui::RichText::new(format!("{} {what}{sep}", k + 1))
                                .small()
                                .color(colour),
                        );
                    }
                });
                if missed > 0
                    && theme::button_sized(
                        ui,
                        Role::Normal,
                        true,
                        if missed == 1 {
                            "Add the one missed to your recordings".to_string()
                        } else {
                            format!("Add the {missed} missed to your recordings")
                        },
                        egui::vec2(0.0, 22.0),
                    )
                    .on_hover_text(
                        "Keeps each word it missed as a recording of your voice (below), so that it is known by its \
                         sound next time.",
                    )
                    .clicked()
                {
                    add_missed = true;
                }
            }
            let added: Option<Result<usize, String>> = add_missed.then(|| {
                said_at
                    .iter()
                    .zip(&outcomes)
                    .filter(|(_, o)| **o == wake_try::Said::Missed)
                    .map(|((from, to), _)| wake_learn::keep(&word, &done.t.stretch(*from, *to)))
                    .collect::<Result<Vec<_>, String>>()
                    .map(|kept| kept.len())
            });
            if !done.marks.is_empty() {
                let scored: Vec<f32> = done
                    .marks
                    .iter()
                    .filter_map(|m| m.score.as_ref().and_then(|s| s.as_ref().ok().copied()))
                    .collect();
                let woke_on = done
                    .marks
                    .iter()
                    .filter(|m| woke.iter().any(|&h| wake_try::within(h, m)))
                    .count();
                let mut line = format!(
                    "You marked {}: it woke on {woke_on} of them.",
                    done.marks.len()
                );
                let mistaken = wake_try::mistaken(&woke, &done.marks);
                if mistaken > 0 {
                    line.push_str(&format!(
                        " It woke {} where you did not mark the word.",
                        times(mistaken)
                    ));
                }
                ui.label(theme::muted(line).small());
                if done.scoring.is_some() {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(12.0).color(p.muted));
                        ui.label(theme::muted("Seeing how easily each wakes it…").small());
                    });
                } else if let Some(why) = done
                    .marks
                    .iter()
                    .find_map(|m| m.score.as_ref().and_then(|s| s.as_ref().err()))
                {
                    ui.label(egui::RichText::new(why.as_str()).small().color(p.warn));
                } else {
                    match wake_try::advice(&scored, sensitivity) {
                        Some(wake_try::Advice::AllWake) => {
                            ui.label(
                                theme::muted("Every word you marked wakes it at this setting.")
                                    .small(),
                            );
                        }
                        Some(wake_try::Advice::MoveTo(s)) => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    theme::muted(format!(
                                        "Wakes at {:.0}% towards Easily would wake on every word you marked.",
                                        s * 100.0
                                    ))
                                    .small(),
                                );
                                if theme::button_sized(ui, Role::Normal, true, "Set it", egui::vec2(0.0, 22.0))
                                    .on_hover_text("Moves Wakes there. It may then wake by mistake a little more often.")
                                    .clicked()
                                {
                                    set_to = Some(s);
                                }
                            });
                        }
                        Some(wake_try::Advice::OutOfReach) => {
                            ui.label(
                                theme::muted(
                                    "Some words you marked do not wake it even at Easily: say it a little more \
                                     clearly or closer to the microphone, or try another word.",
                                )
                                .small(),
                            );
                        }
                        None => {}
                    }
                }
                let busy = self.talk.wake.trial.teach.learning.is_some();
                if theme::button_sized(
                    ui,
                    Role::Normal,
                    !busy && !done.marks_kept && done.scoring.is_none(),
                    "Learn from the words you marked",
                    egui::vec2(0.0, 22.0),
                )
                .on_hover_text(
                    "Keeps each word you marked as a recording of your voice (below), and learns how you say it. \
                     What you did not mark is used to check that what is learnt does not wake on other speech.",
                )
                .clicked()
                {
                    learn_marked = true;
                }
            }
            ui.label(
                theme::muted(format!(
                    "Your tries ({}) are kept on this computer only, in ~/.quickai/voice/wake-tries, to tune the wake \
                     word with later.",
                    wake_try::kept()
                ))
                .small(),
            );
            let mut save = false;
            ui.horizontal(|ui| {
                if theme::button_sized(
                    ui,
                    Role::Quiet,
                    true,
                    "Save the recording…",
                    egui::vec2(0.0, 22.0),
                )
                .on_hover_text(
                    "A WAV file of this try, with what was heard and marked beside it (.json)",
                )
                .clicked()
                {
                    save = true;
                }
                if theme::button_sized(
                    ui,
                    Role::Quiet,
                    true,
                    "Open the folder",
                    egui::vec2(0.0, 22.0),
                )
                .clicked()
                {
                    let dir = wake_try::tries_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    super::workbench::open_folder(&dir);
                }
                if theme::button_sized(ui, Role::Quiet, true, "Delete them", egui::vec2(0.0, 22.0))
                    .clicked()
                {
                    delete = true;
                }
            });
            let chooser = save.then(|| {
                let name = format!(
                    "wake-try-{}.wav",
                    word.to_lowercase()
                        .replace(|c: char| !c.is_ascii_alphanumeric(), "-")
                );
                super::dialogs::save(
                    rfd::AsyncFileDialog::new()
                        .set_file_name(&name)
                        .add_filter("WAV", &["wav"]),
                )
            });
            if let Some(path) =
                super::dialogs::ask(ui.ctx(), "wake_recording", chooser).and_then(|p| p.path())
            {
                let saved = wake_try::save_as(&path, &done.t, &word, done.threshold, &done.marks);
                self.talk.wake.trial.note = Some(match saved {
                    Ok(()) => format!("Saved: {}", path.display()),
                    Err(why) => format!("It could not be saved: {why}"),
                });
            }
            // the words marked are kept as recordings of the person's voice; what was not marked checks what is learnt
            if marks_changed {
                done.marks_kept = false;
            }
            let learn_job = learn_marked.then(|| {
                done.marks_kept = true;
                let kept: Result<Vec<_>, String> = done
                    .marks
                    .iter()
                    .map(|m| wake_learn::keep(&word, &done.t.stretch(m.from, m.to)))
                    .collect();
                kept.map(|_| done.t.unmarked(&done.marks))
            });
            if marks_changed {
                if let Some(folder) = &done.folder {
                    let _ =
                        wake_try::write_marks(folder, &done.t, &word, done.threshold, &done.marks);
                }
                self.score_marks(ctx);
            }
            if delete {
                if let Err(why) = wake_try::delete_all() {
                    self.talk.wake.trial.note =
                        Some(format!("They could not all be deleted: {why}"));
                }
                self.talk.wake.trial.done = None;
            }
            if let Some(added) = added {
                let teach = &mut self.talk.wake.trial.teach;
                teach.forget();
                teach.note = Some(match added {
                    Ok(1) => "Added the word it missed to your recordings.".into(),
                    Ok(n) => format!("Added the {n} words it missed to your recordings."),
                    Err(why) => format!("They could not all be kept: {why}"),
                });
            }
            if let Some(job) = learn_job {
                self.talk.wake.trial.teach.forget();
                match job {
                    Ok(other) => self.learn_your_voice(other, ctx),
                    Err(why) => {
                        self.talk.wake.trial.teach.note =
                            Some(format!("The words could not be kept: {why}"))
                    }
                }
            }
            if let Some(s) = set_to {
                self.talk.settings.wake.sensitivity = s;
                return true;
            }
        }
        #[cfg(not(feature = "voice"))]
        let _ = (ctx, word, p);
        false
    }
}

/// What Try it is asked by its buttons.
enum TrialAsk {
    Nothing,
    Start,
    Stop,
    Play,
}

/// "once", "twice", "3 times".
#[cfg(feature = "voice")]
fn times(n: usize) -> String {
    match n {
        1 => "once".into(),
        2 => "twice".into(),
        n => format!("{n} times"),
    }
}

/// Seconds as 0:07.
#[cfg(feature = "voice")]
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The blue of the marks the person makes on Try it's strip (green is where it would have woken).
#[cfg(feature = "voice")]
const MARK_BLUE: egui::Color32 = egui::Color32::from_rgb(96, 156, 232);

/// The times a try would have woken (the spotter's, and the person's voice when sure or confirmed: C237), and those the
/// person's voice heard that did not wake it (not checked yet, or rejected by the speech model).
#[cfg(feature = "voice")]
fn wakes_of(heard: &[f64], sounds: &[wake_try::SoundHit]) -> (Vec<f64>, Vec<f64>) {
    let mut woke = heard.to_vec();
    woke.extend(sounds.iter().filter(|s| s.wakes()).map(|s| s.end));
    let not = sounds
        .iter()
        .filter(|s| !s.wakes())
        .map(|s| s.end)
        .collect();
    (woke, not)
}

/// Try it's strip: the sound (a bar for each column, from `levels`, a level for each 20 ms) over `scale` seconds, the
/// marks (blue bands, numbered), where it would have woken (green lines at the word's end), where the person's voice
/// was heard and did not wake it (`unwoken`, grey lines), the drag going on (from `drag_from` to the pointer), and where
/// it plays (`playhead`).
#[cfg(feature = "voice")]
#[allow(clippy::too_many_arguments)]
fn strip(
    ui: &mut egui::Ui,
    levels: &[f32],
    scale: f64,
    heard: &[f64],
    unwoken: &[f64],
    marks: &[wake_try::Mark],
    playhead: Option<f64>,
    drag_from: Option<f64>,
    interactive: bool,
) -> egui::Response {
    let p = theme::palette();
    let width = ui.available_width().clamp(200.0, 520.0);
    let sense = if interactive {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 44.0), sense);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, p.line.gamma_multiply(0.35));
    let x_of = |t: f64| rect.left() + (t / scale.max(0.01)) as f32 * rect.width();
    let t_of = |x: f32| f64::from((x - rect.left()) / rect.width()) * scale;
    for (k, m) in marks.iter().enumerate() {
        let band = egui::Rect::from_x_y_ranges(x_of(m.from)..=x_of(m.to), rect.y_range());
        painter.rect_filled(band, 3.0, MARK_BLUE.gamma_multiply(0.3));
        painter.text(
            band.left_top() + egui::vec2(3.0, 2.0),
            egui::Align2::LEFT_TOP,
            format!("{}", k + 1),
            egui::FontId::proportional(10.0),
            MARK_BLUE,
        );
    }
    if let (Some(from), Some(pos)) = (drag_from, ui.ctx().pointer_latest_pos()) {
        let (a, b) = (x_of(from), pos.x.clamp(rect.left(), rect.right()));
        let band = egui::Rect::from_x_y_ranges(a.min(b)..=a.max(b), rect.y_range());
        painter.rect_filled(band, 3.0, MARK_BLUE.gamma_multiply(0.2));
    }
    // the sound: the loudest 20 ms under each column, on a root scale so that a quiet voice shows
    let mid = rect.center().y;
    let half = rect.height() / 2.0 - 4.0;
    let mut x = rect.left() + 1.0;
    while x < rect.right() - 1.0 {
        let (a, b) = (t_of(x), t_of(x + 2.0));
        let from = ((a * 50.0) as usize).min(levels.len());
        let to = ((b * 50.0).ceil() as usize).clamp(from, levels.len());
        let level = levels[from..to].iter().copied().fold(0f32, f32::max);
        if to > from {
            let h = (level.sqrt() * half).max(0.5);
            painter.vline(x, (mid - h)..=(mid + h), egui::Stroke::new(1.5, p.muted));
        }
        x += 2.0;
    }
    for &end in unwoken {
        painter.vline(x_of(end), rect.y_range(), egui::Stroke::new(1.5, p.muted));
    }
    for &end in heard {
        let x = x_of(end);
        painter.vline(x, rect.y_range(), egui::Stroke::new(2.0, p.ok));
    }
    if let Some(t) = playhead {
        painter.vline(x_of(t), rect.y_range(), egui::Stroke::new(1.5, p.text));
    }
    if interactive {
        response.on_hover_cursor(egui::CursorIcon::Crosshair)
    } else {
        response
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

pub(super) fn standby_model_missing() -> bool {
    wake_model_dir().is_none()
}

pub(super) fn wake_model_dir() -> Option<PathBuf> {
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
        // nothing reads aloud, also on a computer that has the default voice
        app.talk.can_read = false;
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
        app.talk.wake.ended.as_ref().map(|(_, why, _)| why.clone())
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
        assert_eq!(
            app.talk.wake.ended.as_ref().map(|(_, _, shown)| *shown),
            Some(MISTAKE_SHOWN),
            "said briefly: it waits for the word again at once"
        );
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
            By::Model,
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
            By::Model,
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
            By::Model,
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
    /// waited for (`AFTER_THE_WORD`, from the greeting's end), and it is listened to on the same recording until it ends.
    #[cfg(feature = "voice")]
    #[test]
    fn p3_i83_after_the_word_alone_the_question_is_waited_for() {
        let mut app = quiet_app("wake-pause");
        // a long time to ask, so a slow computer does not run out of it before the question comes in
        app.talk.settings.wake.follow_up_s = 60;
        let ctx = egui::Context::default();
        let rate = crate::voice::RATE as usize;
        // "Sebastian." in a quiet room, told 0.4 s after its end
        let mut heard = sound(0.6, false);
        heard.extend(sound(0.7, true));
        heard.extend(sound(0.5, false));
        // then a pause of 2.4 s (longer than the pause that ends what is said), the question, and quiet
        let mut then = sound(2.4, false);
        then.extend(sound(1.0, true));
        then.extend(sound(3.0, false));
        app.woke(
            capture::Recording::of_samples(then),
            heard,
            rate * 13 / 10,
            By::Model,
            &ctx,
        );
        let hf = app.talk.hands_free.as_ref().expect("a conversation began");
        assert!(hf.check_wake && !hf.spoke);
        assert!(
            hf.greeting.is_none(),
            "nothing reads aloud in a test: the tone"
        );
        let within = hf.follow_up.map(|(_, w)| w).unwrap();
        assert!(within >= AFTER_THE_WORD, "{within:?}");
        // the samples come in real time: each step is polled for until it happens, so a slow computer does not fail it
        let poll_until = |app: &mut App, done: &dyn Fn(&App) -> bool, what: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                app.poll_listening(&ctx);
                if done(app) {
                    return;
                }
                assert!(Instant::now() < deadline, "{what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let began = Instant::now();
        // 1.4 s on, past the pause that ends what is said (1.2 s), and before the question
        while began.elapsed() < Duration::from_millis(1400) {
            app.poll_listening(&ctx);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            app.talk.listening.is_some(),
            "the pause after the word does not end it"
        );
        if began.elapsed() < Duration::from_millis(2300) {
            assert!(!app.talk.hands_free.as_ref().unwrap().spoke);
        }
        poll_until(
            &mut app,
            &|a| a.talk.hands_free.as_ref().is_some_and(|hf| hf.spoke),
            "the question began",
        );
        assert!(
            app.talk.listening.is_some(),
            "the question is listened to on the same recording"
        );
        let before = app.talk.listening.as_ref().unwrap().samples.len();
        assert!(
            before > rate * 3,
            "the word and the question are one recording: {before}"
        );
        poll_until(
            &mut app,
            &|a| a.talk.listening.is_none(),
            "the question ended: it is written down",
        );
        // the same said in one breath: the question has begun when the word is heard, and nothing answers the word
        let mut breath = sound(0.6, false);
        breath.extend(sound(1.6, true));
        app.talk.hands_free = None;
        app.woke(
            capture::Recording::of_samples(Vec::new()),
            breath,
            rate * 13 / 10,
            By::Model,
            &ctx,
        );
        assert!(app.talk.hands_free.as_ref().unwrap().spoke);
    }

    /// The person's report of 2026-12-06: the greeting is waited for to its end, however long its voice takes to load
    /// (it is no longer cut 8 s after it was asked); how long it is heard counts from when it began.
    #[cfg(feature = "voice")]
    #[test]
    fn a_greeting_whose_voice_loads_slowly_is_waited_for() {
        let mut app = quiet_app("wake-greeting-slow");
        let ctx = egui::Context::default();
        woken(&mut app, Phase::Listening, false);
        app.talk.hands_free.as_mut().unwrap().greeting = Some(Greeting {
            utterance: 5,
            since: Instant::now() - Duration::from_secs(12),
            began: None,
            longest: Duration::from_secs(8),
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
        app.poll_listening(&ctx);
        let hf = app.talk.hands_free.as_ref().unwrap();
        assert!(
            hf.greeting.is_some(),
            "asked 12 s ago and not begun: the voice still loads"
        );
        // it began: heard for a few seconds, still waited for
        app.greeting_began(5);
        app.poll_listening(&ctx);
        assert!(app.talk.hands_free.as_ref().unwrap().greeting.is_some());
        // said: the time to ask begins after its echo, and is the shorter wait for the first question
        app.greeting_said(5, None);
        std::thread::sleep(super::super::talk::GREETING_ECHO + Duration::from_millis(50));
        app.poll_listening(&ctx);
        let hf = app.talk.hands_free.as_ref().unwrap();
        assert!(hf.greeting.is_none());
        let (since, within) = hf.follow_up.unwrap();
        assert!(since.elapsed() < Duration::from_secs(1));
        assert_eq!(within, AFTER_THE_WORD);
        assert!(within < Duration::from_secs(u64::from(app.talk.settings.wake.follow_up_s)));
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
            began: None,
            longest: Duration::from_secs(8),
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

    /// "Sebastian." heard in a quiet room, the word ending at 1.3 s; then `after` of what came next.
    #[cfg(feature = "voice")]
    fn heard_with(after: Vec<f32>) -> (capture::Recording, Vec<f32>, usize) {
        let mut heard = sound(0.6, false);
        heard.extend(sound(0.7, true));
        heard.extend(sound(0.5, false));
        (
            capture::Recording::of_samples(after),
            heard,
            crate::voice::RATE as usize * 13 / 10,
        )
    }

    /// C237: a wake by a sound merely like the person's recordings is checked first, and while it is, and when the
    /// speech model writes something else, nothing shows: no conversation, no tone or note, no tab changed, nothing
    /// in the box, the chat or the log; and an answer being read aloud goes on.
    #[cfg(feature = "voice")]
    #[test]
    fn p3_i94_an_unsure_wake_the_speech_model_rejects_shows_nothing() {
        let mut app = quiet_app("wake-check-rejected");
        let ctx = egui::Context::default();
        app.active_tab = super::super::Tab::Main;
        let log = app.log_lines.len();
        let unchanged = |app: &App, what: &str| {
            assert!(app.talk.hands_free.is_none(), "{what}: no conversation");
            assert!(app.talk.listening.is_none(), "{what}: not listened to");
            assert!(
                app.active_tab == super::super::Tab::Main,
                "{what}: the tab is as it was"
            );
            assert!(app.chat.turns.is_empty(), "{what}: nothing sent");
            assert!(app.chat.input.is_empty(), "{what}: nothing in the box");
            assert_eq!(ended(app), None, "{what}: no note");
            assert_eq!(app.log_lines.len(), log, "{what}: nothing in the log");
        };
        let (rec, heard, word_end) = heard_with(sound(1.0, true));
        app.begin_check(rec, heard, word_end, &ctx);
        app.poll_check(&ctx);
        assert!(app.checking());
        assert!(app.wake_waiting(), "the chip still says it waits");
        unchanged(&app, "while it is checked");
        app.check_written(Ok("The best one, I think.".into()), &ctx);
        assert!(!app.checking());
        unchanged(&app, "rejected");
        assert!(
            app.talk.wake.spare.is_some(),
            "it waits again on the same microphone"
        );
        // nothing could write it down: rejected the same way
        let (rec, heard, word_end) = heard_with(Vec::new());
        app.begin_check(rec, heard, word_end, &ctx);
        app.check_written(Err("no speech model".into()), &ctx);
        unchanged(&app, "not written down");
        // while an answer is read aloud in a conversation: it is not stopped, nor is anything else
        app.chat.turns = vec![
            Turn::said(true, "Tell me a story"),
            Turn::said(false, "Once upon a time"),
        ];
        woken(&mut app, Phase::Answering, false);
        app.talk.hands_free.as_mut().unwrap().after = Some(0);
        app.talk.reading = Some(super::super::talk::Reading::of(1, true));
        let (rec, heard, word_end) = heard_with(sound(1.0, true));
        app.begin_check(rec, heard, word_end, &ctx);
        app.poll_check(&ctx);
        assert!(
            app.talk.reading.is_some(),
            "the answer is read on while it is checked"
        );
        app.check_written(Ok("Come here, please.".into()), &ctx);
        assert!(app.talk.reading.is_some(), "the answer is read on");
        let hf = app.talk.hands_free.as_ref().unwrap();
        assert_eq!(hf.phase, Phase::Answering);
        assert_eq!(hf.read_turn, None);
        assert!(app.talk.listening.is_none());
        assert_eq!(app.chat.turns.len(), 2, "nothing was sent");
        assert_eq!(app.log_lines.len(), log);
    }

    /// C237: when the speech model writes the word, or a way it wrote the person's recordings of it, it goes on as if
    /// the word had just woken it: the chat, and what was asked sent; the word alone listens for the question on the
    /// same recording. With "Also listen for how I say it" off, the learnt spellings no longer count.
    #[cfg(feature = "voice")]
    #[test]
    fn an_unsure_wake_the_speech_model_confirms_goes_on_with_the_question() {
        let mut app = quiet_app("wake-check-confirmed");
        let ctx = egui::Context::default();
        let word = app.talk.settings.wake.word.clone();
        // the speech model writes this person's "Sebastian" as "Bastion"
        app.talk.wake.learnt = Some((
            word.clone(),
            Some(crate::voice::wake_learn::Learnt {
                word: word.clone(),
                written: vec!["bastion".into()],
                ..Default::default()
            }),
        ));
        app.active_tab = super::super::Tab::Main;
        let (rec, heard, word_end) = heard_with(sound(0.5, false));
        app.begin_check(rec, heard, word_end, &ctx);
        app.check_written(Ok("Bastion, what time is it?".into()), &ctx);
        assert!(!app.checking());
        let hf = app.talk.hands_free.as_ref().expect("a conversation began");
        assert!(hf.woken && !hf.check_wake, "the word was checked already");
        assert_eq!(hf.heard, "what time is it?", "the question is kept");
        assert!(
            app.active_tab == super::super::Tab::Chat,
            "the chat is shown"
        );
        // no model runs in a test: it is in the box, else sent
        assert!(
            app.chat.input == "what time is it?"
                || app.chat.turns.iter().any(|t| t.text == "what time is it?"),
            "{:?}",
            app.chat.input
        );
        assert!(app
            .log_lines
            .iter()
            .any(|l| l.contains("by the sound of your voice")));
        // the word alone: the question is listened for, on the same recording
        app.talk.hands_free = None;
        app.talk.listening = None;
        app.chat.input.clear();
        let (rec, heard, word_end) = heard_with(sound(0.5, false));
        app.begin_check(rec, heard, word_end, &ctx);
        app.check_written(Ok("Sebastian.".into()), &ctx);
        let hf = app.talk.hands_free.as_ref().expect("a conversation began");
        assert!(hf.woken && !hf.spoke && hf.phase == Phase::Listening);
        assert!(hf.follow_up.is_some());
        let l = app
            .talk
            .listening
            .as_ref()
            .expect("it listens for the question");
        assert_eq!(l.purpose, Purpose::HandsFree);
        // the learnt spellings are not listened for: "Bastion" is not the word
        app.talk.hands_free = None;
        app.talk.listening = None;
        app.talk.settings.wake.learnt = false;
        let (rec, heard, word_end) = heard_with(Vec::new());
        app.begin_check(rec, heard, word_end, &ctx);
        app.check_written(Ok("Bastion, what time is it?".into()), &ctx);
        assert!(app.talk.hands_free.is_none());
    }

    /// C237: a check records on until what is said after the word ends (the person's pause), or, after the word alone,
    /// for a moment in which a question may begin; then it is written down. Meanwhile nothing shows. With nothing here
    /// to write it down, it is not the word, and it waits again on the same microphone.
    #[cfg(feature = "voice")]
    #[test]
    fn a_check_records_to_the_end_of_what_is_said() {
        let mut app = quiet_app("wake-check-records");
        let ctx = egui::Context::default();
        app.active_tab = super::super::Tab::Main;
        let pause = Duration::from_millis(u64::from(app.talk.settings.pause_ms));
        // the question after the word (0.8 s of talking), and the word alone
        let mut question = sound(0.8, true);
        question.extend(sound(5.0, false));
        for (after, at_least) in [
            (question, Duration::from_millis(800) + pause),
            (sound(5.0, false), pause.max(Duration::from_millis(1200))),
        ] {
            let (rec, heard, word_end) = heard_with(after);
            app.begin_check(rec, heard, word_end, &ctx);
            let began = Instant::now();
            loop {
                app.poll_check(&ctx);
                assert!(app.talk.hands_free.is_none() && app.talk.listening.is_none());
                assert!(app.active_tab == super::super::Tab::Main);
                if !app.checking() || app.check_is_written() {
                    break;
                }
                assert!(
                    began.elapsed() < Duration::from_secs(10),
                    "the check never ended"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            let took = began.elapsed();
            // a little early: the vad ends what was said a frame or two before the pause is whole
            assert!(
                took + Duration::from_millis(150) >= at_least,
                "{took:?} < {at_least:?}"
            );
            assert!(took < at_least + Duration::from_secs(3), "{took:?}");
            if !app.checking() {
                // no speech model on this computer: dropped, the microphone kept for waiting
                assert!(app.talk.wake.spare.take().is_some());
            } else {
                app.check_written(Ok("Something else entirely.".into()), &ctx);
                // forgotten: written so a second time, it would be the word said again
                app.talk.wake.rejected = None;
            }
            assert!(app.chat.turns.is_empty() && app.talk.hands_free.is_none());
        }
    }

    /// C237: the word said again. Not answered, the person says the word alone once more, and the speech model writes
    /// it as before ("It's a bastion.", as it wrote synthetic voices in a room they were not learnt in): it was the word,
    /// and that way of writing it is the word's until QuickAI closes. Not so with a question the second time, written
    /// otherwise, or too late; and what was said while a check was written down is heard by waiting, not dropped.
    #[cfg(feature = "voice")]
    #[test]
    fn p3_i95_the_word_said_again_is_the_word() {
        let ctx = egui::Context::default();
        // what comes after the word is heard for a moment (whether a question follows), then it is written down
        let check = |app: &mut App, after: Vec<f32>, written: &str| {
            let (rec, heard, word_end) = heard_with(after);
            app.begin_check(rec, heard, word_end, &ctx);
            std::thread::sleep(Duration::from_millis(400));
            app.poll_check(&ctx);
            app.check_written(Ok(written.into()), &ctx);
        };
        let alone = || sound(0.5, false);
        let asking = || sound(1.0, true);
        let mut app = quiet_app("wake-said-again");
        app.active_tab = super::super::Tab::Main;
        let log = app.log_lines.len();
        // the first time: rejected, and nothing shows
        check(&mut app, alone(), "It's a bastion.");
        assert!(app.talk.hands_free.is_none() && app.talk.listening.is_none());
        assert!(app.active_tab == super::super::Tab::Main);
        assert_eq!(app.log_lines.len(), log, "nothing in the log");
        // said again, alone, and written as before: the word, alone, so the question is listened for
        check(&mut app, alone(), "It's a bastion.");
        let hf = app.talk.hands_free.as_ref().expect("a conversation began");
        assert!(hf.woken && hf.phase == Phase::Listening);
        assert!(app.talk.listening.is_some());
        assert!(app.active_tab == super::super::Tab::Chat);
        assert!(app
            .log_lines
            .iter()
            .any(|l| l.contains("said again") && l.contains("it's a bastion")));
        assert!(app.talk.wake.rejected.is_none());
        // from then on, that way of writing it is the word's at once, the question after it kept
        assert_eq!(app.learnt_written(), vec!["it's a bastion".to_string()]);
        app.talk.hands_free = None;
        app.talk.listening = None;
        app.chat.input.clear();
        check(&mut app, asking(), "It's a bastion, what time is it?");
        let hf = app.talk.hands_free.as_ref().expect("woken the first time");
        assert_eq!(hf.heard, "what time is it?");
        // with "Also listen for how I say it" off, it is not
        app.talk.hands_free = None;
        app.talk.listening = None;
        app.talk.settings.wake.learnt = false;
        assert!(app.learnt_written().is_empty());

        // not said again: with a question the second time, written otherwise, or too late
        for (second, first, then, late) in [
            (asking(), "It's a basket.", "It's a basket.", false),
            (alone(), "It's a basket.", "It's a bus too.", false),
            (alone(), "It's a basket.", "It's a basket.", true),
        ] {
            let mut app = quiet_app("wake-said-again-not");
            check(&mut app, alone(), first);
            assert!(app.talk.wake.rejected.is_some());
            if late {
                let (when, _) = app.talk.wake.rejected.as_mut().unwrap();
                *when = Instant::now()
                    .checked_sub(super::super::wake_check::AGAIN + Duration::from_secs(1))
                    .unwrap();
                app.forget_rejected();
                assert!(app.talk.wake.rejected.is_none(), "forgotten when too late");
            }
            check(&mut app, second, then);
            assert!(
                app.talk.hands_free.is_none(),
                "{first} / {then}, late {late}: not woken"
            );
            assert!(app.talk.wake.said_again.is_empty());
        }

        // what is said while a check is written down goes to waiting
        let mut app = quiet_app("wake-said-again-heard");
        let (rec, heard, word_end) = heard_with(sound(3.0, true));
        app.begin_check(rec, heard, word_end, &ctx);
        std::thread::sleep(Duration::from_millis(400));
        app.check_written(Ok("The best one, I think.".into()), &ctx);
        let spare = app.talk.wake.spare.take().expect("the microphone waits on");
        let rate = crate::voice::RATE as usize;
        assert!(
            spare.take().len() >= rate / 4,
            "what came meanwhile is kept for waiting"
        );
    }

    /// C237: a check gives its microphone to a conversation that starts meanwhile, with what was said after the word
    /// (not the word), and whether the person is still talking.
    #[cfg(feature = "voice")]
    #[test]
    fn a_check_gives_what_was_said_after_the_word() {
        let mut app = quiet_app("wake-check-handed");
        let ctx = egui::Context::default();
        let rate = crate::voice::RATE as usize;
        let mut after = sound(1.5, true);
        after.extend(sound(3.0, false));
        let (rec, heard, word_end) = heard_with(after);
        let after_the_word = heard.len() - word_end;
        app.begin_check(rec, heard, word_end, &ctx);
        std::thread::sleep(Duration::from_millis(400));
        app.poll_check(&ctx);
        let (_rec, said, _vad, talking) = app.take_check_heard().expect("the check's microphone");
        assert!(!app.checking());
        assert!(talking, "the question goes on");
        assert!(said.len() >= after_the_word + rate / 4, "{}", said.len());
        assert!(said.len() < after_the_word + rate * 2, "{}", said.len());
        assert!(app.take_check_heard().is_none());
    }

    /// C237: woken by a sound very like the person's recordings (sure), it goes ahead however the speech model wrote
    /// the word; woken by the model, what does not begin with the word is still not for QuickAI.
    #[test]
    fn a_sure_wake_by_the_voice_goes_ahead_however_the_word_was_written() {
        let mut app = quiet_app("wake-sure-voice");
        let ctx = egui::Context::default();
        woken(&mut app, Phase::Writing, true);
        app.talk.hands_free.as_mut().unwrap().by_sound = true;
        assert_eq!(
            app.wake_heard("Best Sean, what time is it?".into(), &ctx)
                .as_deref(),
            Some("Best Sean, what time is it?")
        );
        // the word as it is written is still taken off
        woken(&mut app, Phase::Writing, true);
        app.talk.hands_free.as_mut().unwrap().by_sound = true;
        assert_eq!(
            app.wake_heard("Sebastian, what time is it?".into(), &ctx)
                .as_deref(),
            Some("what time is it?")
        );
        woken(&mut app, Phase::Writing, true);
        assert_eq!(
            app.wake_heard("Best Sean, what time is it?".into(), &ctx),
            None
        );
        assert_eq!(ended(&app).as_deref(), Some("it was not for QuickAI"));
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
