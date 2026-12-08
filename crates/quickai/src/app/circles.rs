//! Keeping a model from going in circles (C235).
//!
//! A model can repeat itself without end: a thinking model that says "Wait, I will add a bit more. Okay, I will just
//! write it." over and over, or an answer that writes the same lines again and again. Two things keep it from that:
//!
//! - **How its words are picked** (sampling). Each family's makers say what keeps it on track (Qwen3.5: a presence
//!   penalty of 1.5, "to reduce endless repetitions"), and llama-server's own defaults are not those. QuickAI sends the
//!   makers' values with each request, for thinking and for answering without it, unless the model's file says its own
//!   (llama-server then applies them), the server was started with values of the person's, or the person chose the
//!   engine's own or values of their own in the chat's options.
//! - **A guard** (`circling`), for every model and every engine. Thinking that goes in circles is stopped, and the
//!   answer is asked for without thinking; an answer that goes in circles is stopped where it began to.

use std::collections::HashSet;

use quickai_core::doc::catalog::SamplingDoc;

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

/// How the chat's model picks its words, as the person chose in the chat's options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    /// Its makers' values, when QuickAI knows them and nothing else says any (the default).
    Makers,
    /// Nothing is sent: the engine's own values, or those it was started with.
    Engine,
    /// The person's own (the temperature is set apart, under How free its answers are).
    Own(Sampling),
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

impl Choice {
    /// As it is kept in the settings (`app.sampling`).
    pub fn from_stored(value: Option<&serde_json::Value>) -> Choice {
        match value {
            Some(serde_json::Value::String(s)) if s == "engine" => Choice::Engine,
            Some(serde_json::Value::Object(o)) => {
                let f = |k: &str| {
                    o.get(k)
                        .and_then(serde_json::Value::as_f64)
                        .map(|v| v as f32)
                };
                Choice::Own(Sampling {
                    temperature: None,
                    top_p: f("top_p"),
                    top_k: o
                        .get("top_k")
                        .and_then(serde_json::Value::as_u64)
                        .map(|v| v as u32),
                    min_p: f("min_p"),
                    presence_penalty: f("presence_penalty"),
                    repeat_penalty: f("repeat_penalty"),
                })
            }
            _ => Choice::Makers,
        }
    }

    /// As it is kept; the makers' values, the default, are kept as nothing.
    pub fn to_stored(self) -> Option<serde_json::Value> {
        match self {
            Choice::Makers => None,
            Choice::Engine => Some(serde_json::json!("engine")),
            Choice::Own(s) => {
                let mut o = serde_json::json!({});
                s.put(&mut o);
                Some(o)
            }
        }
    }
}

/// Whether the makers' values go with the requests of the model the chat talks to, and if not, why.
#[derive(Debug, PartialEq)]
pub enum Makers {
    Known(Known),
    /// The model's file says its own (`general.sampling.*`), which llama-server applies.
    FileOwn,
    /// The server was started with values of the person's (Extras).
    ServerOwn,
    /// Ollama starts a model with the values it came with.
    Ollama,
    /// QuickAI knows none for it (its architecture, when known).
    Unknown(Option<String>),
}

impl super::App {
    /// How the person chose that the chat's model picks its words.
    pub(super) fn sampling_choice(&self) -> Choice {
        Choice::from_stored(self.stored.sampling())
    }

    /// Keeps the choice.
    pub(super) fn set_sampling_choice(&mut self, choice: Choice) {
        let mut stored = self.settings_now();
        stored.set_sampling(choice.to_stored());
        self.write_settings(&stored);
        self.stored = stored;
    }

    /// Keeps whether a model that goes in circles is stopped.
    pub(super) fn set_stop_circles(&mut self, on: bool) {
        let mut stored = self.settings_now();
        stored.set_stop_circles(on);
        self.write_settings(&stored);
        self.stored = stored;
    }

    /// Whether the makers' values of the model the chat talks to are known and sent, and if not, why. With llama.cpp:
    /// the person's own arguments win; then the recommended list's values for the model (they say all of what its
    /// makers give, which its file cannot: it has no key for the presence penalty); then the file's own; then its
    /// family's.
    pub(super) fn makers_now(&self) -> Makers {
        match self.chat_dialect() {
            super::chat::Dialect::Ollama => return Makers::Ollama,
            super::chat::Dialect::Other => return Makers::Unknown(None),
            super::chat::Dialect::LlamaCpp => {}
        }
        // a run on a computer QuickAI set up has its own model and arguments, which this window does not read
        if self.setup_in_use().is_some() {
            return Makers::Unknown(None);
        }
        if self.server_sets_sampling() {
            return Makers::ServerOwn;
        }
        let listed = self
            .models
            .get(self.selected)
            .and_then(|m| self.catalog_id_of(&m.filename))
            .and_then(|id| self.registry.catalog().model(&id).cloned());
        if let Some(model) = listed {
            if let (Some(thinking), Some(answering)) = model.sampling {
                return Makers::Known(Known {
                    name: format!("From the makers of {}", model.name),
                    thinking: thinking.into(),
                    answering: answering.into(),
                });
            }
        }
        let Some(facts) = self.model_facts() else {
            return Makers::Unknown(None);
        };
        if facts.own_sampling {
            return Makers::FileOwn;
        }
        match facts.architecture.as_deref().and_then(family) {
            Some(known) => Makers::Known(known),
            None => Makers::Unknown(facts.architecture.clone()),
        }
    }

    /// The values the next request is asked with, by whether the model is to think; `None` sends none.
    pub(super) fn reply_sampling(&self, thinks: bool) -> Option<Sampling> {
        match self.sampling_choice() {
            Choice::Engine => None,
            Choice::Own(own) => Some(own),
            Choice::Makers => match self.makers_now() {
                Makers::Known(k) => Some(if thinks { k.thinking } else { k.answering }),
                _ => None,
            },
        }
    }
}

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

    /// An application on llama.cpp with a model of the recommended list selected (Qwen3.5 9B, a model that thinks):
    /// nothing runs, and no file is read.
    fn llamacpp_app(dir: &std::path::Path, file: &str) -> super::super::App {
        use crate::config::{build_registry, ConfigDirs};
        use crate::settings::Settings;
        let mut settings = Settings::default();
        settings.set_chosen_engine("llamacpp");
        settings.models_dir_override = Some(dir.join("models").display().to_string());
        settings.save_to(&dir.join("settings.json"));
        let mut app = super::super::App::build(
            settings,
            build_registry(&ConfigDirs::default()),
            16 << 30,
            Vec::new(),
            Some(dir.join("settings.json")),
        );
        app.data_dir_override = Some(dir.join("data").display().to_string());
        app.load_engine_state();
        app.models = vec![crate::models::ModelEntry {
            filename: file.to_string(),
            path: dir.join("models").join(file),
            display: file.to_string(),
            note: "thinking".into(),
            bundled: false,
            size_bytes: 5 << 30,
            companions: Vec::new(),
            mode: None,
        }];
        app.selected = 0;
        app
    }

    /// I89 (C235): with llama.cpp, a request carries the values the model's makers give, from the recommended list:
    /// Qwen3.5's for thinking (a presence penalty of 1.5, min-p 0), and those for answering without it once the Thinking
    /// switch is off. The temperature the person set wins over theirs. The engine's own sends none; the person's own are
    /// sent as they are. Arguments of the person's that set values send none. A file from elsewhere of Qwen3.5's
    /// architecture gets the family's; one of an architecture QuickAI knows nothing of, none.
    #[test]
    fn p3_i89_a_request_carries_its_makers_sampling_by_whether_it_thinks() {
        let dir = crate::testkit::scratch("u35c");
        let mut app = llamacpp_app(&dir, "Qwen3.5-9B-Q4_K_M.gguf");
        let Makers::Known(known) = app.makers_now() else {
            panic!("{:?}", app.makers_now());
        };
        assert_eq!(known.name, "From the makers of Qwen3.5 9B");
        let body = |app: &super::super::App| {
            let options = app.reply_options();
            super::super::chat::request_body("m", &options, &[])
        };
        let thinking = body(&app);
        assert_eq!(thinking["temperature"], serde_json::json!(1.0));
        assert_eq!(thinking["top_k"], serde_json::json!(20));
        assert_eq!(thinking["min_p"], serde_json::json!(0.0));
        assert_eq!(thinking["presence_penalty"], serde_json::json!(1.5));

        // the Thinking switch off: the values for answering without thinking
        let mut stored = app.settings_now();
        stored.set_thinking(Some(false));
        app.write_settings(&stored);
        app.stored = stored;
        let answering = body(&app);
        assert_eq!(answering["temperature"], serde_json::json!(0.7));
        assert_eq!(answering["top_p"], serde_json::json!(0.8));
        assert_eq!(
            answering["chat_template_kwargs"],
            serde_json::json!({"enable_thinking": false})
        );

        // the person's temperature wins
        app.chat.temperature = Some(0.3);
        assert_eq!(body(&app)["temperature"], serde_json::json!(0.3));
        assert_eq!(body(&app)["presence_penalty"], serde_json::json!(1.5));
        app.chat.temperature = None;

        // the engine's own: nothing; the person's own: theirs
        app.set_sampling_choice(Choice::Engine);
        let engine = body(&app);
        assert!(engine.get("top_k").is_none() && engine.get("presence_penalty").is_none());
        let own = Sampling {
            top_k: Some(7),
            ..OWN_START
        };
        app.set_sampling_choice(Choice::Own(own));
        assert_eq!(app.sampling_choice(), Choice::Own(own), "kept as chosen");
        assert_eq!(body(&app)["top_k"], serde_json::json!(7));
        app.set_sampling_choice(Choice::Makers);
        assert_eq!(
            app.stored.sampling(),
            None,
            "the default is kept as nothing"
        );

        // values in the person's arguments: none sent
        app.values.set("extra_args", "--threads 4 --temp 0.2");
        assert_eq!(app.makers_now(), Makers::ServerOwn);
        assert!(body(&app).get("presence_penalty").is_none());
        app.values.set("extra_args", "--threads 4");
        assert!(matches!(app.makers_now(), Makers::Known(_)));

        // a file from elsewhere: by its architecture
        let mut other = llamacpp_app(&dir, "my-finetune.gguf");
        let key = super::super::graphics::facts_key(&other.models[0]);
        other.facts = Some((
            key.clone(),
            Some(quickai_core::gguf::ModelFacts {
                architecture: Some("qwen35".into()),
                ..Default::default()
            }),
        ));
        assert_eq!(other.makers_now(), Makers::Known(family("qwen35").unwrap()));
        other.facts = Some((
            key.clone(),
            Some(quickai_core::gguf::ModelFacts {
                architecture: Some("qwen35".into()),
                own_sampling: true,
                ..Default::default()
            }),
        ));
        assert_eq!(other.makers_now(), Makers::FileOwn);
        other.facts = Some((
            key,
            Some(quickai_core::gguf::ModelFacts {
                architecture: Some("llama".into()),
                ..Default::default()
            }),
        ));
        assert_eq!(other.makers_now(), Makers::Unknown(Some("llama".into())));
        assert!(body(&other).get("presence_penalty").is_none());
    }

    /// Every model of the recommended list whose makers give values has them read, and none is refused.
    #[test]
    fn the_recommended_list_carries_its_makers_values() {
        use crate::config::{build_registry, ConfigDirs};
        let registry = build_registry(&ConfigDirs::default());
        let catalog = registry.catalog();
        let with: Vec<&str> = catalog
            .models()
            .iter()
            .filter(|m| m.sampling.0.is_some())
            .map(|m| m.id.as_str())
            .collect();
        assert!(with.len() >= 45, "{with:?}");
        let qwen = catalog.model("qwen3.5-9b").unwrap();
        let (thinking, answering) = qwen.sampling;
        assert_eq!(thinking.unwrap().presence_penalty, Some(1.5));
        assert_eq!(answering.unwrap().top_p, Some(0.8));
        // a model whose makers give one set uses it for both
        let gemma = catalog.model("gemma-4-12b").unwrap();
        assert_eq!(gemma.sampling.0, gemma.sampling.1);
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
