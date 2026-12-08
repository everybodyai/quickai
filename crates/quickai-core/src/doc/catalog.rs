//! The typed form of a catalog document (`kind = "catalog"`): the models the application recommends,
//! with what is known of each and, per engine, how to get it and how to run it
//! (docs/catalog.md). A catalog can name files and say where they are; it cannot start a program or
//! add a command-line word: what an engine does with a model is the engine document's.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CatalogDoc {
    /// What the page of the list this document is called, for messages.
    pub title: Option<String>,
    /// The day the facts of the document were last checked against the sites, `YYYY-MM-DD`.
    pub verified: Option<String>,
    #[serde(default, rename = "model")]
    pub models: Vec<ModelDoc>,
}

/// One model of the list.
#[derive(Clone, Debug, Deserialize)]
pub struct ModelDoc {
    /// What names it across every catalog document: lower case letters, digits and `.`, `_`, `-`.
    pub id: String,
    /// What the window calls it (default: the id).
    pub name: Option<String>,
    /// Who made it.
    pub by: Option<String>,
    /// Its type, an id of the vocabulary's `[[model_type]]` (default: the vocabulary's default type).
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// What it is good for, in a sentence or two.
    pub note: Option<String>,
    /// What it is, in a few words, for the line under its name.
    pub tagline: Option<String>,
    pub license: Option<String>,
    /// How big it is as its makers say (`4B`, `30B-A3B`).
    pub params: Option<String>,
    /// The tokens of context it was made for.
    pub context: Option<u64>,
    /// What it reads, as ids of the vocabulary's `[[modality]]` (default: text).
    #[serde(default)]
    pub input: Vec<String>,
    /// What else is worth knowing, as short words (`thinking`, `tools`, `multilingual`).
    #[serde(default)]
    pub features: Vec<String>,
    /// Ids of the vocabulary's `[[task]]` it does besides the ones the tasks' rules give it.
    #[serde(default)]
    pub tasks: Vec<String>,
    /// Whether it is one of the models "Start here" shows.
    #[serde(default)]
    pub start: bool,
    /// Whether the packages ship it, so that it counts as there when its file is in the folder of the
    /// models that come with the application.
    #[serde(default)]
    pub bundled: bool,
    /// A person's document sets it to take a shipped model out of the list.
    #[serde(default)]
    pub hidden: bool,
    /// How each engine gets and runs it, by the id of the engine. An engine that has no table here
    /// does not offer the model.
    #[serde(default)]
    pub run: BTreeMap<String, RunDoc>,
    /// How its makers say its words are best picked (C235): sent with each chat request, so that it does not go in
    /// circles. A GGUF file cannot say all of it (it has no key for the presence penalty).
    pub sampling: Option<ModelSamplingDoc>,
}

/// The sampling a model's makers recommend: while it thinks, and when it answers without thinking. One that gives
/// only one is used for both.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSamplingDoc {
    pub thinking: Option<SamplingDoc>,
    pub answering: Option<SamplingDoc>,
    /// Where the makers say it (their model card), for whoever checks it again.
    pub source: Option<String>,
}

/// How the next word is picked; a value left out is the engine's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SamplingDoc {
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub top_k: Option<u32>,
    pub min_p: Option<f32>,
    pub presence_penalty: Option<f32>,
    pub repeat_penalty: Option<f32>,
}

impl SamplingDoc {
    /// The first value that is not one an engine takes, as its key and why: `None` when all are.
    pub fn wrong(&self) -> Option<(&'static str, &'static str)> {
        let within = |v: Option<f32>, lo: f32, hi: f32| {
            v.is_none_or(|v| v.is_finite() && (lo..=hi).contains(&v))
        };
        if !within(self.temperature, 0.0, 2.0) {
            return Some(("temperature", "a temperature is between 0 and 2"));
        }
        if !within(self.top_p, 0.0, 1.0) {
            return Some(("top_p", "top_p is between 0 and 1"));
        }
        if self.top_k.is_some_and(|k| k > 1000) {
            return Some(("top_k", "top_k is at most 1000"));
        }
        if !within(self.min_p, 0.0, 1.0) {
            return Some(("min_p", "min_p is between 0 and 1"));
        }
        if !within(self.presence_penalty, -2.0, 2.0) {
            return Some(("presence_penalty", "a presence penalty is between -2 and 2"));
        }
        if !within(self.repeat_penalty, 0.0, 2.0) {
            return Some(("repeat_penalty", "a repeat penalty is between 0 and 2"));
        }
        None
    }
}

/// What one engine does with a model: the files it takes (an engine whose models are files) or the
/// name it pulls (an engine that keeps its own).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct RunDoc {
    /// The repository the files are in, `owner/name`.
    pub repo: Option<String>,
    /// The commit the files are fetched at (default: `main`; the application's own documents give a
    /// commit, so that what was checked is what arrives).
    pub rev: Option<String>,
    /// One of the engine's `[[models.mode]]`: how the engine is started for this model.
    pub mode: Option<String>,
    /// The folder of the models folder the weights are kept in, when it is not the one the engine
    /// keeps weights in (`checkpoints`): for an engine that finds its files by the folder they are in.
    pub place: Option<String>,
    /// The weights, one entry for each quantization on offer.
    #[serde(default)]
    pub files: Vec<FileDoc>,
    /// The files that go with the weights, by the kind of component they are (`mmproj`).
    #[serde(default)]
    pub companions: BTreeMap<String, FileDoc>,
    /// The name the engine pulls (`qwen3.5:4b`).
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    /// What the pull downloads, in bytes.
    pub size: Option<u64>,
}

/// A file of a repository.
#[derive(Clone, Debug, Deserialize)]
pub struct FileDoc {
    /// Its path in the repository (`Qwen3.5-4B-Q4_K_M.gguf`).
    pub file: String,
    /// Its size in bytes.
    pub size: Option<u64>,
    /// Its SHA-256, lower case hexadecimal: what a download is checked against.
    pub sha256: Option<String>,
    /// What its button says (default: the quantization its name says).
    pub label: Option<String>,
    /// Whether it is the one the list recommends of the weights (default: the first).
    #[serde(default)]
    pub best: bool,
    /// The name it is kept under in the models folder, when its own is another repository's file of the same name
    /// (two such files would overwrite each other). A plain file name with the same ending.
    pub store_as: Option<String>,
}
