//! What a chat with a model says to its engine and reads back, the same for every QuickAI that chats: the desktop's
//! window and the phone's app (C235 and after).
//!
//! - **How a model's words are picked** (`Sampling`): its makers' values, put into a request of the OpenAI chat API.
//! - **Whether it is to think**, in each engine's own words (`thinking_words`, `no_thought_words`).
//! - **A guard against a model that goes in circles** (`circling`): thinking or an answer that says the same again and
//!   again without end.

use std::collections::HashSet;

use crate::doc::catalog::SamplingDoc;

/// How a model's next word is picked; `None` leaves a value to the engine.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sampling {
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub top_k: Option<u32>,
    pub min_p: Option<f32>,
    pub presence_penalty: Option<f32>,
    pub repeat_penalty: Option<f32>,
}

impl From<SamplingDoc> for Sampling {
    fn from(d: SamplingDoc) -> Sampling {
        Sampling {
            temperature: d.temperature,
            top_p: d.top_p,
            top_k: d.top_k,
            min_p: d.min_p,
            presence_penalty: d.presence_penalty,
            repeat_penalty: d.repeat_penalty,
        }
    }
}

impl Sampling {
    /// Puts the values into a request of the OpenAI chat API (llama-server and Ollama read `top_k`, `min_p` and
    /// `repeat_penalty` too; a server that does not passes them over).
    pub fn put(&self, body: &mut serde_json::Value) {
        let round = |v: f32| serde_json::json!((f64::from(v) * 100.0).round() / 100.0);
        if let Some(v) = self.temperature {
            body["temperature"] = round(v);
        }
        if let Some(v) = self.top_p {
            body["top_p"] = round(v);
        }
        if let Some(v) = self.top_k {
            body["top_k"] = serde_json::json!(v);
        }
        if let Some(v) = self.min_p {
            body["min_p"] = round(v);
        }
        if let Some(v) = self.presence_penalty {
            body["presence_penalty"] = round(v);
        }
        if let Some(v) = self.repeat_penalty {
            body["repeat_penalty"] = round(v);
        }
    }

    /// The values in words, as the chat's options say them (`temperature 1, top-p 0.95, top-k 20`).
    pub fn words(&self) -> String {
        let n = |v: f32| {
            let s = format!("{v:.2}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        let mut said = Vec::new();
        if let Some(v) = self.temperature {
            said.push(format!("temperature {}", n(v)));
        }
        if let Some(v) = self.top_p {
            said.push(format!("top-p {}", n(v)));
        }
        if let Some(v) = self.top_k {
            said.push(format!("top-k {v}"));
        }
        if let Some(v) = self.min_p {
            said.push(format!("min-p {}", n(v)));
        }
        if let Some(v) = self.presence_penalty {
            said.push(format!("presence penalty {}", n(v)));
        }
        if let Some(v) = self.repeat_penalty {
            said.push(format!("repeat penalty {}", n(v)));
        }
        said.join(", ")
    }

    /// These values with a presence penalty of at least `least`: what a model that went in circles is asked again with.
    pub fn at_least_penalty(self, least: f32) -> Sampling {
        Sampling {
            presence_penalty: Some(self.presence_penalty.unwrap_or(0.0).max(least)),
            ..self
        }
    }
}

/// The presence penalty a model that went in circles is asked again with: the value Qwen gives "to reduce endless
/// repetitions", in the middle of the range (0 to 2) the OpenAI API takes.
pub const AGAIN_PENALTY: f32 = 1.5;

/// The values of a model's makers: from the recommended list (each model's own, from its makers' card), or, for a file
/// from elsewhere, those of the family its architecture says it is of.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    /// What the chat's options call where they come from.
    pub name: String,
    pub thinking: Sampling,
    pub answering: Sampling,
}

/// Qwen3.5's (and Qwen3.6's) values, from its makers' card (https://huggingface.co/Qwen/Qwen3.5-9B, Best Practices):
/// for a file of the architecture from elsewhere (one made from Qwen3.5, as many are), which loops without them.
const QWEN35_THINKING: Sampling = Sampling {
    temperature: Some(1.0),
    top_p: Some(0.95),
    top_k: Some(20),
    min_p: Some(0.0),
    presence_penalty: Some(1.5),
    repeat_penalty: None,
};
const QWEN35_ANSWERING: Sampling = Sampling {
    temperature: Some(0.7),
    top_p: Some(0.8),
    top_k: Some(20),
    min_p: Some(0.0),
    presence_penalty: Some(1.5),
    repeat_penalty: None,
};

/// The family of an architecture whose makers' values QuickAI knows, for a file the recommended list does not have.
pub fn family(architecture: &str) -> Option<Known> {
    matches!(architecture, "qwen35" | "qwen35moe").then(|| Known {
        name: "From the makers of Qwen3.5, which the model is made from".to_string(),
        thinking: QWEN35_THINKING,
        answering: QWEN35_ANSWERING,
    })
}

/// What the person's own values start from when they choose to set them: those that keep most models on track.
pub const OWN_START: Sampling = Sampling {
    temperature: None,
    top_p: Some(0.95),
    top_k: Some(20),
    min_p: Some(0.0),
    presence_penalty: Some(1.5),
    repeat_penalty: Some(1.0),
};

/// How hard the guard looks: thinking is held to a closer watch than an answer, which a person may have asked to repeat
/// something ("write it 50 times").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watch {
    Thinking,
    Answer,
}

impl Watch {
    /// The last lines of some length looked at, and the most different ones among them: fewer is a circle.
    fn lines(self) -> (usize, usize) {
        match self {
            Watch::Thinking => (40, 8),
            Watch::Answer => (150, 8),
        }
    }

    /// The bytes an exact repeat at the end must take to be a circle.
    fn repeat(self) -> usize {
        match self {
            Watch::Thinking => 1200,
            Watch::Answer => 4000,
        }
    }
}

/// A line shorter than this (a brace, a dash, a blank) says nothing of a circle: code and lists have many.
const SHORTEST_LINE: usize = 4;
/// The longest stretch that is said again and again, in bytes, that the exact repeat is looked for with.
const LONGEST_PERIOD: usize = 400;

/// Whether `text` ends going in circles, and if so where the circle began: what comes before it is kept, the rest is
/// the model saying again what it said. Two ways: its last lines are a few said over and over, or its end is one
/// stretch of text said again and again (a circle without new lines).
pub fn circling(text: &str, watch: Watch) -> Option<usize> {
    by_lines(text, watch).or_else(|| by_repeat(text, watch))
}

/// The last lines of some length are a few, said over and over: the circle began at the first of them said a second
/// time, in the run of lines that are all among the few.
fn by_lines(text: &str, watch: Watch) -> Option<usize> {
    let (seen, most) = watch.lines();
    // the lines, with where each begins, the last first (the one being written included)
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut end = text.len();
    loop {
        let start = text[..end].rfind('\n').map_or(0, |i| i + 1);
        lines.push((start, text[start..end].trim()));
        if start == 0 {
            break;
        }
        end = start - 1;
    }
    let long = |l: &&(usize, &str)| l.1.chars().count() >= SHORTEST_LINE;
    let last: Vec<&(usize, &str)> = lines.iter().filter(long).take(seen).collect();
    if last.len() < seen {
        return None;
    }
    let few: HashSet<&str> = last.iter().map(|l| l.1).collect();
    if few.len() > most {
        return None;
    }
    // back to where the run of the few began, then on to the first of them said again
    let run: Vec<&(usize, &str)> = lines
        .iter()
        .filter(long)
        .take_while(|l| few.contains(l.1))
        .collect();
    let mut said = HashSet::new();
    run.iter().rev().find(|l| !said.insert(l.1)).map(|l| l.0)
}

/// The end of `text` is one stretch said again and again, at least three times and as long as `Watch::repeat`: the
/// circle began after its first saying.
fn by_repeat(text: &str, watch: Watch) -> Option<usize> {
    let b = text.as_bytes();
    let n = b.len();
    let least = watch.repeat();
    if n < least {
        return None;
    }
    let period = (1..=LONGEST_PERIOD.min(n / 3)).find(|&p| {
        let need = least.max(3 * p);
        (n - need..n - p).all(|i| b[i] == b[i + p])
    })?;
    // how far back the stretch goes on being said
    let mut start = n - period;
    while start > 0 && b[start - 1] == b[start - 1 + period] {
        start -= 1;
    }
    let mut cut = start + period;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    Some(cut)
}

/// How much a reply grows, in bytes, before the guard looks again whether it goes in circles (C235).
pub const CIRCLE_LOOK_EVERY: usize = 256;

/// What is said under the answer asked for again after the model's thinking went in circles (C235), by whether its
/// engine can be told to answer without thinking.
pub const THINKING_CIRCLED: &str =
    "Its thinking went in circles, so QuickAI stopped it and asked for the answer without thinking.";
pub const THINKING_CIRCLED_ASKED_AGAIN: &str =
    "Its thinking went in circles, so QuickAI stopped it and asked again, with less repetition allowed.";
/// The thinking went in circles a second time since the person's message.
pub const CIRCLED_AGAIN: &str =
    "Its thinking went in circles again, so QuickAI stopped it. Asking in other words, or another model, may help.";
/// An answer that went in circles was stopped where it began to.
pub const ANSWER_CIRCLED: &str =
    "The answer began to repeat itself without end, so QuickAI stopped it there.";

/// Which server a chat speaks to, for the words of the API only some servers take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dialect {
    /// llama.cpp's server: `chat_template_kwargs`, `/props`.
    LlamaCpp,
    /// Ollama: `reasoning_effort`, `/api/ps` and `/api/show`.
    Ollama,
    /// Another server of the API: the API's own words only.
    #[default]
    Other,
}

/// Tells the engine whether the model is to think, in its own words: llama.cpp's chat templates read `enable_thinking`,
/// Ollama takes `reasoning_effort` `none` for no thinking (and thinks as the model does without it). Another server is
/// told nothing, nor is any while the person has not chosen.
pub fn thinking_words(body: &mut serde_json::Value, dialect: Dialect, thinking: Option<bool>) {
    match (dialect, thinking) {
        (Dialect::LlamaCpp, Some(on)) => {
            body["chat_template_kwargs"] = serde_json::json!({"enable_thinking": on});
        }
        (Dialect::Ollama, Some(false)) => body["reasoning_effort"] = serde_json::json!("none"),
        _ => {}
    }
}

/// Tells the engine the model is to answer without thinking (C235), whether or not its template has the switch:
/// llama.cpp's templates read `enable_thinking`, and its server ends any thinking at once with a budget of no tokens;
/// Ollama takes `reasoning_effort` `none`. Another server has no word for it.
pub fn no_thought_words(body: &mut serde_json::Value, dialect: Dialect) {
    match dialect {
        Dialect::LlamaCpp => {
            body["chat_template_kwargs"] = serde_json::json!({"enable_thinking": false});
            body["thinking_budget_tokens"] = serde_json::json!(0);
        }
        Dialect::Ollama => body["reasoning_effort"] = serde_json::json!("none"),
        Dialect::Other => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The thinking of the report (Qwen3.5 9B, 2026-12-07): a few lines said over and over. The guard finds it, and the
    /// circle begins where the first of them is said a second time.
    #[test]
    fn thinking_that_says_a_few_lines_over_and_over_is_found() {
        let mut text = String::from(
            "The person asks why the chicken crossed the road. It is a classic joke.\n\
             The answer is usually: \"To get to the other side.\"\n\nOkay, done.\n",
        );
        let begins = text.len();
        let cycle = [
            "Wait, I'll add a bit more.",
            "\"To get to the other side.\"",
            "",
            "Okay, I'll just write it.",
            "\"To get to the other side.\"",
            "",
            "Wait, I'll add a smiley.",
            "\"To get to the other side! 🙂\"",
            "",
            "Okay.",
            "\"To get to the other side.\"",
            "",
        ];
        for _ in 0..3 {
            for line in cycle {
                text.push_str(line);
                text.push('\n');
            }
        }
        assert_eq!(circling(&text, Watch::Thinking), None, "too soon to say");
        for _ in 0..3 {
            for line in cycle {
                text.push_str(line);
                text.push('\n');
            }
        }
        let at = circling(&text, Watch::Thinking).expect("a circle");
        assert!(at > begins, "what came before the circle is kept");
        let kept = &text[..at];
        assert_eq!(kept.matches("Wait, I'll add a bit more.").count(), 1);
        assert_eq!(kept.matches("Okay, I'll just write it.").count(), 1);
        // an answer is held to a looser watch: the same text is not yet a circle there
        assert_eq!(circling(&text, Watch::Answer), None);
    }

    /// Thinking that goes on, line after line of new thought, and code with many short lines, are not circles.
    #[test]
    fn thought_that_moves_on_and_code_are_not_circles() {
        let thought: String = (0..200)
            .map(|i| format!("Step {i}: the next number is {}, so I carry on.\n", i * 7))
            .collect();
        assert_eq!(circling(&thought, Watch::Thinking), None);
        let code: String = (0..60)
            .map(|i| format!("    if x == {i} {{\n        y += {i};\n    }}\n"))
            .collect();
        assert_eq!(circling(&code, Watch::Thinking), None);
        assert_eq!(circling("", Watch::Thinking), None);
    }

    /// One stretch said again and again without a new line is found too, at the end of its first saying.
    #[test]
    fn one_stretch_said_again_and_again_is_found() {
        let lead = "Let me think about the order of the words. ";
        let again = "I will say it again and again, ";
        let mut text = lead.to_string();
        text.push_str(&again.repeat(20));
        assert_eq!(circling(&text, Watch::Thinking), None, "too short yet");
        text.push_str(&again.repeat(30));
        let at = circling(&text, Watch::Thinking).expect("a circle");
        assert_eq!(text[..at].trim_end(), format!("{lead}{again}").trim_end());
        // not cut in the middle of a character
        let wide = format!("{lead}{}", "és ".repeat(800));
        let at = circling(&wide, Watch::Thinking).expect("a circle");
        assert!(wide.is_char_boundary(at));
    }

    /// An answer a person asked to repeat ("write it 50 times") is not stopped; one that never ends is.
    #[test]
    fn an_answer_asked_to_repeat_is_not_stopped_but_one_without_end_is() {
        let fifty = "I will not talk in class.\n".repeat(50);
        assert_eq!(circling(&fifty, Watch::Answer), None);
        let endless = "I will not talk in class.\n".repeat(200);
        assert_eq!(
            circling(&endless, Watch::Answer),
            Some("I will not talk in class.\n".len())
        );
    }

    #[test]
    fn the_values_go_into_the_request_and_into_words() {
        let s = Sampling {
            temperature: Some(1.0),
            top_p: Some(0.95),
            top_k: Some(20),
            min_p: Some(0.0),
            presence_penalty: Some(1.5),
            repeat_penalty: None,
        };
        let mut body = serde_json::json!({"model": "m"});
        s.put(&mut body);
        assert_eq!(body["temperature"], serde_json::json!(1.0));
        assert_eq!(body["top_p"], serde_json::json!(0.95));
        assert_eq!(body["top_k"], serde_json::json!(20));
        assert_eq!(body["min_p"], serde_json::json!(0.0));
        assert_eq!(body["presence_penalty"], serde_json::json!(1.5));
        assert_eq!(
            s.words(),
            "temperature 1, top-p 0.95, top-k 20, min-p 0, presence penalty 1.5"
        );
        let none = Sampling::default();
        let mut plain = serde_json::json!({});
        none.put(&mut plain);
        assert_eq!(plain, serde_json::json!({}));
        assert_eq!(
            none.at_least_penalty(AGAIN_PENALTY).presence_penalty,
            Some(1.5)
        );
        assert_eq!(
            Sampling {
                presence_penalty: Some(2.0),
                ..none
            }
            .at_least_penalty(AGAIN_PENALTY)
            .presence_penalty,
            Some(2.0)
        );
    }
}
