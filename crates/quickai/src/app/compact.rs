//! The room a conversation takes in the context (C223), for the chat here and on another computer alike:
//!
//! - what a request takes, reckoned from what the engine counted of the last one (`usage`), for the context chip of How
//!   it runs and for Auto-compact;
//! - Auto-compact (off until the person turns it on): once a request would take more of the context than the share the
//!   person chose (75% unless they chose otherwise), room is made before it is sent, between the steps of a long run of
//!   tool calls as well: first what the older tool calls gave is left out of what is sent (at once, and the chat still
//!   shows it); if that is not enough, the model writes a summary of the earlier turns, which it then reads in their
//!   place, and the last exchanges (or the last steps of a long one) stay whole. The same summary is written when the
//!   person asks (Summarize earlier messages, in the chat's ⋯), and when the engine refuses a request as too long;
//! - Continue, for an answer that was cut off;
//! - what the run the chat talks to says of itself (its engine, how long its context is, whether its model thinks),
//!   asked once of each run, through the port the chat uses: this computer's, or a tunnel's to another computer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError};
use eframe::egui;
use serde_json::{json, Value};

use super::chat::{self, ChatEvent, Dialect, Options, Turn};
use super::App;

/// The share of the context from which Auto-compact makes room, as the person can choose it (the rest is the reply's,
/// and the thinking's of a model that thinks).
pub(super) const ROOM_CHOICES: [u32; 7] = [50, 60, 70, 75, 80, 85, 90];
/// When Auto-compact makes room, what the last few tool calls gave stays whole: the model is likeliest to need it.
const RESULTS_KEPT: usize = 3;
/// What a tool gave in fewer characters than this is not worth leaving out.
const LEAVE_OUT_FROM: usize = 400;
/// From this share of the context on, a conversation is said to be nearly full while Auto-compact is off.
pub(super) const NEARLY_FULL: f64 = 0.9;
/// Continue is not asked for when a request would take this share of the context, with Auto-compact off: it would only
/// be refused.
const NO_ROOM: f64 = 0.97;
/// What a picture is reckoned to take before the engine counted one.
const PICTURE_TOKENS: u64 = 768;
/// What each message takes besides its words (the chat template's marks), in characters.
const MESSAGE_CHARS: usize = 16;
/// The longest a message and what a tool gave are put in the request for a summary: the beginning and the end of a
/// longer one, with how much was left out between them.
const LONGEST_MESSAGE: usize = 6000;
const LONGEST_TOOL_RESULT: usize = 2000;

/// What the model is asked, unseen, when the person presses Continue.
pub(super) const CONTINUE_ASK: &str = "Continue your last answer from exactly where it stopped. Do not repeat \
                                      what you already wrote, and do not say that you are continuing.";

/// What the model is asked, unseen, for a summary: after the turns it is to stand for, as a message of the person's.
/// The conversation stays a conversation (models know "summarize our conversation" well), and llama.cpp goes on from
/// what it read of it already.
pub(super) const SUMMARY_ASK: &str = "Before we go on: write a summary of our conversation so far (with the \
     summary of its earlier part, if you were given one), which you will read instead of the messages above. Keep \
     what I asked for, what was decided, what the tools gave that may still be needed, and every number, price, date \
     and name that may be needed later, exactly as given. If a task is under way, say what is done and what is left \
     to do. Write short points in the language of our conversation, with no introduction. Do not repeat the \
     messages, and add nothing that we did not say.";

/// What the last request took of the context, as the engine counted it: the conversation as it was sent with the words
/// of the reply after it, and the tokens a character of it came to, from which the next request is reckoned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Used {
    pub tokens: u64,
    pub per_char: f64,
}

impl Used {
    /// From the engine's count of what was sent (`prompt`), the pieces of the reply (about a token each) and the
    /// characters that were sent.
    pub fn counted(prompt: u64, reply_pieces: usize, chars: usize) -> Used {
        let per_char = if chars > 0 {
            (prompt as f64 / chars as f64).clamp(0.05, 4.0)
        } else {
            0.3
        };
        Used {
            tokens: prompt + reply_pieces as u64,
            per_char,
        }
    }
}

/// What the model reads in place of the first turns of a conversation once they were summarized to make room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub text: String,
    /// The turns it stands for: the first `upto`.
    pub upto: usize,
    /// About how many tokens those turns took, and the summary takes, when that was reckoned.
    pub before: Option<u64>,
    pub after: Option<u64>,
}

/// A summary being written: the request on its thread, what came of it so far, and what waits for it.
pub(super) struct Summarizing {
    rx: Receiver<ChatEvent>,
    cancel: Arc<AtomicBool>,
    pub started: Instant,
    /// The turns it is to stand for: the first `upto`, of which `messages` are new to a summary.
    pub upto: usize,
    pub messages: usize,
    text: String,
    before: u64,
    after: Option<u64>,
    /// The reply asked for waits for it.
    then_reply: bool,
}

impl Summarizing {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

/// What the run the chat talks to says of itself, and of which run (its port here, and the model).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RunFacts {
    pub port: u16,
    pub model: String,
    pub dialect: Dialect,
    /// The room of one request, in tokens.
    pub context: Option<u64>,
    /// Its model thinks before it answers, and can be told not to.
    pub thinks: bool,
    pub thinking_switch: bool,
    /// Its model reads pictures and hears sounds, as the engine said (C229): llama.cpp's `modalities`, Ollama's
    /// `capabilities`; `None` when it did not say.
    pub vision: Option<bool>,
    pub audio: Option<bool>,
    /// It was asked a second time (Ollama says the context of a model only once it is loaded).
    pub asked_again: bool,
}

/// The asking, on a thread of its own, and of which run.
pub(super) struct Probing {
    rx: Receiver<RunFacts>,
    port: u16,
    model: String,
}

/// The characters of what a request says: the system's word, each message, and each tool call with what came of it (a
/// picture is reckoned apart).
pub(super) fn request_chars<'a>(
    options: &Options,
    turns: impl IntoIterator<Item = &'a Turn>,
) -> usize {
    let system = chat::system_text(options.instructions.as_deref(), options.summary.as_deref())
        .map_or(0, |t| t.chars().count() + MESSAGE_CHARS);
    system + turns.into_iter().map(turn_chars).sum::<usize>()
}

fn turn_chars(t: &Turn) -> usize {
    MESSAGE_CHARS
        + t.text.chars().count()
        + t.calls
            .iter()
            .map(|c| {
                2 * MESSAGE_CHARS
                    + c.name.chars().count()
                    + c.arguments.chars().count()
                    + c.sent_answer().chars().count()
            })
            .sum::<usize>()
}

fn pictures<'a>(turns: impl IntoIterator<Item = &'a Turn>) -> usize {
    turns.into_iter().map(|t| t.pictures.len()).sum()
}

/// The person's message that the turns from `at` on answer, when they begin among the model's turns (a summary that
/// ends between the steps of a long run of tool calls): the model reads it again before them, so that what it reads
/// still begins with what it was asked.
pub(super) fn lead_of(turns: &[Turn], at: usize) -> Option<usize> {
    if !turns.get(at).is_some_and(|t| !t.from_person) {
        return None;
    }
    turns[..at].iter().rposition(|t| t.from_person)
}

/// The turns the model reads of those from `from` to `end`: led by the message they answer when they begin among the
/// model's turns (`lead_of`).
pub(super) fn read_from(turns: &[Turn], from: usize, end: usize) -> impl Iterator<Item = &Turn> {
    lead_of(turns, from)
        .map(|i| &turns[i])
        .into_iter()
        .chain(turns[from..end].iter())
}

/// What `chars` characters and `pictures` pictures are reckoned to take of the context, at `per_char` tokens a
/// character.
pub(super) fn reckon(chars: usize, pictures: usize, per_char: f64) -> u64 {
    (chars as f64 * per_char).ceil() as u64 + pictures as u64 * PICTURE_TOKENS
}

/// The tokens a character of `turns` is guessed to come to before the engine counted any: about one for three letters
/// of the Latin alphabet, more for the letters of other scripts.
pub(super) fn guess_per_char(turns: &[Turn]) -> f64 {
    let (mut ascii, mut other) = (0usize, 0usize);
    for c in turns.iter().flat_map(|t| t.text.chars()) {
        if c.is_ascii() {
            ascii += 1;
        } else {
            other += 1;
        }
    }
    match ascii + other {
        0 => 0.3,
        all => (ascii as f64 * 0.3 + other as f64 * 0.8) / all as f64,
    }
}

/// Where a summary of the turns from `from` on should end, by what the turns from one on take (`kept`, with the message
/// they answer when they begin among the model's turns) and what one request for a summary of the turns up to an end
/// takes (`asked`):
///
/// - before the person's message that begins the last two exchanges, or only the last when the two would take more than
///   half the context, so that the model reads them whole; never inside an earlier exchange (a reply and the tools it
///   used stay with the message they answer);
/// - inside the last exchange, between two of the model's turns (each with the tools it used), when that exchange alone
///   would take more than half the context, or there is no earlier one: a long run of tool calls after one message.
///   The last steps that fit in a quarter of the context stay whole (the last one at least), and the model reads the
///   message they answer again before them (`lead_of`);
/// - no further than one request for a summary can take, but with one turn at least.
///
/// `None` when there is nothing to summarize but what is kept whole.
pub(super) fn summary_end(
    turns: &[Turn],
    from: usize,
    context: u64,
    kept: impl Fn(usize) -> u64,
    asked: impl Fn(usize) -> u64,
) -> Option<usize> {
    let len = turns.len();
    let last = turns.iter().rposition(|t| t.from_person)?;
    // before a message of the person's, after the first that is summarized
    let wholes: Vec<usize> = (from + 1..len).filter(|&i| turns[i].from_person).collect();
    // between the model's turns of the last exchange, after its first
    let steps: Vec<usize> = ((last + 2).max(from + 1)..len).collect();
    let last_long = kept(last.max(from)) > context / 2;
    let mut end = if !steps.is_empty() && (last_long || wholes.is_empty()) {
        steps
            .iter()
            .copied()
            .find(|&i| kept(i) <= context / 4)
            .unwrap_or(len - 1)
    } else {
        let n = wholes.len();
        if n == 0 {
            return None;
        }
        if n >= 2 && kept(wholes[n - 2]) <= context / 2 {
            wholes[n - 2]
        } else {
            wholes[n - 1]
        }
    };
    // (the ends in order: every message of the person's comes before the steps of the last exchange)
    let ends: Vec<usize> = wholes.iter().chain(&steps).copied().collect();
    while asked(end) as f64 > context as f64 * 0.6 {
        match ends.iter().rev().find(|&&e| e < end) {
            Some(&earlier) => end = earlier,
            None => break,
        }
    }
    (end > from).then_some(end)
}

/// A text no longer than `most` characters: a longer one is its beginning and its end, with how much was left out.
fn shortened(text: &str, most: usize) -> String {
    let n = text.chars().count();
    if n <= most {
        return text.to_string();
    }
    let head: String = text.chars().take(most * 3 / 4).collect();
    let tail: String = text.chars().skip(n - most / 4).collect();
    let left_out = n - most * 3 / 4 - most / 4;
    format!("{head}\n[… {left_out} characters left out …]\n{tail}")
}

/// The turns as the request for a summary gives them: as the chat sent them, but with long messages and what tools gave
/// shortened, and pictures named instead of sent (a summary needs neither whole, and the request has to fit in the
/// context however long they were). The arguments of a call stay whole: the engine reads them as JSON.
fn for_summary<'a>(turns: impl IntoIterator<Item = &'a Turn>) -> Vec<Turn> {
    turns
        .into_iter()
        .map(|t| {
            let mut t = t.clone();
            t.text = shortened(&t.text, LONGEST_MESSAGE);
            if !t.pictures.is_empty() {
                let names: Vec<&str> = t.pictures.iter().map(|p| p.name.as_str()).collect();
                t.text
                    .push_str(&format!("\n(Pictures sent with it: {})", names.join(", ")));
                t.pictures.clear();
            }
            for c in &mut t.calls {
                // a picture or sound a tool gave is named where it was, never sent, and never written out (C229)
                if matches!(c.state, chat::CallState::Done(_)) {
                    c.state = chat::CallState::Done(c.answer());
                }
                c.media.clear();
                if let chat::CallState::Done(said) | chat::CallState::Failed(said) = &mut c.state {
                    *said = shortened(said, LONGEST_TOOL_RESULT);
                }
            }
            t
        })
        .collect()
}

/// How long a summary may be: a sixth of the context, between 256 and 2048 tokens.
fn summary_length(context: Option<u64>) -> u32 {
    context.map_or(1024, |c| (c / 6).clamp(256, 2048) as u32)
}

/// The options of the request for a summary: the chat's own (its instructions, and the summary there was, so that what
/// the engine read of them is read again from where it was), steadier, without thinking where the model can be told
/// so, and then no longer than a share of the context (a model that thinks all the same is given the room to).
fn summary_options(
    options: &Options,
    (thinks, switch): (bool, bool),
    context: Option<u64>,
) -> Options {
    // llama.cpp's templates that do not read `enable_thinking` pass it over: it is said to every model there
    let told = switch || options.dialect == Dialect::LlamaCpp;
    Options {
        temperature: Some(0.2),
        max_tokens: (switch || !thinks).then(|| summary_length(context)),
        thinking: told.then_some(false),
        ..options.clone()
    }
}

/// The request for a summary of `turns`: the conversation as the chat had it, then the ask.
pub(super) fn summary_request(
    model: &str,
    options: &Options,
    thinking: (bool, bool),
    turns: &[Turn],
    context: Option<u64>,
) -> Value {
    let mut asked = for_summary(turns);
    asked.push(Turn::said(true, SUMMARY_ASK));
    chat::request_body_with(
        model,
        &summary_options(options, thinking, context),
        &asked,
        None,
    )
}

/// What the chat says when a conversation does not fit in the context: with Auto-compact off, what makes room; on, that
/// the last messages alone are too long.
pub(super) fn too_long_words(context: Option<u64>, compacts: bool) -> String {
    let size = context
        .and_then(|c| i64::try_from(c).ok())
        .map(|c| format!(" ({} tokens)", chat::context_words(c)))
        .unwrap_or_default();
    if compacts {
        format!(
            "The conversation does not fit in the context{size}, even with the earlier messages summarized: the last \
             messages alone are too long. Choose a longer context in How it runs, or start a new chat."
        )
    } else {
        format!(
            "The conversation no longer fits in the context{size}. Turn on Auto-compact in How it runs to make room, \
             choose a longer context, or start a new chat."
        )
    }
}

/// A number of tokens in a few characters: `800`, `2.8K`, `12K`.
pub(super) fn tokens_words(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=9_949 => format!("{:.1}K", n as f64 / 1000.0),
        _ => format!("{}K", (n as f64 / 1000.0).round() as u64),
    }
}

/// Asks the run on `port` what it is: llama.cpp's server says its context and its chat template (`/props`), Ollama the
/// context of the model it loaded (`/api/ps`) and whether it thinks (`/api/show`); another server says nothing of these.
pub(super) fn probe(port: u16, model: &str) -> RunFacts {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    let base = format!("http://127.0.0.1:{port}");
    let read = |response: Result<ureq::http::Response<ureq::Body>, ureq::Error>| -> Option<Value> {
        let response = response.ok()?;
        if !response.status().is_success() {
            return None;
        }
        serde_json::from_reader(response.into_body().into_reader()).ok()
    };
    let mut facts = RunFacts {
        port,
        model: model.to_string(),
        ..RunFacts::default()
    };
    if let Some(props) = read(agent.get(format!("{base}/props")).call())
        .filter(|p| p.get("default_generation_settings").is_some())
    {
        facts.dialect = Dialect::LlamaCpp;
        facts.context = props
            .pointer("/default_generation_settings/n_ctx")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0);
        let template = props
            .get("chat_template")
            .and_then(Value::as_str)
            .unwrap_or_default();
        (facts.thinks, facts.thinking_switch) = quickai_core::gguf::template_thinking(template);
        // what the model takes besides text (a projector that sees, or hears)
        facts.vision = props.pointer("/modalities/vision").and_then(Value::as_bool);
        facts.audio = props.pointer("/modalities/audio").and_then(Value::as_bool);
        return facts;
    }
    if let Some(ps) =
        read(agent.get(format!("{base}/api/ps")).call()).filter(|p| p.get("models").is_some())
    {
        facts.dialect = Dialect::Ollama;
        let loaded = ps["models"].as_array().cloned().unwrap_or_default();
        let named = |m: &&Value| {
            ["name", "model"]
                .iter()
                .any(|k| m.get(*k).and_then(Value::as_str) == Some(model))
        };
        let entry = loaded.iter().find(named).or(match loaded.as_slice() {
            [only] => Some(only),
            _ => None,
        });
        facts.context = entry
            .and_then(|m| m.get("context_length"))
            .and_then(Value::as_u64)
            .filter(|n| *n > 0);
        let shown = read(
            agent
                .post(format!("{base}/api/show"))
                .header("Content-Type", "application/json")
                .send(json!({ "model": model }).to_string()),
        );
        let capabilities = shown
            .as_ref()
            .and_then(|s| s.get("capabilities"))
            .and_then(Value::as_array);
        let can = |what: &str| capabilities.is_some_and(|c| c.iter().any(|v| v == what));
        facts.thinks = can("thinking");
        facts.thinking_switch = facts.thinks;
        if capabilities.is_some() {
            facts.vision = Some(can("vision"));
            facts.audio = Some(can("audio"));
        }
    }
    facts
}

impl App {
    /// What the run the chat talks to said of itself, when it was asked of this run.
    pub(super) fn run_facts_now(&self) -> Option<&RunFacts> {
        let (port, model) = self.chat_target()?;
        self.chat
            .run_facts
            .as_ref()
            .filter(|f| f.port == port && f.model == model)
    }

    /// The room of one request of the run the chat talks to: as its engine said it, else as it was started with.
    pub(super) fn chat_context(&self) -> Option<u64> {
        self.run_facts_now()
            .and_then(|f| f.context)
            .or_else(|| {
                self.values
                    .int("ctx_size")
                    .and_then(|n| u64::try_from(n).ok())
            })
            .filter(|n| *n > 0)
    }

    /// How the engine of the run is told what the API has no word for: as it answered, else by the engine chosen.
    pub(super) fn chat_dialect(&self) -> Dialect {
        if let Some(f) = self.run_facts_now().filter(|f| f.dialect != Dialect::Other) {
            return f.dialect;
        }
        match self.engine.as_str() {
            "llamacpp" => Dialect::LlamaCpp,
            "ollama" => Dialect::Ollama,
            _ => Dialect::Other,
        }
    }

    /// Whether the model the chat talks to thinks before its answers, and whether it can be told not to: as its run
    /// said, else as the selected model's file (or the engine's list of models) says.
    pub(super) fn chat_thinking(&self) -> (bool, bool) {
        if let Some(f) = self.run_facts_now() {
            return (f.thinks, f.thinking_switch);
        }
        if self.setup_in_use().is_some() {
            return (false, false);
        }
        let facts = self
            .model_facts()
            .filter(|_| self.remote_in_use().is_none())
            .map(|f| (f.thinks, f.thinking_switch))
            .unwrap_or_default();
        let listed = self
            .models
            .get(self.selected)
            .is_some_and(|m| m.note.split(", ").any(|w| w == "thinking"));
        (facts.0 || listed, facts.1 || listed)
    }

    /// Whether the model is told to think, as the Thinking switch shows it: as the person chose, else as it starts.
    pub(super) fn thinking_on(&self) -> bool {
        self.stored
            .thinking()
            .unwrap_or_else(|| !self.starts_without_thinking())
    }

    /// What the next request is asked with: what the person set, the summary, and whether the model is to think
    /// (only once the person chose, and only for a model that can be told).
    pub(super) fn reply_options(&self) -> Options {
        let (_, switch) = self.chat_thinking();
        let mut options = Options {
            thinking: self.stored.thinking().filter(|_| switch),
            dialect: self.chat_dialect(),
            tool_media: self.tool_media_policy(),
            // its thinking went in circles since the person's message: the answers until the next are without (C235)
            no_thought: self.chat.circled,
            ..self.chat.options()
        };
        let thinks = !options.no_thought
            && options
                .thinking
                .unwrap_or_else(|| self.chat_thinking().0 && self.thinking_on());
        options.sampling = self.reply_sampling(thinks);
        if options.no_thought {
            options.sampling = Some(
                options
                    .sampling
                    .unwrap_or_default()
                    .at_least_penalty(super::circles::AGAIN_PENALTY),
            );
        }
        // a conversation the wake word started is spoken: answers that suit being read, and the end mark (C231)
        if let Some(note) = self.spoken_note() {
            options.instructions = Some(match options.instructions.take() {
                Some(own) => format!("{own}\n\n{note}"),
                None => note,
            });
        }
        options
    }

    /// Which of the pictures and sounds tools gave go to the model the chat talks to (C229): of the kinds it takes, of
    /// the newest tool calls, as many as the settings say.
    pub(super) fn tool_media_policy(&self) -> chat::MediaPolicy {
        chat::MediaPolicy {
            pictures: self.chat_reads_pictures(),
            sounds: self.chat_hears(),
            keep: self.stored.tool_media_kept(),
        }
    }

    /// Whether the model the chat talks to reads pictures (C229): as its run said (llama.cpp's projector, Ollama's
    /// `vision`), else as the model's file or the engine's list of models says.
    pub(super) fn chat_reads_pictures(&self) -> bool {
        self.run_facts_now()
            .and_then(|f| f.vision)
            .unwrap_or_else(|| self.model_sees_pictures())
    }

    /// Whether the model the chat talks to hears sounds (C229): only when its run said so.
    pub(super) fn chat_hears(&self) -> bool {
        self.run_facts_now().and_then(|f| f.audio).unwrap_or(false)
    }

    /// What the request for the next reply is reckoned to take of the context: at what the engine counted a character
    /// of the last one to come to, or as guessed before it counted any.
    pub(super) fn reckon_next(&self) -> u64 {
        let options = self.reply_options();
        let turns = &self.chat.turns;
        let from = self.chat.summarized_upto();
        let read = || read_from(turns, from, turns.len());
        let mut chars = request_chars(&options, read());
        if self.chat.continuing {
            chars += MESSAGE_CHARS + CONTINUE_ASK.len();
        }
        let per_char = self
            .chat
            .used
            .map_or_else(|| guess_per_char(&turns[from..]), |u| u.per_char);
        let read_turns: Vec<&Turn> = read().collect();
        let sent = pictures(read()) + chat::media_sent(&read_turns, &options.tool_media);
        reckon(chars, sent, per_char)
    }

    /// Whether the next request would take more of the context than the share from which Auto-compact makes room.
    pub(super) fn needs_room(&self) -> bool {
        let share = f64::from(self.stored.auto_compact_at()) / 100.0;
        self.chat_context()
            .is_some_and(|c| self.reckon_next() as f64 > c as f64 * share)
    }

    /// Whether there are turns to summarize beyond those kept whole and those summarized already: an exchange before the
    /// last, or steps of the last one before its last (`summary_end`).
    pub(super) fn can_summarize(&self) -> bool {
        let turns = &self.chat.turns;
        let from = self.chat.summarized_upto();
        let wholes = turns.iter().skip(from + 1).any(|t| t.from_person);
        let steps = turns
            .iter()
            .rposition(|t| t.from_person)
            .is_some_and(|last| turns.len() > (last + 2).max(from + 1));
        wholes || steps
    }

    /// The context chip says at once what the conversation now takes, once room was made.
    fn reckon_room(&mut self) {
        let now = self.reckon_next();
        if let Some(used) = self.chat.used.as_mut() {
            used.tokens = now;
        }
    }

    /// Leaves out of what is sent what the older tool calls of the turns the model reads gave (all but the last
    /// `RESULTS_KEPT`, and only the long): the first way Auto-compact makes room, at once and without asking the model.
    /// The chat still shows what they gave, with a grey (i). Whether any was left out.
    pub(super) fn leave_out_results(&mut self) -> bool {
        let from = self.chat.summarized_upto();
        let calls: Vec<&mut chat::ToolCall> = self.chat.turns[from..]
            .iter_mut()
            .flat_map(|t| t.calls.iter_mut())
            .collect();
        let older = calls.len().saturating_sub(RESULTS_KEPT);
        let mut any = false;
        for c in calls.into_iter().take(older) {
            let long = matches!(
                c.state,
                chat::CallState::Done(_) | chat::CallState::Failed(_)
            ) && c.answer().chars().count() >= LEAVE_OUT_FROM;
            if long && !c.left_out {
                c.left_out = true;
                any = true;
            }
        }
        if any {
            self.reckon_room();
        }
        any
    }

    /// With Auto-compact on, makes room before a request that would take more of the context than the share chosen,
    /// between the steps of a long run of tool calls as well: what older tool calls gave is left out, and when that is
    /// not enough (and `may_summarize`) the model summarizes the earlier turns. Whether the request waits for that
    /// summary.
    pub(super) fn make_room(&mut self, ctx: &egui::Context, may_summarize: bool) -> bool {
        if !self.stored.auto_compact() || !self.needs_room() {
            return false;
        }
        if self.leave_out_results() && !self.needs_room() {
            return false;
        }
        may_summarize && self.start_summary(ctx, true)
    }

    /// Starts writing the summary of the earlier turns (and of the summary there was), the reply waiting for it when
    /// `then_reply`; `false` when there is nothing to summarize, or nothing runs.
    pub(super) fn start_summary(&mut self, ctx: &egui::Context, then_reply: bool) -> bool {
        let Some((port, model)) = self.chat_target() else {
            return false;
        };
        let from = self.chat.summarized_upto();
        let context = self.chat_context();
        let room = context.unwrap_or(u64::MAX / 4);
        let per_char = self
            .chat
            .used
            .map_or_else(|| guess_per_char(&self.chat.turns), |u| u.per_char);
        let options = self.reply_options();
        let thinking = self.chat_thinking();
        let asked_options = summary_options(&options, thinking, context);
        let previous = self
            .chat
            .summary
            .as_ref()
            .map_or(0, |s| s.text.chars().count());
        let turns = &self.chat.turns;
        let kept = |at: usize| {
            let read = || read_from(turns, at, turns.len());
            reckon(read().map(turn_chars).sum(), pictures(read()), per_char)
        };
        let asked = |end: usize| {
            let chars = request_chars(&asked_options, &for_summary(read_from(turns, from, end)))
                + MESSAGE_CHARS
                + SUMMARY_ASK.len();
            reckon(chars, 0, per_char)
        };
        let Some(end) = summary_end(turns, from, room, kept, asked) else {
            return false;
        };
        let before = reckon(
            previous + turns[from..end].iter().map(turn_chars).sum::<usize>(),
            pictures(&turns[from..end]),
            per_char,
        );
        let read: Vec<Turn> = read_from(turns, from, end).cloned().collect();
        let body = summary_request(&model, &options, thinking, &read, context);
        let wake = ctx.clone();
        let (rx, cancel) = chat::spawn_request(
            move || wake.request_repaint(),
            move |stop, send| chat::stream_reply_retried(port, &body, stop, send),
        );
        self.chat.summarizing = Some(Summarizing {
            rx,
            cancel,
            started: Instant::now(),
            upto: end,
            messages: end - from,
            text: String::new(),
            before,
            after: None,
            then_reply,
        });
        self.chat.error = None;
        self.chat.notice = None;
        self.chat.room_note = None;
        true
    }

    /// Summarize earlier messages, in the chat's ⋯: the summary is written now, whether Auto-compact is on or not.
    pub(super) fn summarize_now(&mut self, ctx: &egui::Context) {
        if self.chat.replying() || !self.chat_running() || !self.can_summarize() {
            return;
        }
        if !self.start_summary(ctx, false) {
            self.chat.notice = Some("There is nothing earlier to summarize yet.".to_string());
        }
    }

    /// Continue, under an answer that was cut off: the model is asked to go on with it, after a summary that makes room
    /// when Auto-compact is on. With it off and no room left, what makes room is said instead.
    pub(super) fn continue_reply(&mut self, ctx: &egui::Context) {
        // an answer the full context cut off goes on only after earlier messages make room
        let room_to_make = !self.chat.cut_by_context || self.can_summarize();
        if self.chat.replying() || !self.chat.cut_off || !room_to_make || !self.chat_running() {
            return;
        }
        if !self.chat.turns.last().is_some_and(|t| !t.from_person) {
            return;
        }
        self.chat.continuing = true;
        let full = self
            .chat_context()
            .is_some_and(|c| self.reckon_next() as f64 >= c as f64 * NO_ROOM);
        if full && !self.stored.auto_compact() {
            self.chat.continuing = false;
            self.chat.notice = Some(
                "There is no room left in the context to go on. Turn on Auto-compact in How it runs, or choose \
                 Summarize earlier messages in ⋯, then Continue."
                    .to_string(),
            );
            return;
        }
        self.chat.retried = false;
        self.chat.notice = None;
        self.ask_for_reply(ctx);
    }

    /// The engine said how long its context is (in a request it refused as too long): the run's facts say so from now.
    pub(super) fn note_context(&mut self, n: u64) {
        let Some((port, model)) = self.chat_target() else {
            return;
        };
        if let Some(f) = self
            .chat
            .run_facts
            .as_mut()
            .filter(|f| f.port == port && f.model == model)
        {
            f.context = Some(n);
        }
    }

    /// Each frame: what the run said of itself, the summary as it comes and what waits for it, and a request refused as
    /// too long, which is made room for and asked again once.
    pub(super) fn poll_capabilities(&mut self, ctx: &egui::Context) {
        self.probe_run(ctx);
        // a reply whose thinking went in circles, asked for again without it (C235): what it thought stays shown
        if let Some((thought, secs)) = self.chat.again.take() {
            self.ask_for_reply(ctx);
            if let Some(last) = self.chat.turns.last_mut().filter(|t| !t.from_person) {
                last.thought = thought;
                last.thought_secs = secs;
            }
            self.chat.notice = Some(
                match self.chat_dialect() {
                    Dialect::Other => super::chat::THINKING_CIRCLED_ASKED_AGAIN,
                    _ => super::chat::THINKING_CIRCLED,
                }
                .to_string(),
            );
        }
        if std::mem::take(&mut self.chat.too_long) {
            if self.leave_out_results() {
                // asked again with what older tools gave left out; refused again, the summary is tried
                self.ask_for_reply(ctx);
            } else {
                self.chat.retried = true;
                if !self.start_summary(ctx, true) {
                    self.chat.continuing = false;
                    self.chat.error = Some(too_long_words(self.chat_context(), true));
                }
            }
        }
        let Some(summarizing) = self.chat.summarizing.as_mut() else {
            return;
        };
        let mut outcome: Option<Result<(), String>> = None;
        while let Ok(event) = summarizing.rx.try_recv() {
            match event {
                ChatEvent::Text(piece) => summarizing.text.push_str(&piece),
                ChatEvent::Usage { completion, .. } => summarizing.after = Some(completion),
                ChatEvent::Done => outcome = Some(Ok(())),
                ChatEvent::Failed(why) | ChatEvent::TooLong { why, .. } => outcome = Some(Err(why)),
                _ => {}
            }
        }
        let Some(outcome) = outcome else {
            return;
        };
        let Some(done) = self.chat.summarizing.take() else {
            return;
        };
        let text = done.text.trim().to_string();
        match outcome {
            Ok(()) if !text.is_empty() => {
                self.chat.summary = Some(Summary {
                    text,
                    upto: done.upto,
                    before: Some(done.before),
                    after: done.after,
                });
                self.chat.summary_edit = None;
                self.reckon_room();
                self.keep_conversation();
                if done.then_reply {
                    // the room is made: the request is not summarized again before it is sent
                    self.chat.room_made = true;
                    self.ask_for_reply(ctx);
                }
            }
            Ok(()) => {
                self.chat.continuing = false;
                self.chat.error = Some(
                    "The model wrote no summary of the earlier messages. Try again, or start a new chat.".to_string(),
                );
            }
            Err(why) => {
                self.chat.continuing = false;
                self.chat.error = Some(format!(
                    "The earlier messages could not be summarized: {why}"
                ));
            }
        }
    }

    /// Asks the run the chat talks to what it is, once for each run: this computer's, or one on another computer through
    /// its tunnel. A run that stops is forgotten, so that one started again (with another context) is asked again.
    fn probe_run(&mut self, ctx: &egui::Context) {
        if let Some(probing) = &self.chat.probing {
            match probing.rx.try_recv() {
                Ok(facts) => {
                    self.chat.run_facts = Some(facts);
                    self.chat.probing = None;
                }
                Err(TryRecvError::Disconnected) => {
                    // nothing was said: the run is taken for one that says nothing, and not asked again
                    self.chat.run_facts = Some(RunFacts {
                        port: probing.port,
                        model: probing.model.clone(),
                        ..RunFacts::default()
                    });
                    self.chat.probing = None;
                }
                Err(TryRecvError::Empty) => return,
            }
        }
        if !self.chat_running() {
            self.chat.run_facts = None;
            return;
        }
        let Some((port, model)) = self.chat_target() else {
            return;
        };
        let known = self.run_facts_now().cloned();
        // Ollama says the context of a model once it is loaded: asked again after the first reply, if it had not
        let again = known.as_ref().is_some_and(|f| {
            f.dialect == Dialect::Ollama
                && f.context.is_none()
                && !f.asked_again
                && self.chat.used.is_some()
        });
        if known.is_some() && !again {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let wake = ctx.clone();
        let asked = model.clone();
        std::thread::spawn(move || {
            let mut facts = probe(port, &asked);
            facts.asked_again = again;
            let _ = tx.send(facts);
            wake.request_repaint();
        });
        self.chat.probing = Some(Probing { rx, port, model });
    }

    /// Writes down the share of the context from which Auto-compact makes room (beside its switch).
    pub(super) fn set_auto_compact_at(&mut self, percent: u32) {
        let mut stored = self.settings_now();
        stored.set_auto_compact_at(percent);
        self.write_settings(&stored);
        self.stored = stored;
    }

    /// Writes down a capability the person switched (How it runs, Capabilities).
    pub(super) fn set_capability(&mut self, which: Capability, on: bool) {
        let mut stored = self.settings_now();
        match which {
            Capability::AutoCompact => stored.set_auto_compact(on),
            Capability::Thinking => stored.set_thinking(Some(on)),
            Capability::ShowThinking => stored.set_show_thinking(on),
        }
        self.write_settings(&stored);
        self.stored = stored;
        if which == Capability::AutoCompact && on {
            self.chat.room_note = None;
        }
    }
}

/// The capabilities of the chat, each a switch in How it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Capability {
    AutoCompact,
    Thinking,
    ShowThinking,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exchange(n: usize) -> Vec<Turn> {
        (0..n)
            .flat_map(|i| {
                [
                    Turn::said(true, format!("question {i}")),
                    Turn::said(false, format!("answer {i}")),
                ]
            })
            .collect()
    }

    /// The summary ends before the last two exchanges, which the model reads whole; before the last alone when the two
    /// take more than half the context; and never inside an exchange. Nothing is summarized of fewer than two.
    #[test]
    fn a_summary_ends_where_the_last_exchanges_kept_whole_begin() {
        let turns = exchange(5);
        let small = |_| 10;
        assert_eq!(summary_end(&turns, 0, 1000, small, small), Some(6));
        // the two last exchanges would take more than half the context: only the last is kept
        let big_from = |at: usize| if at <= 6 { 600 } else { 300 };
        assert_eq!(summary_end(&turns, 0, 1000, big_from, small), Some(8));
        // from a summary there was (of the first two exchanges) on
        assert_eq!(summary_end(&turns, 4, 1000, small, small), Some(6));
        assert_eq!(summary_end(&turns, 6, 1000, small, small), Some(8));
        assert_eq!(summary_end(&turns, 8, 1000, small, small), None);
        assert_eq!(summary_end(&exchange(1), 0, 1000, small, small), None);
        // a reply that used tools stays with the message it answers: the end is at a message of the person's
        let mut tools = exchange(3);
        tools.insert(3, Turn::said(false, "asked for a tool"));
        let end = summary_end(&tools, 0, 1000, small, small).unwrap();
        assert!(tools[end].from_person, "{end}");
        // a summary request that would take too much of the context ends earlier, but takes one exchange at least
        let asked = |end: usize| end as u64 * 100;
        assert_eq!(summary_end(&turns, 0, 1000, small, asked), Some(6));
        let asked = |end: usize| end as u64 * 200;
        assert_eq!(summary_end(&turns, 0, 1000, small, asked), Some(2));
        let huge = |_| 10_000;
        assert_eq!(summary_end(&turns, 0, 1000, small, huge), Some(2));
    }

    /// A long run of tool calls after one message (C227): the summary ends between the model's turns, so that the last
    /// steps that fit in a quarter of the context stay whole (the last one at least) and the model reads the message
    /// again before them; an exchange before it is summarized with the steps; a short one stays whole.
    #[test]
    fn a_long_run_of_tool_calls_is_summarized_between_its_steps() {
        let mut turns = vec![Turn::said(true, "go")];
        turns.extend((0..10).map(|i| Turn::said(false, format!("step {i}"))));
        // each step takes 50, and the message read again before the steps kept 20
        let kept = |at: usize| (11 - at) as u64 * 50 + if at > 0 { 20 } else { 0 };
        let small = |_| 10;
        assert_eq!(summary_end(&turns, 0, 1000, kept, small), Some(7));
        assert_eq!(lead_of(&turns, 7), Some(0));
        let read: Vec<&str> = read_from(&turns, 7, turns.len())
            .map(|t| t.text.as_str())
            .collect();
        assert_eq!(read, ["go", "step 6", "step 7", "step 8", "step 9"]);
        // from that summary on, the next ends further on
        assert_eq!(summary_end(&turns, 7, 1000, kept, small), Some(8));
        // the last step alone takes more than a quarter: it is kept, and the rest summarized
        let big = |at: usize| (11 - at) as u64 * 400;
        assert_eq!(summary_end(&turns, 0, 1000, big, small), Some(10));
        // a request for the summary that would take too much ends it earlier, but with one turn at least
        let asked = |end: usize| end as u64 * 100;
        assert_eq!(summary_end(&turns, 0, 1000, kept, asked), Some(6));
        let huge = |_| 10_000;
        assert_eq!(summary_end(&turns, 0, 1000, kept, huge), Some(2));
        // a message and its first reply alone: nothing to summarize
        assert_eq!(summary_end(&turns[..2], 0, 1000, kept, small), None);
        // with an exchange before it: the long run is summarized between its steps, with the exchange before
        let mut both = exchange(1);
        both.extend(turns.iter().cloned());
        let kept = |at: usize| (13 - at) as u64 * 50 + if at > 2 { 20 } else { 0 };
        assert_eq!(summary_end(&both, 0, 1000, kept, small), Some(9));
        assert_eq!(lead_of(&both, 9), Some(2));
        assert_eq!((lead_of(&both, 2), lead_of(&both, 0)), (None, None));
        // and when it is short, the exchange before is summarized whole
        assert_eq!(summary_end(&both, 0, 1000, small, small), Some(2));
    }

    /// The request for a summary gives the conversation as the chat had it (its instructions and the summary there was,
    /// long texts and what tools gave shortened, pictures named), then asks for the summary as the person; without
    /// thinking where the engine can be told, and with a length only where thinking cannot take it.
    #[test]
    fn the_request_for_a_summary_is_the_conversation_and_the_ask() {
        let mut turns = exchange(2);
        turns[0].text = format!("{}{}", "a".repeat(5000), "b".repeat(3000));
        turns[0].pictures.push(chat::Picture {
            name: "plot.png".into(),
            mime: "image/png".into(),
            base64: "AAAA".into(),
            preview: chat::Preview::default(),
        });
        turns[1].calls.push(chat::ToolCall {
            id: "c".into(),
            name: "files_read".into(),
            server: "files".into(),
            tool: "read".into(),
            arguments: "{\"path\":\"budget.xlsx\"}".into(),
            state: chat::CallState::Done("x".repeat(9000)),
            open: false,
            ticket: None,
            left_out: false,
            media: Vec::new(),
        });
        let options = Options {
            instructions: Some("Answer briefly.".into()),
            summary: Some("- Earlier: a garden.".into()),
            dialect: Dialect::LlamaCpp,
            ..Options::default()
        };
        let body = summary_request("qwen", &options, (true, true), &turns, Some(65_536));
        let messages = body["messages"].as_array().unwrap();
        // the instructions and the summary there was, as every request has them
        let system = messages[0]["content"].as_str().unwrap();
        assert!(
            system.starts_with("Answer briefly.") && system.ends_with("- Earlier: a garden."),
            "{system}"
        );
        let first = messages[1]["content"].as_array().map_or_else(
            || messages[1]["content"].as_str().unwrap().to_string(),
            |parts| parts[0]["text"].as_str().unwrap().to_string(),
        );
        assert!(
            first.contains("characters left out") && first.contains("bbbb"),
            "long texts are shortened"
        );
        assert!(
            first.ends_with("(Pictures sent with it: plot.png)"),
            "pictures are named: {first}"
        );
        assert!(!body.to_string().contains("AAAA"), "and not sent");
        let call = &messages[2]["tool_calls"][0]["function"]["arguments"];
        assert_eq!(
            call, "{\"path\":\"budget.xlsx\"}",
            "the arguments stay whole"
        );
        let result = messages[3]["content"].as_str().unwrap();
        assert!(
            result.contains("characters left out") && result.chars().count() < 2100,
            "{}",
            result.len()
        );
        let last = messages.last().unwrap();
        assert_eq!(
            (last["role"].as_str(), last["content"].as_str()),
            (Some("user"), Some(SUMMARY_ASK))
        );
        assert_eq!(
            body["chat_template_kwargs"],
            json!({"enable_thinking": false})
        );
        assert_eq!(body["max_tokens"], json!(2048));
        assert_eq!(body["temperature"], json!(0.2));
        assert!(body.get("tools").is_none());
        // Ollama is told only of a model that thinks; a model that cannot be told is given the room to think
        let ollama = Options {
            dialect: Dialect::Ollama,
            ..Options::default()
        };
        let thinks = summary_request("q", &ollama, (true, true), &turns, Some(8192));
        assert_eq!(thinks["reasoning_effort"], json!("none"));
        assert_eq!(thinks["max_tokens"], json!(1365));
        let plain = summary_request("q", &ollama, (false, false), &turns, None);
        assert!(plain.get("reasoning_effort").is_none());
        assert_eq!(plain["max_tokens"], json!(1024));
        let other = Options {
            dialect: Dialect::Other,
            ..Options::default()
        };
        let always = summary_request("r1", &other, (true, false), &turns, Some(4096));
        assert!(always.get("max_tokens").is_none() && always.get("chat_template_kwargs").is_none());
    }

    /// What a request takes is reckoned at what the engine counted a character to come to; before it counted any,
    /// other scripts than the Latin one are reckoned at more a character.
    #[test]
    fn what_a_request_takes_is_reckoned_from_what_the_engine_counted() {
        let used = Used::counted(3000, 120, 10_000);
        assert_eq!(used.tokens, 3120);
        assert!((used.per_char - 0.3).abs() < 1e-9);
        assert_eq!(reckon(1000, 0, used.per_char), 300);
        assert_eq!(reckon(1000, 2, 0.3), 300 + 2 * PICTURE_TOKENS);
        let latin = [Turn::said(true, "a garden plan")];
        let malayalam = [Turn::said(true, "മലയാളം")];
        assert!(guess_per_char(&malayalam) > 2.0 * guess_per_char(&latin));
        let options = Options {
            summary: Some("- a summary".into()),
            ..Options::default()
        };
        assert!(request_chars(&options, &latin) > request_chars(&Options::default(), &latin));
        assert_eq!(tokens_words(800), "800");
        assert_eq!(tokens_words(2840), "2.8K");
        assert_eq!(tokens_words(12_345), "12K");
    }

    /// The run is asked what it is: llama.cpp by its `/props` (the room of a request and the chat template), Ollama by
    /// `/api/ps` (the context of the model loaded) and `/api/show` (whether it thinks); another server says nothing.
    #[test]
    fn a_run_says_its_engine_its_context_and_whether_its_model_thinks() {
        use crate::testkit::fake_ollama::FakeOllama;
        let fake = FakeOllama::start();
        fake.add_model("qwen3:4b", 2_500_000_000);
        let facts = probe(fake.port(), "qwen3:4b");
        assert_eq!(facts.dialect, Dialect::Ollama);
        assert_eq!(facts.port, fake.port());
        assert_eq!(
            facts.context, None,
            "Ollama says it once the model is loaded"
        );
        // a request loads it
        let _ = ureq::post(format!(
            "http://127.0.0.1:{}/v1/chat/completions",
            fake.port()
        ))
        .send(
            json!({"model": "qwen3:4b", "messages": [{"role": "user", "content": "Hi"}]})
                .to_string(),
        );
        assert_eq!(probe(fake.port(), "qwen3:4b").context, Some(4096));
        // a port nothing listens on says nothing
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        assert_eq!(probe(port, "m").dialect, Dialect::Other);
    }

    /// I74 (C229): the run says whether its model reads pictures and hears sounds: llama.cpp in `modalities` (its
    /// projector), Ollama in the model's `capabilities`; a server that says neither leaves it unknown.
    #[test]
    fn p3_i74_a_run_says_whether_its_model_reads_pictures_and_hears_sounds() {
        use crate::testkit::fake_ollama::FakeOllama;
        use crate::testkit::mini_http::MiniServer;
        let llama = MiniServer::start(None, |req, resp| match req.path.as_str() {
            "/props" => resp.json(
                200,
                &json!({"default_generation_settings": {"n_ctx": 8192}, "chat_template": "",
                    "modalities": {"vision": true, "audio": false}}),
                "application/json",
            ),
            _ => resp.json(404, &json!({}), "application/json"),
        })
        .unwrap();
        let facts = probe(llama.port(), "m");
        assert_eq!(facts.dialect, Dialect::LlamaCpp);
        assert_eq!((facts.vision, facts.audio), (Some(true), Some(false)));

        let ollama = FakeOllama::start();
        ollama.add_model("qwen3:4b", 2_500_000_000);
        ollama.add_model("omni:3b", 2_500_000_000);
        ollama.set_capabilities("omni:3b", &["completion", "vision", "audio"]);
        let _ = ureq::post(format!(
            "http://127.0.0.1:{}/v1/chat/completions",
            ollama.port()
        ))
        .send(
            json!({"model": "omni:3b", "messages": [{"role": "user", "content": "Hi"}]})
                .to_string(),
        );
        let omni = probe(ollama.port(), "omni:3b");
        assert_eq!((omni.vision, omni.audio), (Some(true), Some(true)));
        let plain = probe(ollama.port(), "qwen3:4b");
        assert_eq!((plain.vision, plain.audio), (Some(false), Some(false)));
        // a server of the API that says neither
        let other = MiniServer::start(None, |_, resp| {
            resp.json(404, &json!({}), "application/json")
        })
        .unwrap();
        let facts = probe(other.port(), "m");
        assert_eq!((facts.vision, facts.audio), (None, None));
    }
}
