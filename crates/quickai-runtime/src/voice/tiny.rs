//! TinyASR (C249; `vendor/tinyasr`), which writes down what was said in QuickAI itself: there is no program to download
//! for it, only the pack of the language spoken (`tiny_packs`), which takes about 130 MB of memory while it is loaded. It
//! runs on the processor alone. It has to be told the one language it listens for.

use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use super::tiny_packs::{pack_for, DETECTOR};

/// A pack, loaded.
pub struct Tiny {
    models: tinyasr::Models,
    /// The pack's file.
    pub model: PathBuf,
}

/// The processor's threads it uses at the most: more make it hardly quicker, and the window needs some.
const THREADS: usize = 4;

/// What a pack or the detector may be at the most, unpacked (they are 60 MB or less).
const UNPACKED: u64 = 512 * 1024 * 1024;

impl Tiny {
    /// Loads the pack `model`; the voice detector is beside it.
    pub fn load(model: &Path) -> Result<Tiny, String> {
        let pack = unpacked(model)?;
        let detector = unpacked(&model.with_file_name(DETECTOR.name))?;
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let models = guarded(|| {
            let mut models = tinyasr::Models::load(tinyasr::Files {
                asr: &pack,
                vad: &detector,
            })?;
            models.set_threads(threads.min(THREADS));
            Ok(models)
        })
        .map_err(|why| format!("{} could not be loaded: {why}", model.display()))?;
        Ok(Tiny {
            models,
            model: model.to_path_buf(),
        })
    }

    /// What is said in `samples` (16 kHz mono), in `language` (whisper's code).
    pub fn write(&self, samples: &[f32], language: Option<&str>) -> Result<String, String> {
        let code = language.and_then(pack_for).map(|(_, code)| code).ok_or(
            "TinyASR has to be told the language you speak: choose it in Settings › Voice.",
        )?;
        guarded(|| {
            let mut heard = tinyasr::Transcription::new(&self.models, code, tinyasr::DEFAULT_BEAM)?;
            heard.push(samples);
            heard.finish();
            let mut text = String::new();
            for word in heard.flatten() {
                if !text.is_empty() && !word.join {
                    text.push(' ');
                }
                text.push_str(&word.text);
            }
            Ok(without_stray_quote(&text).to_string())
        })
    }
}

/// `work`, where a fault in the library is an answer like any other and not the end of the thread that writes down.
fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("TinyASR stopped over it (a fault in the speech library)".into()))
}

fn unpacked(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(std::io::BufReader::new(file))
        .take(UNPACKED)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(bytes)
}

/// What it wrote without the single quote it ends most sentences of some languages with (Malayalam: nine in ten), which
/// closes nothing: one after the end of a sentence is taken away when no quote was opened.
fn without_stray_quote(text: &str) -> &str {
    let Some(rest) = text.trim_end().strip_suffix(['\'', '’']) else {
        return text;
    };
    let ended = rest
        .trim_end()
        .ends_with(['.', '?', '!', '।', '۔', '؟', '…']);
    let opened = rest
        .split_whitespace()
        .any(|word| word.starts_with(['\'', '‘']));
    if ended && !opened {
        rest.trim_end()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_that_closes_nothing_is_taken_away() {
        for (wrote, text) in [
            ("എനിക്ക് വെള്ളം വേണം.'", "എനിക്ക് വെള്ളം വേണം."),
            ("Is it?'", "Is it?"),
            ("He said 'go away.'", "He said 'go away.'"),
            ("the dogs'", "the dogs'"),
            ("It's here.", "It's here."),
            ("", ""),
        ] {
            assert_eq!(without_stray_quote(wrote), text, "{wrote}");
        }
    }

    /// What is not a pack is an answer, and ends nothing.
    #[test]
    fn a_broken_pack_says_why() {
        let dir = crate::testkit::scratch("tiny-broken");
        let pack = dir.join("x.tzf.gz");
        assert!(Tiny::load(&pack).is_err(), "no file");
        for file in [&pack, &dir.join(DETECTOR.name)] {
            std::fs::write(file, "not gzip").unwrap();
        }
        assert!(Tiny::load(&pack).is_err(), "not gzip");
        use std::io::Write;
        for file in [&pack, &dir.join(DETECTOR.name)] {
            let mut gz = flate2::write::GzEncoder::new(
                std::fs::File::create(file).unwrap(),
                flate2::Compression::fast(),
            );
            gz.write_all(b"TZF7 and then nothing of the sort").unwrap();
            gz.finish().unwrap();
        }
        let why = Tiny::load(&pack).err().unwrap();
        assert!(why.contains("could not be loaded"), "{why}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
