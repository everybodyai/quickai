//! What the person chose for talking to QuickAI (`app.voice` in the settings), and the speech models (whisper.cpp's,
//! and Omnilingual ASR), and the wake word's model (C231). The languages are `languages`.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::languages;

/// The pause in talking that ends what was said, by default and at the least and most it may be set to.
pub const DEFAULT_PAUSE_MS: u32 = 1200;
pub const MIN_PAUSE_MS: u32 = 300;
pub const MAX_PAUSE_MS: u32 = 3000;

/// The person's choices. The defaults: voice off (nothing of it shows, and the microphone is never opened, until the
/// person turns it on in Settings › Voice), the system's microphone, the language heard, the base model, the words put
/// in the box to check, answers not read aloud, the system's voice at its usual speed.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceSettings {
    /// Voice is on: the microphone, Read aloud, hands-free and their keys. Off until the person turns it on.
    pub enabled: bool,
    /// The microphone by the id `capture::microphones` gives it; `None` is the system's own choice.
    pub microphone: Option<String>,
    /// The language spoken, by its code in `languages` (whisper's: `en`, `ml`); `None` lets it tell.
    pub language: Option<String>,
    /// The speech model chosen, by its id; `None` when none was, and then it is the one for the language spoken
    /// (`speech_model`).
    pub model: Option<String>,
    /// What was said is sent when the person stops talking, not put in the box first.
    pub send_when_stopped: bool,
    /// How long a pause in talking ends what was said, in milliseconds (send when stopped, and hands-free).
    pub pause_ms: u32,
    /// Every answer is read aloud as it comes.
    pub read_answers: bool,
    /// The language answers are read in, by its code in `languages`, as the person chose it; `None` when it is the
    /// language of the voice (settings kept before it was asked). A language QuickAI has no voice for is read with the
    /// default voice until the person uses one of their own.
    pub read_language: Option<String>,
    /// The voice to read in, by the name the speech program knows; `None` is its usual one.
    pub voice: Option<String>,
    /// 0.5 to 2, 1 is the usual speed.
    pub speed: f64,
    /// Hands-free shows the answers without reading them.
    pub hands_free_muted: bool,
    /// Symbols are read too (`#`, `/`, arrows, emoji…), by their names; off, they are left out.
    pub read_symbols: bool,
    /// What the microphone hears is cleaned up (`clean`, C232): the voice evened out, steady noise lowered, and the
    /// answer QuickAI reads taken out of it. On by default; when it cannot work, the microphone is used as it is.
    pub clean_mic: bool,
    /// What reads the answers aloud: English with Kokoro until the person chooses otherwise (QuickAI ships no voice:
    /// Kokoro is downloaded when they ask for it, and nothing is read until it is here).
    pub reader: Reader,
    /// The wake word (C231): off until the person turns it on.
    pub wake: WakeSettings,
}

/// The wake word a person says to start talking to QuickAI, and how a conversation it starts goes (C231).
#[derive(Clone, Debug, PartialEq)]
pub struct WakeSettings {
    /// QuickAI listens for the word while the voice is on. Off by default: the microphone is then open all the time.
    pub enabled: bool,
    /// The word, as the person typed it.
    pub word: String,
    /// How easily it wakes, 0 (seldom by mistake) to 1 (easily).
    pub sensitivity: f32,
    /// After an answer, how long it listens for more without the word, in seconds.
    pub follow_up_s: u32,
    /// "Thanks", "that is all", "goodbye" end the conversation.
    pub end_on_words: bool,
    /// The model may end the conversation, when it judges the person is done.
    pub model_ends: bool,
    /// A soft tone when it wakes, and another when the conversation ends.
    pub tones: bool,
    /// When the word is said alone, QuickAI answers it aloud (`greeting`) before it listens for the question; said
    /// with the question, it is not answered. Read with the voice that reads the answers; without one, the tone.
    pub greet: bool,
    /// What it says then.
    pub greeting: String,
    /// It also listens while QuickAI's window is minimized.
    pub minimized: bool,
    /// It also listens for the ways the person's own recordings of the word were heard (C234), when there are any.
    pub learnt: bool,
}

/// The wake word until the person types another: a name the small English spotter knows, said alone. Measured
/// (2026-12-04) with ten of Kokoro's voices, three ways each, against 40 minutes of other speech: Octavia woke on 28 of
/// 30, Maximilian 27, Jarvis 25, Sebastian, Alexa and Cassandra 24, Theodore 20, Penelope 18, "Hey Sebastian" 10, and
/// words the model has to spell from letters ("Okapi") on none; none of these names woke it by mistake.
pub const DEFAULT_WAKE_WORD: &str = "Sebastian";
/// The choices of how long it listens for more after an answer.
pub const FOLLOW_UP_CHOICES: [u32; 4] = [4, 8, 15, 30];
/// What QuickAI says when the wake word is said alone, until the person types something else.
pub const DEFAULT_GREETING: &str = "Yes? How can I help?";

impl Default for WakeSettings {
    fn default() -> Self {
        WakeSettings {
            enabled: false,
            word: DEFAULT_WAKE_WORD.into(),
            sensitivity: 0.5,
            follow_up_s: 8,
            end_on_words: true,
            model_ends: true,
            tones: true,
            greet: true,
            greeting: DEFAULT_GREETING.into(),
            minimized: true,
            learnt: true,
        }
    }
}

impl WakeSettings {
    fn from_value(value: Option<&Value>) -> WakeSettings {
        let d = WakeSettings::default();
        let Some(v) = value.and_then(Value::as_object) else {
            return d;
        };
        let flag =
            |key: &str, default: bool| v.get(key).and_then(Value::as_bool).unwrap_or(default);
        WakeSettings {
            enabled: flag("enabled", d.enabled),
            word: v
                .get("word")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .unwrap_or(d.word),
            sensitivity: v
                .get("sensitivity")
                .and_then(Value::as_f64)
                .map(|s| (s as f32).clamp(0.0, 1.0))
                .unwrap_or(d.sensitivity),
            follow_up_s: v
                .get("follow_up_s")
                .and_then(Value::as_u64)
                .map(|s| (s as u32).clamp(2, 60))
                .unwrap_or(d.follow_up_s),
            end_on_words: flag("end_on_words", d.end_on_words),
            model_ends: flag("model_ends", d.model_ends),
            tones: flag("tones", d.tones),
            greet: flag("greet", d.greet),
            greeting: v
                .get("greeting")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_string)
                .unwrap_or(d.greeting),
            minimized: flag("minimized", d.minimized),
            learnt: flag("learnt", d.learnt),
        }
    }

    /// Only what differs from the default; nothing when nothing does.
    fn to_value(&self) -> Option<Value> {
        let d = WakeSettings::default();
        let mut map = serde_json::Map::new();
        if self.enabled != d.enabled {
            map.insert("enabled".into(), json!(self.enabled));
        }
        if self.word != d.word {
            map.insert("word".into(), json!(self.word));
        }
        if (self.sensitivity - d.sensitivity).abs() > 0.001 {
            map.insert(
                "sensitivity".into(),
                json!((self.sensitivity * 100.0).round() / 100.0),
            );
        }
        if self.follow_up_s != d.follow_up_s {
            map.insert("follow_up_s".into(), json!(self.follow_up_s));
        }
        if self.greeting != d.greeting {
            map.insert("greeting".into(), json!(self.greeting));
        }
        for (key, now, default) in [
            ("end_on_words", self.end_on_words, d.end_on_words),
            ("model_ends", self.model_ends, d.model_ends),
            ("tones", self.tones, d.tones),
            ("greet", self.greet, d.greet),
            ("minimized", self.minimized, d.minimized),
            ("learnt", self.learnt, d.learnt),
        ] {
            if now != default {
                map.insert(key.into(), json!(now));
            }
        }
        (!map.is_empty()).then_some(Value::Object(map))
    }
}

/// What reads the answers aloud. `voice` (in `VoiceSettings`) is the voice in it: a speaker's name of a pack, the
/// number of a speaker of a folder's voice, or the voice a speech server is asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Reader {
    /// Nothing reads: the person chose none.
    None,
    /// A pack downloaded from `voices::VOICE_PACKS`, read by quickai-voice.
    Pack(String),
    /// A folder of a voice sherpa-onnx can read, the person's own, read by quickai-voice.
    Folder(String),
    /// A speech server that speaks OpenAI's `/v1/audio/speech` (for voices quickai-voice cannot run): its address,
    /// the model to ask for, and its key when it wants one. What it sends back is played by quickai-voice.
    Server {
        url: String,
        model: String,
        key: String,
    },
    /// A program of the person's own that reads its input aloud (a shell line).
    Program(String),
}

impl Reader {
    fn to_value(&self) -> Option<Value> {
        match self {
            Reader::None => Some(json!({ "kind": "none" })),
            Reader::Pack(id) => Some(json!({ "kind": "pack", "id": id })),
            Reader::Folder(path) => Some(json!({ "kind": "folder", "path": path })),
            Reader::Server { url, model, key } => {
                Some(json!({ "kind": "server", "url": url, "model": model, "key": key }))
            }
            Reader::Program(command) => Some(json!({ "kind": "program", "command": command })),
        }
    }

    fn from_value(value: Option<&Value>) -> Reader {
        let Some(v) = value.and_then(Value::as_object) else {
            return Reader::None;
        };
        let text = |key: &str| {
            v.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string()
        };
        match v.get("kind").and_then(Value::as_str) {
            Some("pack") if !text("id").is_empty() => Reader::Pack(text("id")),
            Some("folder") if !text("path").is_empty() => Reader::Folder(text("path")),
            Some("server") => Reader::Server {
                url: text("url"),
                model: text("model"),
                key: text("key"),
            },
            Some("program") if !text("command").is_empty() => Reader::Program(text("command")),
            _ => Reader::None,
        }
    }
}

impl Default for VoiceSettings {
    fn default() -> Self {
        VoiceSettings {
            enabled: false,
            microphone: None,
            language: None,
            model: None,
            send_when_stopped: false,
            pause_ms: DEFAULT_PAUSE_MS,
            read_answers: false,
            read_language: None,
            voice: None,
            speed: 1.0,
            hands_free_muted: false,
            read_symbols: false,
            clean_mic: true,
            reader: Reader::Pack(super::voices::DEFAULT_PACK.into()),
            wake: WakeSettings::default(),
        }
    }
}

impl VoiceSettings {
    /// The language spoken: the one chosen, else the system's.
    pub fn spoken(&self) -> Option<&str> {
        match &self.language {
            Some(chosen) => Some(chosen),
            None => languages::of_the_system(),
        }
    }

    /// The language `model` is told that is spoken: the one chosen. None chosen, it tells it itself from what is said, but
    /// TinyASR cannot, and is told the system's.
    pub fn told(&self, model: &SpeechModel) -> Option<String> {
        match model.engine {
            SpeechEngine::Tiny => self.spoken().map(str::to_string),
            _ => self.language.clone(),
        }
    }

    /// The speech model that writes down: the one chosen, else the default for the language spoken (`default_model`), also
    /// when TinyASR was chosen and does not know that language.
    pub fn speech_model(&self) -> &'static SpeechModel {
        self.model
            .as_deref()
            .and_then(|id| match id {
                TINY => tiny(self.spoken()),
                id => speech_model(id),
            })
            .unwrap_or_else(|| default_model(self.spoken()))
    }

    /// Read from what the settings keep; what is missing or wrong is the default.
    pub fn from_value(value: Option<&Value>) -> VoiceSettings {
        let d = VoiceSettings::default();
        let Some(v) = value.and_then(Value::as_object) else {
            return d;
        };
        let text = |key: &str| {
            v.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        };
        let flag =
            |key: &str, default: bool| v.get(key).and_then(Value::as_bool).unwrap_or(default);
        VoiceSettings {
            enabled: flag("enabled", d.enabled),
            microphone: text("microphone"),
            language: text("language"),
            model: text("model").filter(|m| m == TINY || speech_model(m).is_some()),
            send_when_stopped: flag("send_when_stopped", d.send_when_stopped),
            pause_ms: v
                .get("pause_ms")
                .and_then(Value::as_u64)
                .map(|ms| (ms as u32).clamp(MIN_PAUSE_MS, MAX_PAUSE_MS))
                .unwrap_or(d.pause_ms),
            read_answers: flag("read_answers", d.read_answers),
            read_language: text("read_language"),
            voice: text("voice"),
            speed: v
                .get("speed")
                .and_then(Value::as_f64)
                .map(|s| s.clamp(0.5, 2.0))
                .unwrap_or(d.speed),
            hands_free_muted: flag("hands_free_muted", d.hands_free_muted),
            read_symbols: flag("read_symbols", d.read_symbols),
            clean_mic: flag("clean_mic", d.clean_mic),
            // English with Kokoro unless something else was chosen (none, among them)
            reader: match v.get("reader") {
                None => d.reader,
                given => Reader::from_value(given),
            },
            wake: WakeSettings::from_value(v.get("wake")),
        }
    }

    /// What the settings keep: only what differs from the default, and nothing when nothing does.
    pub fn to_value(&self) -> Option<Value> {
        let d = VoiceSettings::default();
        let mut map = serde_json::Map::new();
        if self.enabled != d.enabled {
            map.insert("enabled".into(), json!(self.enabled));
        }
        if let Some(m) = &self.microphone {
            map.insert("microphone".into(), json!(m));
        }
        if let Some(l) = &self.language {
            map.insert("language".into(), json!(l));
        }
        if let Some(m) = &self.model {
            map.insert("model".into(), json!(m));
        }
        if self.send_when_stopped != d.send_when_stopped {
            map.insert("send_when_stopped".into(), json!(self.send_when_stopped));
        }
        if self.pause_ms != d.pause_ms {
            map.insert("pause_ms".into(), json!(self.pause_ms));
        }
        if self.read_answers != d.read_answers {
            map.insert("read_answers".into(), json!(self.read_answers));
        }
        if let Some(l) = &self.read_language {
            map.insert("read_language".into(), json!(l));
        }
        if let Some(v) = &self.voice {
            map.insert("voice".into(), json!(v));
        }
        if (self.speed - d.speed).abs() > 0.001 {
            map.insert("speed".into(), json!((self.speed * 100.0).round() / 100.0));
        }
        if self.clean_mic != d.clean_mic {
            map.insert("clean_mic".into(), json!(self.clean_mic));
        }
        if self.hands_free_muted != d.hands_free_muted {
            map.insert("hands_free_muted".into(), json!(self.hands_free_muted));
        }
        if self.read_symbols != d.read_symbols {
            map.insert("read_symbols".into(), json!(self.read_symbols));
        }
        if self.reader != d.reader {
            if let Some(reader) = self.reader.to_value() {
                map.insert("reader".into(), reader);
            }
        }
        if let Some(wake) = self.wake.to_value() {
            map.insert("wake".into(), wake);
        }
        (!map.is_empty()).then_some(Value::Object(map))
    }
}

/// What writes down with a speech model: quickai-whisper (whisper.cpp), quickai-voice `--hear` (sherpa-onnx), or QuickAI
/// itself (TinyASR).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechEngine {
    Whisper,
    /// Meta's Omnilingual ASR: 1600 languages, the ones whisper writes poorly among them; it tells the language itself,
    /// and writes without capitals or punctuation.
    Omnilingual,
    /// Parakeet (NVIDIA NeMo's transducer), for 25 languages of Europe (`languages::parakeet_hears`): it tells the
    /// language itself, and writes with capitals and punctuation. Four files, the encoder first.
    Parakeet,
    /// TinyASR (C249): a small pack for a few languages each (`tiny_packs`), which QuickAI runs itself. It is told the one
    /// language to listen for, and writes with capitals and punctuation.
    Tiny,
    /// Not a model that writes down: the wake word's spotter (`WAKE_MODEL`), run by quickai-voice `--wake`.
    Spotter,
}

/// A file of a speech model, pinned: its name in the repository (and on this computer), its size and its hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeechFile {
    pub name: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// Where a speech model's files come from, pinned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechSource {
    /// Each file from a Hugging Face repository at one commit.
    HuggingFace {
        repo: &'static str,
        commit: &'static str,
        /// The folder of the repository the files are in, with its `/`; empty for the repository itself.
        inside: &'static str,
    },
    /// One .tar.bz2 archive (of sherpa-onnx's releases on GitHub) holding the files in its folder `inner`.
    Archive {
        url: &'static str,
        name: &'static str,
        bytes: u64,
        sha256: &'static str,
        inner: &'static str,
    },
}

/// A speech model, pinned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeechModel {
    pub id: &'static str,
    pub name: &'static str,
    pub engine: SpeechEngine,
    pub source: SpeechSource,
    /// The folder of the speech models folder its files are kept in; empty for the folder itself.
    pub folder: &'static str,
    /// Its files, the model first.
    pub files: &'static [SpeechFile],
    /// What it is good for, in a few words.
    pub about: &'static str,
}

/// whisper's files: `ggerganov/whisper.cpp` on Hugging Face at one commit (2024-10-29).
const WHISPER: SpeechSource = SpeechSource::HuggingFace {
    repo: "ggerganov/whisper.cpp",
    commit: "5359861c739e955e79d9a303bcbc70fb988958b1",
    inside: "",
};

/// The tokens of Omnilingual ASR's v2 models, the same for both sizes.
const OMNILINGUAL_TOKENS: SpeechFile = SpeechFile {
    name: "tokens.txt",
    bytes: 90_630,
    sha256: "7d99997ef207ff14c2cfe825f2aa037528ea250113cc3c6392bfe49326884ba6",
};

/// The models that are one for every language, whisper's smallest first, then Parakeet, then Omnilingual's; TinyASR's packs
/// are in `tiny_packs`, and `offered` has them all. The bundled packages carry Whisper base and Parakeet.
pub const SPEECH_MODELS: [SpeechModel; 6] = [
    SpeechModel {
        id: "base",
        name: "Whisper base",
        engine: SpeechEngine::Whisper,
        source: WHISPER,
        folder: "",
        files: &[SpeechFile {
            name: "ggml-base-q8_0.bin",
            bytes: 81_768_585,
            sha256: "c577b9a86e7e048a0b7eada054f4dd79a56bbfa911fbdacf900ac5b567cbb7d9",
        }],
        about: "Quick; clear speech in a quiet room",
    },
    SpeechModel {
        id: "small",
        name: "Whisper small",
        engine: SpeechEngine::Whisper,
        source: WHISPER,
        folder: "",
        files: &[SpeechFile {
            name: "ggml-small-q8_0.bin",
            bytes: 264_464_607,
            sha256: "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f",
        }],
        about: "Hears accents, noise and other languages better than Whisper base; slower",
    },
    SpeechModel {
        id: "turbo",
        name: "Whisper large turbo",
        engine: SpeechEngine::Whisper,
        source: WHISPER,
        folder: "",
        files: &[SpeechFile {
            name: "ggml-large-v3-turbo-q5_0.bin",
            bytes: 574_041_195,
            sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        }],
        about: "Hears best; slow on a computer without a strong processor",
    },
    // Parakeet Ultra (C241): Moondream's further training of NVIDIA's parakeet-tdt-0.6b-v3 (both CC-BY-4.0), in 8 bits.
    // sherpa-onnx's archive of it on GitHub was replaced under the same name; a commit on Hugging Face stays as it is
    SpeechModel {
        id: "parakeet",
        name: "Parakeet Ultra",
        engine: SpeechEngine::Parakeet,
        source: SpeechSource::HuggingFace {
            repo: "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-ultra-int8",
            commit: "4b0343cafa24552cee726dedd0c36d7aaf97d87d",
            inside: "",
        },
        folder: "parakeet-tdt-0.6b-ultra",
        files: &[
            SpeechFile {
                name: "encoder.int8.onnx",
                bytes: 653_312_951,
                sha256: "11c856ea0e80397aeff33bdb14ff80e7adf67d331da1797626a9c57b16aa1250",
            },
            SpeechFile {
                name: "decoder.int8.onnx",
                bytes: 11_845_274,
                sha256: "1fab98fe6c12aded87d2da66272cc9e148d0a0044ce3850a12fe56302ec4a922",
            },
            SpeechFile {
                name: "joiner.int8.onnx",
                bytes: 6_355_277,
                sha256: "8a71aaccfdba3d451775507a889afd2257d2e754463fd81095a8c8f290f924c2",
            },
            SpeechFile {
                name: "tokens.txt",
                bytes: 93_939,
                sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
            },
        ],
        about: "English and 24 more languages of Europe: accurate, also with people talking nearby, and quick; uses \
                1 GB of memory, more for a long recording",
    },
    // Omnilingual ASR v2 (2026-02-05), 300M in 8 bits: only in sherpa-onnx's release, as one archive
    SpeechModel {
        id: "omnilingual",
        name: "Omnilingual",
        engine: SpeechEngine::Omnilingual,
        source: SpeechSource::Archive {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/\
                  sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-v2-int8-2026-02-05.tar.bz2",
            name: "sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-v2-int8-2026-02-05.tar.bz2",
            bytes: 292_313_120,
            sha256: "951b32409aade32bd525310bb39e9666773ba3fc611a39e817f620936d76c631",
            inner: "sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-v2-int8-2026-02-05",
        },
        folder: "omnilingual-asr-300m-v2",
        files: &[
            SpeechFile {
                name: "model.int8.onnx",
                bytes: 365_841_453,
                sha256: "e3042b2f3b3ef0af2211bf99d2b4bf94a21f5ac0e9898827e7dd6d003a860e91",
            },
            OMNILINGUAL_TOKENS,
        ],
        about: "1600 languages, for one that neither Parakeet nor TinyASR knows; quick; no capitals or punctuation",
    },
    // Omnilingual ASR v2 (2026-02-05), 1B in 8 bits
    SpeechModel {
        id: "omnilingual-large",
        name: "Omnilingual large",
        engine: SpeechEngine::Omnilingual,
        source: SpeechSource::HuggingFace {
            repo: "csukuangfj2/sherpa-onnx-omnilingual-asr-1600-languages-1B-ctc-v2-int8-2026-02-05",
            commit: "5243e02858d1428b8fbeeb5f7f1cc6fccf4d9433",
            inside: "",
        },
        folder: "omnilingual-asr-1b-v2",
        files: &[
            SpeechFile {
                name: "model.int8.onnx",
                bytes: 1_032_239_439,
                sha256: "8af72da192fc2c8567c328d4f8059bdf47f182a0369077893c295ef39740c637",
            },
            OMNILINGUAL_TOKENS,
        ],
        about: "1600 languages, more accurately; slower, and uses 2 GB of memory; no capitals or punctuation",
    },
];

/// The wake word's model (C231): sherpa-onnx's keyword spotter for English, a streaming transducer of 3.3M parameters
/// trained on GigaSpeech (k2-fsa, Apache-2.0), in 8 bits. It spots a word typed as text, with no training: the text
/// is made into the model's tokens with its `bpe.model` (`wake::Tokenizer`). It spots words it learnt (names among
/// them) well, and words it has to spell from letters poorly. The archive also holds the model in 32 bits, which is
/// not kept.
pub const WAKE_MODEL: SpeechModel = SpeechModel {
    id: "wake-en",
    name: "Wake word (English)",
    engine: SpeechEngine::Spotter,
    source: SpeechSource::Archive {
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/\
              sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2",
        name: "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2",
        bytes: 17_626_723,
        sha256: "f170013b4716e41b62b9bfd809687c207cef798ef9bc6534d524e17af9b6561a",
        inner: "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01",
    },
    folder: "wake-gigaspeech-3.3m",
    files: &[
        SpeechFile {
            name: "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            bytes: 4_807_159,
            sha256: "1e721676515bcd42a186979733981213c66c80db680e1cc582dfedf3be76e678",
        },
        SpeechFile {
            name: "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            bytes: 277_985,
            sha256: "e40ff43297abe815e8898494c17e71bba2152d9d40fa3eb803f75d0f7533329a",
        },
        SpeechFile {
            name: "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            bytes: 163_380,
            sha256: "eae9da0c7e1e6c6a3f4cc42d167899c388f6c6701b94cb96320e4f55df79624c",
        },
        SpeechFile {
            name: "tokens.txt",
            bytes: 5_006,
            sha256: "fd2ded4050a55d2b1578870ba8697d02371980217806b7558bd0a5cc60f3ba53",
        },
        SpeechFile {
            name: "bpe.model",
            bytes: 244_837,
            sha256: "c8a2a0129c4ab8e463164c142f82d25649661b122c8cd0b7aab5c9e80b90ad24",
        },
    ],
    about: "Listens for the wake word; English",
};

/// The id TinyASR is chosen by, whichever of its packs the language spoken takes.
pub const TINY: &str = "tinyasr";

/// The model of `id`, for those that are one for every language (`SPEECH_MODELS`).
pub fn speech_model(id: &str) -> Option<&'static SpeechModel> {
    SPEECH_MODELS.iter().find(|m| m.id == id)
}

impl SpeechModel {
    /// What is downloaded for it: (address, name it is kept under, bytes, sha256) for each file, or the archive.
    pub fn downloads(&self) -> Vec<(String, &'static str, u64, &'static str)> {
        match self.source {
            SpeechSource::HuggingFace {
                repo,
                commit,
                inside,
            } => self
                .files
                .iter()
                .map(|f| {
                    (
                        format!(
                            "https://huggingface.co/{repo}/resolve/{commit}/{inside}{}",
                            f.name
                        ),
                        f.name,
                        f.bytes,
                        f.sha256,
                    )
                })
                .collect(),
            SpeechSource::Archive {
                url,
                name,
                bytes,
                sha256,
                ..
            } => vec![(url.to_string(), name, bytes, sha256)],
        }
    }

    /// What it is good for, as the Settings say it: `about`, or for TinyASR, whose packs have only the names of their
    /// languages there, those and what is true of all of them.
    pub fn about_words(&self) -> String {
        match self.engine {
            SpeechEngine::Tiny => format!(
                "{}: accurate and quick, with little memory. Each other language has a pack of its own.",
                self.about
            ),
            _ => self.about.to_string(),
        }
    }

    /// The bytes of all its files.
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// `82 MB`, `1.0 GB`.
    pub fn size_words(&self) -> String {
        let bytes = self.bytes() as f64;
        if bytes >= 1e9 {
            format!("{:.1} GB", bytes / 1e9)
        } else {
            format!("{} MB", (bytes / 1e6).round())
        }
    }

    /// The folder its files are kept in, in the speech models folder `dir`.
    pub fn dir_in(&self, dir: &Path) -> PathBuf {
        if self.folder.is_empty() {
            dir.to_path_buf()
        } else {
            dir.join(self.folder)
        }
    }

    /// Where it is on this computer: the package's own (`bundled`), then the one downloaded (`user`), as the path of its
    /// model file. Every file is there, whole: a file of the wrong size (cut short) is not it.
    pub fn found_in(&self, bundled: &Path, user: &Path) -> Option<PathBuf> {
        [bundled, user].into_iter().find_map(|dir| {
            let dir = self.dir_in(dir);
            self.files
                .iter()
                .all(|f| std::fs::metadata(dir.join(f.name)).is_ok_and(|m| m.len() == f.bytes))
                .then(|| dir.join(self.files[0].name))
        })
    }

    /// Unpacks its downloaded archive (`archive`, in the speech models folder `root`) into its folder, replacing what
    /// was there, and removes the archive. Nothing for a model of separate files.
    pub fn install_archive(&self, archive: &Path, root: &Path) -> Result<(), String> {
        use crate::prims::install::{unpack_archive, ArchiveKind};
        let SpeechSource::Archive { name, inner, .. } = self.source else {
            return Ok(());
        };
        let staging = root.join(format!(".unpacking-{}", self.id));
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::create_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
        unpack_archive(ArchiveKind::TarBz2, archive, &staging, &[])?;
        let unpacked = staging.join(inner);
        let whole = self
            .files
            .iter()
            .all(|f| std::fs::metadata(unpacked.join(f.name)).is_ok_and(|m| m.len() == f.bytes));
        if !whole {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!("{name} did not hold the speech model"));
        }
        // only its files are kept: an archive may also hold the model in another precision, and tests
        if let Ok(entries) = std::fs::read_dir(&unpacked) {
            for entry in entries.flatten() {
                let keep = entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| self.files.iter().any(|f| f.name == n));
                if !keep {
                    let path = entry.path();
                    let _ = if path.is_dir() {
                        std::fs::remove_dir_all(&path)
                    } else {
                        std::fs::remove_file(&path)
                    };
                }
            }
        }
        let target = self.dir_in(root);
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&unpacked, &target).map_err(|e| format!("{}: {e}", target.display()))?;
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_file(archive);
        Ok(())
    }
}

/// The speech model Settings suggests for a language (by whisper's code) that neither Parakeet nor TinyASR knows and whisper
/// writes poorly (not measured: whisper writes their neighbours poorly).
///
/// For the languages TinyASR knows it is the choice where Parakeet is not (C249). Measured (2027-01) with Malayalam, words wrong in
/// a hundred: TinyASR 16 to 40, Omnilingual large 25 to 58, Omnilingual 36 to 70, Whisper base and small over 100. Its
/// authors' measurements of the other languages (FLEURS and Common Voice) put it before Omnilingual in every one, and
/// before Whisper but for `TURBO_AS_GOOD`.
pub const SUGGESTED: [(&str, &str); 3] = [
    ("ne", "omnilingual"),
    ("sa", "omnilingual"),
    ("sd", "omnilingual"),
];

/// Of the languages both Parakeet and TinyASR know, those TinyASR writes with fewer mistakes (C250, `tools/asr-trial`:
/// 100 recordings of FLEURS and 100 of Common Voice in each language where it was not clear; words wrong in a hundred from
/// 7 to 23 in Latvian, to 13 to 15 in Swedish). In Finnish, Hungarian and Romanian the two are as good, and it is Parakeet.
pub const TINY_BEFORE_PARAKEET: [&str; 11] = [
    "bg", "cs", "da", "el", "et", "hr", "lt", "lv", "sk", "sl", "sv",
];

/// Of the languages Parakeet is the choice for, those Whisper large turbo writes with more than twice its mistakes (C241:
/// Maltese 72 % of the words wrong to 25 %). In the others the two are about as good.
const TURBO_WRITES_POORLY: [&str; 1] = ["mt"];

/// Of the languages TinyASR is the choice for, those Whisper large turbo writes about as well.
const TURBO_AS_GOOD: [&str; 8] = ["da", "id", "ja", "ko", "ms", "sv", "tr", "zh"];

/// TinyASR's pack for `language`, when it knows it.
pub fn tiny(language: Option<&str>) -> Option<&'static SpeechModel> {
    Some(super::tiny_packs::pack_for(language?)?.0)
}

/// The better of Parakeet and TinyASR for `language`, of those that know it (C250); Parakeet, which tells the language
/// itself, when it is not known (C248).
fn better_of_the_two(language: Option<&str>) -> Option<&'static SpeechModel> {
    match language {
        Some(l) if !languages::parakeet_hears(l) || TINY_BEFORE_PARAKEET.contains(&l) => {
            tiny(language)
        }
        _ => speech_model("parakeet"),
    }
}

/// The model used while the person has chosen none: the better of Parakeet and TinyASR, else Whisper base.
pub fn default_model(language: Option<&str>) -> &'static SpeechModel {
    better_of_the_two(language).unwrap_or(&SPEECH_MODELS[0])
}

/// The model recommended for `language`, as the list of models marks it: the better of Parakeet and TinyASR, else the one
/// `SUGGESTED` names, else Omnilingual for those whisper does not know; `None` where nothing was measured to be better.
pub fn recommended(language: Option<&str>) -> Option<&'static SpeechModel> {
    better_of_the_two(language).or_else(|| {
        let code = language?;
        match SUGGESTED.iter().find(|(c, _)| *c == code) {
            Some((_, id)) => speech_model(id),
            None if languages::language(code).is_some_and(|l| !l.whisper) => {
                speech_model("omnilingual")
            }
            None => None,
        }
    })
}

/// The models the Settings offer for `language`, in the order they are preferred: the better of Parakeet and TinyASR, the
/// other of them (TinyASR only when it knows the language), then Whisper's and Omnilingual's.
pub fn offered(language: Option<&str>) -> Vec<&'static SpeechModel> {
    let mut all: Vec<&'static SpeechModel> = better_of_the_two(language)
        .into_iter()
        .chain(speech_model("parakeet"))
        .chain(tiny(language))
        .chain(&SPEECH_MODELS)
        .collect();
    let mut seen: Vec<&str> = Vec::new();
    all.retain(|m| {
        !seen.contains(&m.id) && {
            seen.push(m.id);
            true
        }
    });
    all
}

/// The model suggested for `language`, when one is, and `current` is a poorer choice for it. Where Parakeet is the better of
/// the two, it is suggested over all but TinyASR, which is small and about as good, and Whisper large turbo
/// (`TURBO_WRITES_POORLY`); where TinyASR is, over all but Whisper large turbo where that is as good (`TURBO_AS_GOOD`).
/// Else for a language whisper does not know (`languages::Language::whisper`) or writes poorly (`SUGGESTED`), Omnilingual
/// over Whisper and Parakeet; else, with Parakeet in use for a language it does not know, Whisper small.
pub fn suggestion(language: &str, current: &SpeechModel) -> Option<&'static SpeechModel> {
    use SpeechEngine::{Parakeet, Tiny, Whisper};
    if let Some(best) = better_of_the_two(Some(language)) {
        let turbo = current.id == "turbo";
        let as_good = current.engine == Tiny
            || match best.engine {
                Parakeet => {
                    current.engine == Parakeet
                        || (turbo && !TURBO_WRITES_POORLY.contains(&language))
                }
                _ => turbo && TURBO_AS_GOOD.contains(&language),
            };
        return (!as_good).then_some(best);
    }
    // Parakeet writes a language it does not know as one it does
    let deaf = current.engine == Parakeet;
    let named = SUGGESTED.iter().any(|(code, _)| *code == language);
    if named || !languages::whisper_hears(language) {
        return speech_model("omnilingual").filter(|_| deaf || current.engine == Whisper);
    }
    speech_model("small").filter(|_| deaf)
}

/// Why `better` is suggested for `language` over `current` (`suggestion`), as Settings says it.
pub fn suggestion_words(language: &str, current: &SpeechModel, better: &SpeechModel) -> String {
    use super::languages::{name, parakeet_hears, whisper_hears};
    let (language_name, size) = (name(language), better.size_words());
    if current.engine == SpeechEngine::Parakeet && !parakeet_hears(language) {
        format!(
            "{} does not know {language_name}: {} ({size}) hears it.",
            current.name, better.name
        )
    } else if current.engine == SpeechEngine::Whisper && !whisper_hears(language) {
        format!(
            "Whisper does not know {language_name}: {} ({size}) hears it.",
            better.name
        )
    } else if matches!(better.engine, SpeechEngine::Parakeet | SpeechEngine::Tiny) {
        format!(
            "For {language_name}, {} ({size}) is more accurate than {}.",
            better.name, current.name
        )
    } else {
        format!(
            "For {language_name}, {} ({size}) should be more accurate than {}.",
            better.name, current.name
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p3_i79_the_defaults_are_kept_as_nothing_and_a_choice_comes_back() {
        assert_eq!(VoiceSettings::default().to_value(), None);
        assert_eq!(VoiceSettings::from_value(None), VoiceSettings::default());
        let chosen = VoiceSettings {
            enabled: true,
            microphone: Some("hw:CARD=USB,DEV=0".into()),
            language: Some("ml".into()),
            model: Some("small".into()),
            send_when_stopped: true,
            pause_ms: 800,
            read_answers: true,
            read_language: Some("ka".into()),
            voice: Some("en-gb".into()),
            speed: 1.25,
            hands_free_muted: true,
            read_symbols: true,
            clean_mic: false,
            reader: Reader::Server {
                url: "http://127.0.0.1:8880".into(),
                model: "kokoro".into(),
                key: String::new(),
            },
            wake: WakeSettings {
                enabled: true,
                word: "Octavia".into(),
                sensitivity: 0.75,
                follow_up_s: 15,
                end_on_words: false,
                model_ends: false,
                tones: false,
                greet: false,
                greeting: "Good evening. What would you like?".into(),
                minimized: false,
                learnt: false,
            },
        };
        let kept = chosen.to_value().unwrap();
        assert_eq!(VoiceSettings::from_value(Some(&kept)), chosen);
    }

    #[test]
    fn answers_are_read_in_english_with_kokoro_unless_something_else_was_chosen() {
        let d = VoiceSettings::default();
        assert_eq!(d.reader, Reader::Pack("kokoro".into()));
        assert_eq!(
            VoiceSettings::from_value(Some(&json!({ "enabled": true }))).reader,
            d.reader
        );
        // none chosen is kept as such, not taken for nothing chosen
        let none = VoiceSettings {
            reader: Reader::None,
            ..VoiceSettings::default()
        };
        let kept = none.to_value().unwrap();
        assert_eq!(kept["reader"], json!({ "kind": "none" }));
        assert_eq!(VoiceSettings::from_value(Some(&kept)).reader, Reader::None);
    }

    #[test]
    fn voice_is_off_until_it_is_turned_on() {
        assert!(!VoiceSettings::default().enabled);
        assert!(!VoiceSettings::from_value(Some(&json!({ "read_answers": true }))).enabled);
        let on = VoiceSettings {
            enabled: true,
            ..VoiceSettings::default()
        };
        assert_eq!(on.to_value(), Some(json!({ "enabled": true })));
        assert!(VoiceSettings::from_value(on.to_value().as_ref()).enabled);
    }

    #[test]
    fn what_is_wrong_in_the_settings_is_the_default() {
        let odd = json!({ "model": "huge", "speed": 9, "language": " ", "read_answers": "yes" });
        let read = VoiceSettings::from_value(Some(&odd));
        assert_eq!(read.model, None);
        assert_eq!(read.speed, 2.0);
        assert_eq!(read.language, None);
        assert!(!read.read_answers);
    }

    #[test]
    fn p3_i96_parakeet_is_suggested_for_the_languages_it_knows_and_another_for_the_rest() {
        let model = |id| speech_model(id).unwrap();
        // Parakeet for the languages it knows and writes better than TinyASR, over all but TinyASR, and Whisper large turbo
        // but in Maltese
        for code in languages::PARAKEET {
            assert!(languages::whisper_hears(code), "{code}");
            if TINY_BEFORE_PARAKEET.contains(&code) {
                continue;
            }
            for (current, better) in [
                ("base", Some("parakeet")),
                ("small", Some("parakeet")),
                ("omnilingual", Some("parakeet")),
                (
                    "turbo",
                    TURBO_WRITES_POORLY.contains(&code).then_some("parakeet"),
                ),
                ("parakeet", None),
            ] {
                assert_eq!(
                    suggestion(code, model(current)).map(|m| m.id),
                    better,
                    "{code} over {current}"
                );
            }
            if let Some(pack) = tiny(Some(code)) {
                assert_eq!(suggestion(code, pack), None, "{code}");
            }
        }
        for (code, current, better) in [
            // nothing for a language only Whisper knows, but over Parakeet
            ("sw", "base", None),
            ("sw", "parakeet", Some("small")),
            // Omnilingual for those Whisper does not know or writes poorly, and nothing over an Omnilingual
            ("zu", "parakeet", Some("omnilingual")),
            ("zu", "turbo", Some("omnilingual")),
            ("zu", "omnilingual-large", None),
            ("ne", "base", Some("omnilingual")),
            ("ne", "omnilingual-large", None),
        ] {
            assert_eq!(
                suggestion(code, model(current)).map(|m| m.id),
                better,
                "{code} over {current}"
            );
        }
        // and why, in words true of the model in use
        let words = |code, current| {
            suggestion_words(
                code,
                model(current),
                suggestion(code, model(current)).unwrap(),
            )
        };
        assert!(
            words("de", "base").starts_with("For German, Parakeet Ultra (")
                && words("de", "base").ends_with(") is more accurate than Whisper base.")
        );
        assert_eq!(
            words("ja", "parakeet"),
            format!(
                "Parakeet Ultra does not know Japanese: TinyASR ({}) hears it.",
                tiny(Some("ja")).unwrap().size_words()
            )
        );
        assert!(words("zu", "parakeet").starts_with("Parakeet Ultra does not know Zulu: "));
        assert!(words("zu", "base").starts_with("Whisper does not know Zulu: "));
        assert!(words("or", "omnilingual").ends_with(") is more accurate than Omnilingual."));
        assert!(words("ne", "base").ends_with("should be more accurate than Whisper base."));
    }

    /// C249, C250: TinyASR is the choice for the languages it knows and Parakeet does not, or that it writes better, over
    /// everything but Whisper large turbo where that is as good; the other models come after it.
    #[test]
    fn p3_i113_tinyasr_is_the_choice_after_parakeet() {
        let after: Vec<&str> = languages::LANGUAGES
            .iter()
            .map(|l| l.code)
            .filter(|c| {
                languages::tiny_hears(c)
                    && (!languages::parakeet_hears(c) || TINY_BEFORE_PARAKEET.contains(c))
            })
            .collect();
        assert_eq!(after.len(), 51 + TINY_BEFORE_PARAKEET.len(), "{after:?}");
        for code in TINY_BEFORE_PARAKEET {
            assert!(languages::parakeet_hears(code) && languages::tiny_hears(code));
            assert_eq!(offered(Some(code))[0].id, TINY);
            let parakeet = speech_model("parakeet").unwrap();
            let words = suggestion_words(code, parakeet, tiny(Some(code)).unwrap());
            assert!(
                words.ends_with(") is more accurate than Parakeet Ultra."),
                "{words}"
            );
        }
        for code in after {
            assert_eq!(default_model(Some(code)).engine, SpeechEngine::Tiny);
            assert_eq!(recommended(Some(code)).unwrap().id, TINY, "{code}");
            for m in &SPEECH_MODELS {
                let as_good = m.id == "turbo" && TURBO_AS_GOOD.contains(&code);
                assert_eq!(
                    suggestion(code, m).map(|m| m.id),
                    (!as_good).then_some(TINY),
                    "{code} over {}",
                    m.id
                );
            }
        }
        // the list: the preferred first, TinyASR only where it knows the language
        let ids = |l| offered(l).iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(Some("ml"))[..3], [TINY, "parakeet", "base"]);
        assert_eq!(ids(Some("en"))[..3], ["parakeet", TINY, "base"]);
        assert_eq!(ids(Some("zu"))[..2], ["parakeet", "base"]);
        assert_eq!(ids(None).len(), SPEECH_MODELS.len());
        assert_eq!(ids(Some("ml")).len(), SPEECH_MODELS.len() + 1);
        // chosen, it follows the language, and gives way to the default where it does not know it; it stays chosen
        let mut s = VoiceSettings {
            model: Some(TINY.into()),
            ..VoiceSettings::default()
        };
        for (code, file) in [
            ("ml", "ta-te-kn-ml.tzf.gz"),
            ("en", "en-ru-uk.tzf.gz"),
            ("zu", "ggml-base-q8_0.bin"),
            ("mt", "encoder.int8.onnx"),
            ("hi", "hi-mr-ur.tzf.gz"),
        ] {
            s.language = Some(code.into());
            assert_eq!(s.speech_model().files[0].name, file, "{code}");
            assert_eq!(VoiceSettings::from_value(s.to_value().as_ref()), s);
        }
        // it is told the language, the system's when none is chosen; the others tell it themselves
        assert_eq!(s.told(s.speech_model()).as_deref(), Some("hi"));
        s.language = None;
        let pack = tiny(Some("ml")).unwrap();
        assert_eq!(s.told(pack).as_deref(), s.spoken());
        assert_eq!(s.told(speech_model("parakeet").unwrap()), None);
        assert_eq!(pack.size_words(), "41 MB");
        assert!(pack
            .about_words()
            .starts_with("Tamil, Telugu, Kannada and Malayalam: "));
    }

    /// C248, C249: with no model chosen it is Parakeet for the languages it knows and where the language is not known, TinyASR
    /// for the others it knows, and Whisper base for the rest; a model chosen is used whatever the language, Whisper base
    /// too, and is kept as chosen.
    #[test]
    fn p3_i110_parakeet_is_the_default_for_the_languages_it_knows() {
        for l in languages::LANGUAGES.iter() {
            let id = if languages::parakeet_hears(l.code) && !TINY_BEFORE_PARAKEET.contains(&l.code)
            {
                "parakeet"
            } else if languages::tiny_hears(l.code) {
                TINY
            } else {
                "base"
            };
            assert_eq!(default_model(Some(l.code)).id, id, "{}", l.code);
            // what is marked as recommended is never a model that something is suggested over
            if let Some(best) = recommended(Some(l.code)) {
                assert_eq!(suggestion(l.code, best), None, "{}", l.code);
            }
        }
        assert_eq!(default_model(None).id, "parakeet");
        assert_eq!(default_model(Some("nb")).id, TINY);
        assert_eq!(recommended(None).unwrap().id, "parakeet");
        assert_eq!(recommended(Some("en")).unwrap().id, "parakeet");
        assert_eq!(recommended(Some("hi")).unwrap().id, TINY);
        assert_eq!(recommended(Some("zu")).unwrap().id, "omnilingual");
        assert_eq!(recommended(Some("sw")), None);
        let mut s = VoiceSettings {
            language: Some("en".into()),
            ..VoiceSettings::default()
        };
        assert_eq!(s.speech_model().id, "parakeet");
        s.model = Some("base".into());
        assert_eq!(s.speech_model().id, "base");
        assert_eq!(
            s.to_value(),
            Some(json!({"language": "en", "model": "base"}))
        );
        assert_eq!(VoiceSettings::from_value(s.to_value().as_ref()), s);
        s.model = None;
        s.language = Some("sw".into());
        assert_eq!(s.speech_model().id, "base");
    }

    #[test]
    fn the_models_suggested_are_there_and_kept_where_the_downloader_takes_them() {
        for (code, id) in SUGGESTED {
            assert!(languages::language(code).is_some(), "{code}");
            assert!(speech_model(id).is_some(), "{id} is not a model");
            assert!(!languages::tiny_hears(code), "{code}");
        }
        for code in TURBO_AS_GOOD {
            assert!(
                languages::tiny_hears(code)
                    && (!languages::parakeet_hears(code) || TINY_BEFORE_PARAKEET.contains(&code)),
                "{code}"
            );
        }
        // a model of separate files is kept in a folder the downloader takes
        for model in SPEECH_MODELS.iter().chain(&super::super::tiny_packs::PACKS) {
            assert!(
                model.folder.is_empty() || quickai_core::lookup::present::is_place(model.folder),
                "{}",
                model.folder
            );
        }
    }

    #[test]
    fn a_model_is_found_where_it_is_whole() {
        let dir = std::env::temp_dir().join(format!("quickai-speech-{}", std::process::id()));
        let (bundled, user) = (dir.join("bundled"), dir.join("user"));
        std::fs::create_dir_all(&user).unwrap();
        let base = &SPEECH_MODELS[0];
        assert_eq!(base.found_in(&bundled, &user), None);
        let file = std::fs::File::create(user.join(base.files[0].name)).unwrap();
        file.set_len(base.bytes() - 1).unwrap();
        assert_eq!(
            base.found_in(&bundled, &user),
            None,
            "a file cut short is not it"
        );
        file.set_len(base.bytes()).unwrap();
        assert_eq!(
            base.found_in(&bundled, &user),
            Some(user.join("ggml-base-q8_0.bin"))
        );
        assert!(base.downloads()[0].0.ends_with(
            "/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base-q8_0.bin"
        ));
        assert_eq!(base.size_words(), "82 MB");

        // Omnilingual: its files in a folder of their own, every one of them there
        let omni = speech_model("omnilingual").unwrap();
        let folder = user.join("omnilingual-asr-300m-v2");
        std::fs::create_dir_all(&folder).unwrap();
        crate::testkit::files::hollow(&folder.join("model.int8.onnx"), omni.files[0].bytes);
        assert_eq!(
            omni.found_in(&bundled, &user),
            None,
            "its tokens are missing"
        );
        let tokens = std::fs::File::create(folder.join("tokens.txt")).unwrap();
        tokens.set_len(omni.files[1].bytes).unwrap();
        assert_eq!(
            omni.found_in(&bundled, &user),
            Some(folder.join("model.int8.onnx"))
        );
        // it comes as one archive; the large one as two files
        assert_eq!(omni.downloads().len(), 1);
        assert!(omni.downloads()[0]
            .0
            .ends_with("-300M-ctc-v2-int8-2026-02-05.tar.bz2"));
        assert_eq!(omni.size_words(), "366 MB");
        let large = speech_model("omnilingual-large").unwrap();
        assert_eq!(large.downloads().len(), 2);
        assert!(large.downloads()[1]
            .0
            .ends_with("/resolve/5243e02858d1428b8fbeeb5f7f1cc6fccf4d9433/tokens.txt"));
        assert_eq!(large.size_words(), "1.0 GB");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A downloaded archive is unpacked into the model's folder and removed; one that lacks a file is refused and
    /// leaves what was there.
    #[test]
    fn an_archive_is_unpacked_into_the_models_folder() {
        use crate::testkit::archives::{tar_bz2, Entry};
        let root =
            std::env::temp_dir().join(format!("quickai-speech-archive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // a model of the same source, with small files
        let small = SpeechModel {
            files: &[
                SpeechFile {
                    name: "model.int8.onnx",
                    bytes: 7,
                    sha256: "",
                },
                SpeechFile {
                    name: "tokens.txt",
                    bytes: 3,
                    sha256: "",
                },
            ],
            ..*speech_model("omnilingual").unwrap()
        };
        let SpeechSource::Archive { name, inner, .. } = small.source else {
            panic!("an archive");
        };
        let archive = root.join(name);
        std::fs::write(
            &archive,
            tar_bz2(&[
                Entry::file(&format!("{inner}/model.int8.onnx"), b"weights"),
                Entry::file(&format!("{inner}/tokens.txt"), b"a 0"),
                Entry::file(&format!("{inner}/README.md"), b"r"),
            ]),
        )
        .unwrap();
        small.install_archive(&archive, &root).unwrap();
        assert_eq!(
            small.found_in(&root.join("none"), &root),
            Some(root.join("omnilingual-asr-300m-v2/model.int8.onnx"))
        );
        assert!(!archive.exists(), "the archive is removed once unpacked");
        std::fs::write(
            &archive,
            tar_bz2(&[Entry::file(&format!("{inner}/tokens.txt"), b"a 0")]),
        )
        .unwrap();
        assert!(small.install_archive(&archive, &root).is_err());
        assert!(small.found_in(&root.join("none"), &root).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}
