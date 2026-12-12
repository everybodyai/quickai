//! A wake that is not sure (C237). A sound merely like the person's own recordings of the wake word may be a word that
//! sounds like it, said in the same voice ("Sebastian" and "the best one"), so nothing shows until the speech model wrote
//! down what was said and it begins with the word, or with a way the person's recordings of it were written
//! (`wake_word::after_wake_word_or`). Meanwhile there is no tone and no greeting, no cover, panel or window, the chat's
//! tab stays as it is, an answer being read goes on, and the chip and the microphone's dot still say it waits.
//!
//! - It records on, on the microphone that heard the word, to the end of what is said (or a little while, after the word
//!   alone), and has it written down quietly: not in the box, not in the log.
//! - Confirmed, it goes on as if the word had just woken it: the tone (or the greeting, after the word alone), the
//!   conversation, and what was asked, sent at once.
//! - Rejected, it waits again on the same microphone, and nothing is shown, sent or kept but what was written, in
//!   memory for ten seconds (`AGAIN`); what was said while it was written down is heard there.
//! - Said again: a person who is not answered says the word once more. The word said alone within a few seconds of a
//!   check that was rejected, rejected too, and written as that one began ("It's a bastion." twice, when the speech
//!   model hears the person's word so in a room it did not learn from), was the word: it goes on as confirmed, and that
//!   way of writing it is accepted until QuickAI closes (in memory only). Sound merely like the person's recordings is
//!   seldom said alone twice running and written the same way, unlike the word that was not answered.

use std::time::{Duration, Instant};

use eframe::egui;

use super::talk::{HandsFree, Listening, Phase, Purpose};
use super::wake::{BEFORE_THE_WORD_END, WORD_GUARD};
use super::App;
use crate::voice::capture;
use crate::voice::conversation;
use crate::voice::vad::{Heard, Vad};
use crate::voice::wake_word;
use crate::voice::RATE;

/// The longest a check records: a question, not a speech.
const LONGEST: Duration = Duration::from_secs(15);
/// After the word alone, how long it waits for something more to be said, at least (the person's pause, when longer).
const QUESTION_BEGINS: Duration = Duration::from_millis(1200);
/// How soon after a check was rejected the word said again counts as said again: the person waits a moment for the
/// tone, and says it once more.
pub(super) const AGAIN: Duration = Duration::from_secs(10);
/// The most ways of writing the word that saying it again confirmed a run keeps, the newest.
const MOST_SAID_AGAIN: usize = 8;

/// A wake being checked.
pub(super) struct Check {
    rec: capture::Recording,
    /// What was heard, from a little before the word's end (the word, for the speech model) to now.
    samples: Vec<f32>,
    /// Where the word ends in `samples`.
    word_end: usize,
    /// When someone talks after the word, and when they stopped.
    vad: Vad,
    /// Something was said after the word.
    asking: bool,
    /// What was said after the word ended.
    ended: bool,
    began: Instant,
    /// What was heard is being written down: its id.
    writing: Option<u64>,
}

impl App {
    /// The word was heard by a sound merely like the person's recordings: it is checked before anything shows.
    /// `samples` are the stretch it was heard in, the word ending at `word_end`; `rec` records on.
    pub(super) fn begin_check(
        &mut self,
        rec: capture::Recording,
        samples: Vec<f32>,
        word_end: usize,
        ctx: &egui::Context,
    ) {
        let rate = RATE as f32;
        let word_end = word_end.min(samples.len());
        // the room from the stretch the word was heard in, and then only what came after the word
        let mut vad = Vad::new(self.talk.settings.pause_ms);
        vad.learn_room(&samples);
        let listen_from = (word_end + (WORD_GUARD * rate) as usize).min(samples.len());
        let before = vad.push(&samples[listen_from..]);
        let fresh = rec.take();
        let now = vad.push(&fresh);
        let heard = [before, now];
        let from = word_end.saturating_sub((BEFORE_THE_WORD_END * rate) as usize);
        let mut kept = samples[from..].to_vec();
        kept.extend(fresh);
        self.talk.wake.check = Some(Check {
            rec,
            samples: kept,
            word_end: word_end - from,
            asking: vad.talking() || heard.iter().any(|h| *h != Heard::Nothing),
            ended: !vad.talking() && heard.contains(&Heard::Ended),
            vad,
            began: Instant::now(),
            writing: None,
        });
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    /// A wake is being checked: waiting holds off meanwhile, and still looks as if it waits.
    pub(super) fn checking(&self) -> bool {
        self.talk.wake.check.is_some()
    }

    /// Each frame while a wake is checked: it records to the end of what is said, then has it written down.
    pub(super) fn poll_check(&mut self, ctx: &egui::Context) {
        let pause =
            Duration::from_millis(u64::from(self.talk.settings.pause_ms)).max(QUESTION_BEGINS);
        let Some(c) = &mut self.talk.wake.check else {
            return;
        };
        if c.writing.is_some() {
            return;
        }
        if c.rec.error().is_some() {
            // the microphone stopped: waiting says so when it opens it again
            self.talk.wake.check = None;
            return;
        }
        let fresh = c.rec.take();
        let heard = c.vad.push(&fresh);
        c.samples.extend(fresh);
        match heard {
            Heard::Began => {
                c.asking = true;
                c.ended = false;
            }
            Heard::Ended => c.ended = true,
            Heard::Nothing => {}
        }
        let done = (c.ended && !c.vad.talking())
            || (!c.asking && c.began.elapsed() >= pause)
            || c.began.elapsed() >= LONGEST;
        if !done {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        let samples = std::mem::take(&mut c.samples);
        match self.write_down(samples, ctx) {
            Some(id) => {
                if let Some(c) = &mut self.talk.wake.check {
                    c.writing = Some(id);
                }
            }
            // nothing can write it down here: it cannot be the word
            None => self.check_written(Err(String::new()), ctx),
        }
    }

    /// What the speech model wrote with `id` is the check's.
    pub(super) fn check_writes(&self, id: u64) -> bool {
        self.talk
            .wake
            .check
            .as_ref()
            .is_some_and(|c| c.writing == Some(id))
    }

    /// What the check heard was written down (or could not be): it begins with the word, and the conversation goes on
    /// as if the word had just woken it; or it does not, and it waits again with nothing shown, sent or kept.
    pub(super) fn check_written(&mut self, written: Result<String, String>, ctx: &egui::Context) {
        let Some(check) = self.talk.wake.check.take() else {
            return;
        };
        let word = self.talk.settings.wake.word.clone();
        let spellings = self.learnt_written();
        let text = written.unwrap_or_default();
        let before = self.talk.wake.rejected.take();
        if let Some(rest) = wake_word::after_wake_word_or(&text, &word, &spellings) {
            return self.check_confirmed(check, rest, ctx);
        }
        // the word said alone soon after a check that was rejected, and written as that one began: said again
        let again = before
            .filter(|(when, _)| {
                !check.asking && check.began.saturating_duration_since(*when) <= AGAIN
            })
            .and_then(|(_, before)| wake_word::said_again(&before, &text));
        if let Some(spelling) = again {
            self.push_log(format!(
                "[voice] “{word}” said again: “{spelling}” is taken for it until QuickAI closes."
            ));
            let rest = wake_word::after_wake_word_or(&text, &word, std::slice::from_ref(&spelling))
                .unwrap_or_default();
            let kept = &mut self.talk.wake.said_again;
            kept.retain(|(w, s)| *w == word && *s != spelling);
            kept.push((word, spelling));
            if kept.len() > MOST_SAID_AGAIN {
                kept.remove(0);
            }
            return self.check_confirmed(check, rest, ctx);
        }
        // not the word: waiting goes on with the same microphone, and hears what was said while it was written down (the
        // word said again, perhaps); what was written is remembered until the next check, ten seconds at most
        if !text.trim().is_empty() {
            self.talk.wake.rejected = Some((Instant::now(), text));
            ctx.request_repaint_after(AGAIN + Duration::from_millis(100));
        }
        self.talk.wake.spare = Some(check.rec);
        ctx.request_repaint();
    }

    /// What a rejected check wrote is forgotten once the word can no longer be said again.
    pub(super) fn forget_rejected(&mut self) {
        if self
            .talk
            .wake
            .rejected
            .as_ref()
            .is_some_and(|(when, _)| when.elapsed() > AGAIN)
        {
            self.talk.wake.rejected = None;
        }
    }

    /// The speech model wrote the word: as if it had just woken QuickAI, with `rest` (what was said after it) the
    /// question, or the word alone.
    fn check_confirmed(&mut self, check: Check, rest: String, ctx: &egui::Context) {
        let Check { rec, mut vad, .. } = check;
        // what came while it was written down: talking then, the greeting is not said over it
        let fresh = rec.take();
        let now = vad.push(&fresh);
        let talking = vad.talking() || now == Heard::Began;
        let question = !conversation::made_up(&rest);
        let after_the_word = self.after_the_word();
        self.push_log(format!(
            "[voice] Heard “{}” by the sound of your voice.",
            self.talk.settings.wake.word
        ));
        if self.talk.hands_free.is_some() {
            // a conversation runs: the answer stops, as for the word (no tone: the voice stopping says it)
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
                hf.follow_up = (!talking).then(|| (Instant::now(), after_the_word));
            }
        } else {
            // the answer of the box being read is not heard over
            self.stop_reading();
            let greeting = if question || talking {
                None
            } else {
                self.say_greeting(ctx)
            };
            if greeting.is_none() {
                self.play_tone(true);
            }
            self.active_tab = super::Tab::Chat;
            self.talk.wake.ended = None;
            self.talk.card = None;
            self.talk.hands_free = Some(HandsFree {
                woken: true,
                follow_up: Some((Instant::now(), after_the_word)),
                greeting,
                ..HandsFree::new(Phase::Listening)
            });
        }
        if question {
            // what was asked is written down already: it is sent, and waiting goes on with the same microphone
            self.talk.wake.spare = Some(rec);
            if let Some(hf) = &mut self.talk.hands_free {
                hf.phase = Phase::Writing;
                hf.spoke = true;
            }
            self.hands_free_heard(rest, ctx);
        } else {
            // the word alone: the question is listened for on the same recording
            if let Some(hf) = &mut self.talk.hands_free {
                hf.spoke = talking;
                if talking {
                    hf.follow_up = None;
                }
            }
            self.talk.listening = Some(Listening {
                rec,
                purpose: Purpose::HandsFree,
                started: Instant::now(),
                samples: fresh,
                vad,
                voiced: talking,
                levels: Default::default(),
            });
        }
        ctx.request_repaint();
    }

    /// The check stops, and gives its microphone with what was said after the word (and when someone talks in it), for a
    /// conversation that listens for more to go on from.
    pub(super) fn take_check_heard(&mut self) -> Option<(capture::Recording, Vec<f32>, Vad, bool)> {
        let Check {
            rec,
            samples,
            word_end,
            mut vad,
            asking,
            writing,
            ..
        } = self.talk.wake.check.take()?;
        let fresh = rec.take();
        let now = vad.push(&fresh);
        let talking = vad.talking() || now == Heard::Began;
        // what was written down already is not kept: it is in the speech model's hands
        let mut heard = if writing.is_none() && asking {
            samples[word_end.min(samples.len())..].to_vec()
        } else {
            Vec::new()
        };
        heard.extend(fresh);
        Some((rec, heard, vad, talking))
    }

    /// What the check heard is being written down (for a test).
    #[cfg(test)]
    pub(super) fn check_is_written(&self) -> bool {
        self.talk
            .wake
            .check
            .as_ref()
            .is_some_and(|c| c.writing.is_some())
    }

    /// The check stops, and gives its microphone.
    pub(super) fn take_check_microphone(&mut self) -> Option<capture::Recording> {
        let check = self.talk.wake.check.take()?;
        Some(check.rec)
    }
}
