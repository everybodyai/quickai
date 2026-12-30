//! The typed form of a vocabulary document (`kind = "vocab"`): the shared nouns that engines and
//! the interface refer to by id (docs/architecture.md, section 6.2). From work package 3.6 it holds
//! the APIs an engine can serve and how the proxy reads each one; from WP4.9 the types of model a
//! look-up sorts what it found into and the classes of size it filters by (docs/lookup-and-bundles.md);
//! the adapter kinds of Phase 4 join it later. A vocabulary can name things and describe them; it
//! cannot start a program or reach a host.

use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct VocabDoc {
    #[serde(default, rename = "modality")]
    pub modalities: Vec<Modality>,
    #[serde(default, rename = "api")]
    pub apis: Vec<ApiDef>,
    /// What a look-up sorts models into: the first whose rule holds, in the order written.
    #[serde(default, rename = "model_type")]
    pub model_types: Vec<ModelTypeDef>,
    /// The bands of size a look-up filters by, from the smallest up.
    #[serde(default, rename = "size_class")]
    pub size_classes: Vec<SizeClassDoc>,
    /// What a person can want a model for, the buttons the recommended list opens with (docs/catalog.md).
    #[serde(default, rename = "task")]
    pub tasks: Vec<TaskDoc>,
    /// The sentences of the notes a person is told about a configuration (docs/configurations.md,
    /// section 7). The level of a note is the code's, and a document cannot change it.
    #[serde(default, rename = "finding")]
    pub findings: Vec<FindingDef>,
    /// What a configuration file may and may not do.
    pub profile: Option<ProfileRules>,
}

/// The sentence of one note: `{needs}` and the like are filled in by the code, from the holes the
/// note has.
#[derive(Clone, Debug, Deserialize)]
pub struct FindingDef {
    /// The note it is for (`too_new`). A note this version does not make is a warning.
    pub id: String,
    /// The sentence. Required.
    pub text: String,
}

/// What a configuration file may and may not do (`[profile]`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ProfileRules {
    /// Names of environment variables a configuration may never set, in any case; a trailing `*`
    /// stands for any ending (`DYLD_*`). They add to a short list the application always refuses
    /// (`LD_*`, `DYLD_*`, `PATH`, `PYTHON*`), which no document can take away.
    #[serde(default)]
    pub deny_env: Vec<String>,
}

/// A type of model: Chat, Code, Vision, Embedding, ...
#[derive(Clone, Debug, Deserialize)]
pub struct ModelTypeDef {
    pub id: String,
    /// The heading of its section (default: the id).
    pub label: Option<String>,
    pub help: Option<String>,
    /// Where its section stands among the others: lower first (default: after the ones that say, in
    /// the order written).
    pub order: Option<i64>,
    /// What a model is when no type's rule holds. At most one.
    #[serde(default)]
    pub default: bool,
    /// What makes a model one of this type; any one hit is enough.
    #[serde(default, rename = "match")]
    pub rule: TypeRuleDef,
}

/// What a type's `match` may say, every list in lower or any case.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TypeRuleDef {
    /// What a source says the model can do (an Ollama card's `vision`).
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// The pipeline tag of a Hugging Face repository (`image-text-to-text`).
    #[serde(default)]
    pub pipelines: Vec<String>,
    /// Another tag of the repository.
    #[serde(default)]
    pub tags: Vec<String>,
    /// A word of the model's name; four letters or more also match the start of one.
    #[serde(default)]
    pub words: Vec<String>,
    /// A kind of companion file found beside the model (`mmproj`).
    #[serde(default)]
    pub companions: Vec<String>,
}

/// Something a person can want a model for: Chat, Write code, Read pictures, ...
#[derive(Clone, Debug, Deserialize)]
pub struct TaskDoc {
    pub id: String,
    /// What its button says (default: the id).
    pub label: Option<String>,
    pub help: Option<String>,
    /// Where its button stands among the others: lower first (default: after the ones that say, in the
    /// order written).
    pub order: Option<i64>,
    /// Which models do it; any one hit is enough. A model of the list can also say it does it (`tasks`).
    #[serde(default, rename = "match")]
    pub rule: TaskRuleDoc,
}

/// What a task's `match` may say.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskRuleDoc {
    /// Ids of `[[model_type]]`. The first is the task's own: its models come first among the ones that
    /// do it.
    #[serde(default)]
    pub types: Vec<String>,
    /// Ids of `[[modality]]` the model reads (`image`).
    #[serde(default)]
    pub input: Vec<String>,
    /// Features a model of the list has (`thinking`).
    #[serde(default)]
    pub features: Vec<String>,
}

/// A band of sizes.
#[derive(Clone, Debug, Deserialize)]
pub struct SizeClassDoc {
    pub id: String,
    /// What the filter says (`Small (< 4 GB)`; default: the id).
    pub label: Option<String>,
    pub help: Option<String>,
    /// The size it ends below (`4GiB`, `500MB`); left out, the class takes every size beyond the
    /// last bound and is written last.
    pub below: Option<String>,
}

/// A kind of input or output a model can have.
#[derive(Clone, Debug, Deserialize)]
pub struct Modality {
    pub id: String,
    pub label: Option<String>,
}

/// An API a client can call, and how the proxy reads it.
#[derive(Clone, Debug, Deserialize)]
pub struct ApiDef {
    pub id: String,
    /// The paths of the API on the engine (`/v1/chat/completions`), exactly as a request has them.
    #[serde(default)]
    pub paths: Vec<String>,
    /// What a client can do with it: `chat`, `completion`, `embedding`.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// How the Live tab reads the traffic of this API; without it the proxy only relays it.
    pub decode: Option<DecodeSpec>,
    /// Curl examples for the API panel.
    #[serde(default)]
    pub examples: Vec<ApiExample>,
}

/// Where the text is, in the requests and replies of an API (JSON pointers, RFC 6901).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DecodeSpec {
    /// How a reply comes: `sse`, `ndjson`, `json`. The type the engine says it is sending chooses
    /// among them.
    #[serde(default)]
    pub framing: Vec<String>,
    /// Where the prompt is in a request that is not a chat.
    pub prompt: Option<String>,
    /// Where the new text is in an event of a stream; the first pointer that gives a text wins.
    #[serde(default)]
    pub delta: Vec<String>,
    /// Where the text is in a reply that comes whole.
    #[serde(default, rename = "final")]
    pub final_text: Vec<String>,
    /// Where the engine says what went wrong, in a reply or an event.
    #[serde(default)]
    pub error: Vec<String>,
    /// Where a request lists the tools the model is offered.
    pub tools: Option<String>,
    /// Where the tools the model asks for are, in an event of a stream or a reply that comes whole; every pointer that
    /// finds one is read.
    #[serde(default)]
    pub calls: Vec<String>,
    /// Where an event has more of the arguments of the call before it, when it names no call.
    #[serde(default)]
    pub call_more: Vec<String>,
    /// Not a conversation: its requests and replies are shown as the messages they are.
    #[serde(default)]
    pub messages: bool,
    /// The shape of a chat request.
    pub chat: Option<ChatSpec>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ChatSpec {
    /// The list of messages in the request.
    pub messages: String,
    /// Within a message: who says it.
    pub role: String,
    /// Within a message: what is said.
    pub content: String,
    /// Messages of these roles are not what the person asked.
    #[serde(default)]
    pub skip_roles: Vec<String>,
    /// Messages of these roles are what a tool gave back, not what the person said.
    #[serde(default)]
    pub tool_roles: Vec<String>,
    /// Within a part of a content that is a list: its type and its text.
    pub parts: Option<PartsSpec>,
    /// Within a message: a list of base64 images.
    pub images: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PartsSpec {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
}

/// One example for the API panel: a curl command, and the same in Python and JavaScript when they are given.
#[derive(Clone, Debug, Deserialize)]
pub struct ApiExample {
    pub label: String,
    /// Shown only while this holds (`has(model.modalities.input, 'image')`).
    pub when: Option<String>,
    pub curl: String,
    pub python: Option<String>,
    pub javascript: Option<String>,
}
