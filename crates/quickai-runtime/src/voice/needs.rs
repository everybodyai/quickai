//! What talking to QuickAI needs that is not on this computer, in the version this QuickAI runs (C246).
//!
//! The programs, speech models and voices are pinned to one version each, and no other is used in their place: after
//! QuickAI is updated, one an earlier QuickAI downloaded counts as missing. Nothing comes by itself: the window shows
//! what is needed (`needs`) in one request, and once the person agrees all of it comes in one download (`download`) and
//! is put in its place (`install`).

use quickai_core::lookup::present::{Download, Piece};

use super::languages;
use super::settings::{
    speech_model, Reader, SpeechEngine, SpeechModel, SpeechSource, VoiceSettings, SPEECH_MODELS,
    WAKE_MODEL,
};
use super::voices::{
    self, Held, PackSource, VoicePack, VoiceProgram, ESPEAK_DATA, SPEECH_PROGRAM, VOICE_PROGRAM,
};
use crate::paths;

/// One thing to download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// quickai-voice.
    VoiceProgram,
    /// quickai-whisper.
    SpeechProgram,
    /// A speech model, or the wake word's.
    Speech(&'static SpeechModel),
    Voice(&'static VoicePack),
}

/// What the person does by voice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    /// What they say is written down.
    pub hear: bool,
    /// The wake word is listened for (what is said after it is written down).
    pub wake: bool,
    /// Answers are read aloud.
    pub read: bool,
}

impl Uses {
    pub const HEAR: Uses = Uses {
        hear: true,
        wake: false,
        read: false,
    };
    pub const WAKE: Uses = Uses {
        hear: true,
        wake: true,
        read: false,
    };
    pub const READ: Uses = Uses {
        hear: false,
        wake: false,
        read: true,
    };

    /// What the person has turned on or used before, by their settings and what an earlier download left: what a QuickAI
    /// that was updated asks for when it starts. A microphone never pressed is not among it, nor a voice only offered.
    pub fn in_use(settings: &VoiceSettings) -> Uses {
        if !settings.enabled {
            return Uses::default();
        }
        let hears = cfg!(feature = "voice");
        Uses {
            // (Whisper base downloaded and no model chosen: they talked to an earlier QuickAI, whose default it was; or the
            // package brought a model that is not the best for their language)
            hear: hears
                && (settings.wake.enabled
                    || Need::Speech(settings.speech_model()).here()
                    || keeps(settings).is_some()),
            wake: hears && settings.wake.enabled,
            read: match &settings.reader {
                Reader::None | Reader::Program(_) => false,
                Reader::Pack(id) => voices::voice_pack(id)
                    .is_some_and(|p| settings.read_answers || p.held() != Held::Not),
                Reader::Folder(path) => !path.trim().is_empty(),
                Reader::Server { url, .. } => !url.trim().is_empty(),
            },
        }
    }

    pub fn and(self, other: Uses) -> Uses {
        Uses {
            hear: self.hear || other.hear,
            wake: self.wake || other.wake,
            read: self.read || other.read,
        }
    }
}

/// What goes on writing down what the person says when they do not want the default for their language downloaded: they chose
/// no model, the default is not here, and one that was the default before or came with the package is, and knows the
/// language: Parakeet, else Whisper base (the default before C248).
pub fn keeps(settings: &VoiceSettings) -> Option<&'static SpeechModel> {
    keeps_where(settings, Need::here)
}

fn keeps_where(
    settings: &VoiceSettings,
    here: impl Fn(Need) -> bool,
) -> Option<&'static SpeechModel> {
    let default = settings.speech_model();
    if settings.model.is_some() || here(Need::Speech(default)) {
        return None;
    }
    speech_model("parakeet")
        .filter(|_| settings.spoken().is_none_or(languages::parakeet_hears))
        .into_iter()
        .chain([&SPEECH_MODELS[0]])
        .find(|m| m.id != default.id && here(Need::Speech(m)))
}

/// What `uses` needs with these settings that is not here, the programs first.
pub fn needs(settings: &VoiceSettings, uses: Uses) -> Vec<Need> {
    wanted(settings, uses)
        .into_iter()
        .filter(|n| !n.here())
        .collect()
}

/// All `uses` needs with these settings, here or not, each once.
fn wanted(settings: &VoiceSettings, uses: Uses) -> Vec<Need> {
    let (mut programs, mut models) = (Vec::new(), Vec::new());
    if uses.hear || uses.wake {
        let model = settings.speech_model();
        programs.extend(Need::program_of(model.engine));
        models.push(Need::Speech(model));
    }
    if uses.wake {
        programs.push(Need::VoiceProgram);
        models.push(Need::Speech(&WAKE_MODEL));
    }
    // (a test's command reads in place of any reader)
    if uses.read && std::env::var_os("QUICKAI_SPEECH_COMMAND").is_none() {
        match &settings.reader {
            Reader::None | Reader::Program(_) => {}
            Reader::Pack(id) => {
                if let Some(pack) = voices::voice_pack(id) {
                    programs.push(Need::VoiceProgram);
                    models.push(Need::Voice(pack));
                }
            }
            Reader::Folder(_) | Reader::Server { .. } => programs.push(Need::VoiceProgram),
        }
    }
    let mut all: Vec<Need> = Vec::new();
    for need in programs.into_iter().chain(models) {
        if !all.contains(&need) {
            all.push(need);
        }
    }
    all
}

/// The bytes `needs` download.
pub fn bytes(needs: &[Need]) -> u64 {
    needs
        .iter()
        .flat_map(|n| n.pieces())
        .filter_map(|p| p.size)
        .sum()
}

/// Why `needs` cannot be downloaded: a program that is not made for this system.
pub fn cannot(needs: &[Need]) -> Option<String> {
    needs
        .iter()
        .filter_map(|n| n.program())
        .find(|p| p.here().is_none())
        .map(|p| {
            format!(
                "{} {}, which this needs, is not made for this system.",
                p.name, p.version
            )
        })
}

/// The one download that brings `needs`, below `~/.quickai`.
pub fn download(needs: &[Need]) -> Download {
    Download {
        files: needs.iter().flat_map(|n| n.pieces()).collect(),
        bundle: None,
        source: "voice".into(),
        mode: None,
    }
}

/// Puts what `download` brought in its place, one after another; the first that fails ends it, and what came before it
/// stays.
pub fn install(needs: &[Need]) -> Result<(), String> {
    needs.iter().try_for_each(|n| n.install())
}

/// The folders of `~/.quickai` the files come into.
const SPEECH: &str = "speech";
const VOICE: &str = "voice/downloads";

impl Need {
    /// The program that runs the speech models of `engine`; `None` for TinyASR, which QuickAI runs itself (C249).
    pub fn program_of(engine: SpeechEngine) -> Option<Need> {
        match engine {
            SpeechEngine::Whisper => Some(Need::SpeechProgram),
            SpeechEngine::Omnilingual | SpeechEngine::Parakeet | SpeechEngine::Spotter => {
                Some(Need::VoiceProgram)
            }
            SpeechEngine::Tiny => None,
        }
    }

    fn program(self) -> Option<&'static VoiceProgram> {
        match self {
            Need::VoiceProgram => Some(&VOICE_PROGRAM),
            Need::SpeechProgram => Some(&SPEECH_PROGRAM),
            _ => None,
        }
    }

    /// It is on this computer, in the version this QuickAI runs.
    pub fn here(self) -> bool {
        match self {
            Need::VoiceProgram => voices::program().is_some(),
            #[cfg(feature = "voice")]
            Need::SpeechProgram => super::transcribe::program().is_some(),
            // a build that does not hear asks for nothing to hear with
            #[cfg(not(feature = "voice"))]
            Need::SpeechProgram => true,
            Need::Speech(model) => model
                .found_in(&paths::bundled_speech_dir(), &paths::user_speech_dir())
                .is_some(),
            Need::Voice(pack) => pack.installed(),
        }
    }

    /// What it is, as the request lists it: "Voice program 0.6.1", "Whisper base".
    pub fn name(self) -> String {
        match self {
            Need::VoiceProgram => format!("Voice program {}", VOICE_PROGRAM.version),
            Need::SpeechProgram => format!("Speech program {}", SPEECH_PROGRAM.version),
            Need::Speech(model) => model.name.to_string(),
            Need::Voice(pack) => pack.title(),
        }
    }

    /// What it is for, in a few words, and what it replaces.
    pub fn about(self) -> String {
        let what = match self {
            Need::VoiceProgram => "quickai-voice",
            Need::SpeechProgram => "quickai-whisper",
            Need::Speech(model) if model.engine == SpeechEngine::Spotter => {
                "listens for the wake word"
            }
            Need::Speech(model) if model.engine == SpeechEngine::Tiny => {
                return format!("writes down what you say in {}", model.about)
            }
            Need::Speech(_) => "writes down what you say",
            Need::Voice(_) => "reads answers aloud",
        };
        match self.earlier() {
            Some(earlier) => format!("{what}, replaces {earlier}"),
            None => what.to_string(),
        }
    }

    /// It is here in another version, which this QuickAI does not use.
    pub fn replaces(self) -> bool {
        self.earlier().is_some()
    }

    fn earlier(self) -> Option<String> {
        match self {
            Need::VoiceProgram => VOICE_PROGRAM.others_in(&voices::program_bin()).pop(),
            #[cfg(feature = "voice")]
            Need::SpeechProgram => super::transcribe::other_program(),
            #[cfg(not(feature = "voice"))]
            Need::SpeechProgram => None,
            Need::Speech(_) => None,
            Need::Voice(pack) => {
                (pack.held() == Held::Earlier).then(|| "an earlier version".to_string())
            }
        }
    }

    pub fn bytes(self) -> u64 {
        bytes(&[self])
    }

    /// Its files, each with where it goes below `~/.quickai`.
    fn pieces(self) -> Vec<Piece> {
        let piece = |place: String, url: String, name: &str, bytes: u64, sha256: &str| -> Piece {
            Piece {
                // none of them is a model that runs without the others
                kind: Some("voice".into()),
                label: self.name(),
                url,
                store_as: name.into(),
                name: name.into(),
                size: Some(bytes),
                sha256: Some(sha256.into()),
                place: Some(place),
            }
        };
        match self {
            Need::VoiceProgram | Need::SpeechProgram => {
                let place = match self {
                    Need::VoiceProgram => VOICE,
                    _ => SPEECH,
                };
                self.program()
                    .and_then(|p| Some((p, p.here()?)))
                    .map(|(p, a)| piece(place.into(), p.url(&a), a.archive, a.bytes, a.sha256))
                    .into_iter()
                    .collect()
            }
            Need::Speech(model) => {
                // its files into its folder, or its archive beside it, to be unpacked
                let place = match model.source {
                    SpeechSource::HuggingFace { .. } if !model.folder.is_empty() => {
                        format!("{SPEECH}/{}", model.folder)
                    }
                    _ => SPEECH.to_string(),
                };
                // (TinyASR's packs share a file, which the first one brought)
                let shared = |name: &str, bytes: u64| {
                    model.engine == SpeechEngine::Tiny
                        && std::fs::metadata(model.dir_in(&paths::user_speech_dir()).join(name))
                            .is_ok_and(|m| m.len() == bytes)
                };
                model
                    .downloads()
                    .into_iter()
                    .filter(|(_, name, bytes, _)| !shared(name, *bytes))
                    .map(|(url, name, bytes, sha256)| {
                        piece(place.clone(), url, name, bytes, sha256)
                    })
                    .collect()
            }
            Need::Voice(pack) => {
                // an archive, or files kept in a folder of the voice's name
                let place = match pack.source {
                    PackSource::HuggingFace { .. } => format!("{VOICE}/{}", pack.folder),
                    PackSource::Archive { .. } => VOICE.to_string(),
                };
                let mut files: Vec<Piece> = pack
                    .downloads()
                    .into_iter()
                    .map(|(url, name, bytes, sha256)| {
                        piece(place.clone(), url, name, bytes, sha256)
                    })
                    .collect();
                // a voice of Piper's form reads with espeak-ng's data, downloaded once
                if pack.piper && !voices::espeak_installed() {
                    let (archive, bytes, sha256) = ESPEAK_DATA;
                    files.push(piece(
                        VOICE.into(),
                        format!("{}{archive}", voices::PACKS_AT),
                        archive,
                        bytes,
                        sha256,
                    ));
                }
                files
            }
        }
    }

    fn install(self) -> Result<(), String> {
        let at = |place: &str| -> std::path::PathBuf {
            place
                .split('/')
                .fold(paths::user_quickai_dir(), |dir, name| dir.join(name))
        };
        match self {
            Need::VoiceProgram | Need::SpeechProgram => {
                let Some((program, asset)) = self.program().and_then(|p| Some((p, p.here()?)))
                else {
                    return Err(cannot(&[self]).unwrap_or_default());
                };
                match self {
                    Need::VoiceProgram => {
                        program.install(&at(VOICE).join(asset.archive), &voices::program_bin())
                    }
                    _ => program.install(&at(SPEECH).join(asset.archive), &at(SPEECH).join("bin")),
                }
            }
            Need::Speech(model) => match model.source {
                SpeechSource::Archive { name, .. } => {
                    model.install_archive(&at(SPEECH).join(name), &at(SPEECH))
                }
                SpeechSource::HuggingFace { .. } => Ok(()),
            },
            Need::Voice(pack) => voices::install_pack(pack, &at(VOICE)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::settings::{WakeSettings, TINY_BEFORE_PARAKEET};

    fn settings(model: &str, reader: Reader, wake: bool) -> VoiceSettings {
        VoiceSettings {
            enabled: true,
            model: Some(model.into()),
            reader,
            wake: WakeSettings {
                enabled: wake,
                ..WakeSettings::default()
            },
            ..VoiceSettings::default()
        }
    }

    /// One request has all that is needed, each thing once and the programs first, so that a model that came has what
    /// runs it.
    #[test]
    fn p3_i104_what_several_uses_need_is_asked_for_once() {
        let kokoro = voices::voice_pack("kokoro").unwrap();
        let base = &SPEECH_MODELS[0];
        let parakeet = speech_model("parakeet").unwrap();
        let s = settings("base", Reader::Pack("kokoro".into()), true);
        assert_eq!(
            wanted(&s, Uses::HEAR),
            [Need::SpeechProgram, Need::Speech(base)]
        );
        assert_eq!(
            wanted(&s, Uses::WAKE.and(Uses::READ)),
            [
                Need::SpeechProgram,
                Need::VoiceProgram,
                Need::Speech(base),
                Need::Speech(&WAKE_MODEL),
                Need::Voice(kokoro),
            ]
        );
        // Parakeet, the wake word and a server's sound share quickai-voice
        let server = Reader::Server {
            url: "http://127.0.0.1:1".into(),
            model: String::new(),
            key: String::new(),
        };
        assert_eq!(
            wanted(
                &settings("parakeet", server, true),
                Uses::WAKE.and(Uses::READ)
            ),
            [
                Need::VoiceProgram,
                Need::Speech(parakeet),
                Need::Speech(&WAKE_MODEL)
            ]
        );
        // TinyASR needs no program, and its pack is the one of the language spoken
        let mut tiny = settings("tinyasr", Reader::None, false);
        tiny.language = Some("ml".into());
        let all = wanted(&tiny, Uses::HEAR);
        assert!(
            matches!(all[..], [Need::Speech(m)] if m.files[0].name == "ta-te-kn-ml.tzf.gz"),
            "{all:?}"
        );
        assert_eq!(
            all[0].about(),
            "writes down what you say in Tamil, Telugu, Kannada and Malayalam"
        );
        let piece = &all[0].pieces()[0];
        assert_eq!(piece.place.as_deref(), Some("speech/tinyasr"));
        assert!(piece
            .url
            .ends_with("/688bb321efd4609a4ff1378647faba0a6ce4e48e/models/ta-te-kn-ml.tzf.gz"));
        let own = settings("base", Reader::Program("say".into()), false);
        assert!(wanted(&own, Uses::READ).is_empty());
    }

    /// C248, C250: who has Whisper base of an earlier QuickAI, or Parakeet of the package, and chose no model is offered the
    /// default in its place, and may keep it. Nobody else: not one who chose it, or who has the default, or none of them, and
    /// Parakeet only where it knows the language.
    #[test]
    fn p3_i111_whisper_base_is_kept_only_by_who_has_it_and_chose_nothing() {
        let kept = |s: &VoiceSettings, all: &[&str]| {
            keeps_where(s, |n| matches!(n, Need::Speech(m) if all.contains(&m.id))).map(|m| m.id)
        };
        let mut s = settings("base", Reader::None, false);
        assert_eq!(kept(&s, &["base", "parakeet"]), None, "it was chosen");
        s.model = None;
        s.language = Some("en".into());
        assert_eq!(s.speech_model().id, "parakeet");
        assert_eq!(kept(&s, &["base"]), Some("base"));
        assert_eq!(kept(&s, &["base", "parakeet"]), None);
        assert_eq!(kept(&s, &["small", "tinyasr"]), None);
        // in a language Parakeet does not know it is TinyASR that is offered (C249), and Parakeet is of no use
        s.language = Some("ja".into());
        assert_eq!(s.speech_model().id, "tinyasr");
        assert_eq!(kept(&s, &["base", "parakeet"]), Some("base"));
        assert_eq!(kept(&s, &["parakeet"]), None);
        assert_eq!(kept(&s, &["base", "tinyasr"]), None);
        // in one both know and TinyASR writes better, the bundled Parakeet goes on, before Whisper base
        for code in TINY_BEFORE_PARAKEET {
            s.language = Some(code.into());
            assert_eq!(s.speech_model().id, "tinyasr");
            assert_eq!(kept(&s, &["base", "parakeet"]), Some("parakeet"));
            assert_eq!(kept(&s, &["base"]), Some("base"));
            assert_eq!(kept(&s, &["tinyasr", "parakeet"]), None);
        }
        s.language = Some("sw".into());
        assert_eq!(s.speech_model().id, "base");
        assert_eq!(kept(&s, &["base", "parakeet"]), None);
    }

    /// With voice off nothing is asked for, whatever else is on; the wake word on needs what it is said to need.
    #[cfg(feature = "voice")]
    #[test]
    fn what_is_in_use_follows_the_switches() {
        let mut s = settings("base", Reader::None, true);
        assert_eq!(Uses::in_use(&s), Uses::WAKE);
        s.enabled = false;
        assert_eq!(Uses::in_use(&s), Uses::default());
        assert!(needs(&s, Uses::in_use(&s)).is_empty());
    }

    /// Every file of every need is pinned and goes to a folder the downloader takes, below QuickAI's own.
    #[test]
    fn every_need_is_pinned_and_has_a_place() {
        let all = [
            Need::VoiceProgram,
            Need::SpeechProgram,
            Need::Speech(&WAKE_MODEL),
        ]
        .into_iter()
        .chain(SPEECH_MODELS.iter().map(Need::Speech))
        .chain(super::super::tiny_packs::PACKS.iter().map(Need::Speech))
        .chain(voices::VOICE_PACKS.iter().map(Need::Voice));
        for need in all {
            let pieces = need.pieces();
            if need.program().is_some_and(|p| p.here().is_none()) {
                assert!(pieces.is_empty() && cannot(&[need]).is_some());
                continue;
            }
            assert!(!pieces.is_empty(), "{need:?}");
            for p in &pieces {
                let place = p.place.as_deref().unwrap();
                assert!(
                    quickai_core::lookup::present::is_place_path(place),
                    "{place}"
                );
                assert_eq!(
                    quickai_core::lookup::present::safe_file_name(&p.store_as),
                    p.name
                );
                assert_eq!(p.sha256.as_ref().map(String::len), Some(64), "{}", p.name);
                assert!(p.size.is_some_and(|b| b > 0) && p.url.starts_with("https://"));
            }
            assert_eq!(
                need.bytes(),
                pieces.iter().filter_map(|p| p.size).sum::<u64>()
            );
        }
    }
}
