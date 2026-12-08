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

pub use quickai_core::chat::{circling, family, Known, Sampling, Watch, AGAIN_PENALTY, OWN_START};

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

#[cfg(test)]
mod tests {
    use super::*;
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
}
