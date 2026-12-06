//! How a person says the wake word (C234). The person records the word a few times (holding a button while they say it,
//! or marking it in a try); the wake word's model writes down what it hears in each (quickai-voice's `spell`), and the
//! spellings close to the word are listened for too (`wake_word::learnt_lines`). Measured on ten voices saying
//! "Sebastian" (2026-12-06): the model heard "SABASTIAN" in 20 of 30 recordings, and the stock spelling alone woke on
//! 15 of 30; with the spellings learnt from each voice's two other recordings, 25 of 30, and none of 20 recordings of
//! other speech woke it. What was recorded and learnt is kept in `~/.quickai/voice/wake-voice/<WORD>`, on this computer.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::standby::Spotter;
use super::wake_word::{learnt_lines, normalized};
use super::RATE;

/// What was learnt of how the person says a word.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Learnt {
    pub word: String,
    /// The keyword lines listened for besides the stock one.
    pub lines: Vec<String>,
    /// How many recordings it was learnt from.
    pub samples: usize,
    /// How many of them woke it with the stock spelling alone.
    pub before: usize,
    /// How many wake it now, each checked against what was learnt from the others.
    pub after: usize,
    /// Spellings dropped because they woke on other speech the person recorded.
    pub dropped: usize,
}

/// The folder of a word's recordings and what was learnt from them.
pub fn dir_of(word: &str) -> PathBuf {
    let name = normalized(word)
        .unwrap_or_default()
        .replace(' ', "_")
        .to_lowercase();
    super::voices::voice_dir().join("wake-voice").join(name)
}

/// The recordings of `word`, oldest first.
pub fn recordings(word: &str) -> Vec<PathBuf> {
    recordings_in(&dir_of(word))
}

fn recordings_in(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "wav"))
                .collect()
        })
        .unwrap_or_default();
    all.sort();
    all
}

/// Keeps a recording of `word`.
pub fn keep(word: &str, samples: &[f32]) -> Result<PathBuf, String> {
    keep_in(&dir_of(word), samples)
}

fn keep_in(dir: &Path, samples: &[f32]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    // named in the order made: the time, and a count for two in the same millisecond
    let mut k = 0;
    let mut path = dir.join(format!("said-{ms:014}-{k:02}.wav"));
    while path.exists() {
        k += 1;
        path = dir.join(format!("said-{ms:014}-{k:02}.wav"));
    }
    std::fs::write(&path, super::speak::wav16(samples, RATE))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// What was learnt of `word`, when it was.
pub fn load(word: &str) -> Option<Learnt> {
    load_in(&dir_of(word), word)
}

fn load_in(dir: &Path, word: &str) -> Option<Learnt> {
    let text = std::fs::read_to_string(dir.join("learnt.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let count = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
    Some(Learnt {
        word: word.to_string(),
        lines: v
            .get("lines")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|l| format!("{}\n", l.trim_end()))
                    .collect()
            })
            .unwrap_or_default(),
        samples: count("samples"),
        before: count("before"),
        after: count("after"),
        dropped: count("dropped"),
    })
}

fn save_in(dir: &Path, l: &Learnt) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let value = json!({
        "word": l.word,
        "lines": l.lines.iter().map(|s| s.trim_end()).collect::<Vec<_>>(),
        "samples": l.samples,
        "before": l.before,
        "after": l.after,
        "dropped": l.dropped,
    });
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("learnt.json"), text).map_err(|e| format!("{}: {e}", dir.display()))
}

/// Forgets what was learnt of `word`, and its recordings.
pub fn forget(word: &str) -> Result<(), String> {
    let dir = dir_of(word);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
}

/// A recording with a little silence before it, as the spotter hears a word that begins after a pause.
fn padded(samples: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; RATE as usize * 3 / 10];
    out.extend_from_slice(samples);
    out
}

/// Learns how the person says `word` from `recordings` with `spotter`: what the model hears in each, the spellings close
/// to the word, less those that wake on `other` (other speech the person recorded) at `threshold`; then how many of the
/// recordings woke it with `stock` (the stock keyword line) alone, and how many wake it with what was learnt from the
/// others. Kept with the recordings (`dir_of`). The spotter's keywords are changed: the caller sets its own again.
pub fn learn(
    spotter: &mut Spotter,
    word: &str,
    stock: &str,
    threshold: f32,
    recordings: &[Vec<f32>],
    other: &[Vec<f32>],
) -> Result<Learnt, String> {
    let learnt = learn_only(spotter, word, stock, threshold, recordings, other)?;
    save_in(&dir_of(word), &learnt)?;
    Ok(learnt)
}

fn learn_only(
    spotter: &mut Spotter,
    word: &str,
    stock: &str,
    threshold: f32,
    recordings: &[Vec<f32>],
    other: &[Vec<f32>],
) -> Result<Learnt, String> {
    let stock_tokens: Vec<String> = stock
        .split(" :")
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let heard: Vec<Vec<String>> = recordings
        .iter()
        .map(|r| spotter.spell(&padded(r)))
        .collect::<Result<_, _>>()?;
    // a spelling that wakes on other speech the person recorded is not one
    let mut lines = learnt_lines(word, &heard, &stock_tokens);
    let mut dropped = 0;
    if !other.is_empty() {
        let mut kept = Vec::new();
        for line in lines {
            spotter.set_keywords(&line)?;
            let mut wakes = false;
            for o in other {
                if spotter.score(o)? >= threshold - 1e-3 {
                    wakes = true;
                    break;
                }
            }
            if wakes {
                dropped += 1;
            } else {
                kept.push(line);
            }
        }
        lines = kept;
    }
    let wakes = |spotter: &mut Spotter, keywords: &str, r: &[f32]| -> Result<bool, String> {
        spotter.set_keywords(keywords)?;
        Ok(spotter.score(&padded(r))? >= threshold - 1e-3)
    };
    let mut before = 0;
    let mut after = 0;
    for (i, r) in recordings.iter().enumerate() {
        before += usize::from(wakes(spotter, stock, r)?);
        // what the others teach, less what was dropped
        let others: Vec<Vec<String>> = heard
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, h)| h.clone())
            .collect();
        let from_others: String = learnt_lines(word, &others, &stock_tokens)
            .into_iter()
            .filter(|l| lines.contains(l))
            .collect();
        after += usize::from(wakes(spotter, &format!("{stock}{from_others}"), r)?);
    }
    Ok(Learnt {
        word: word.to_string(),
        lines,
        samples: recordings.len(),
        before,
        after,
        dropped,
    })
}

/// The span of a recording that holds the word: from the first sound louder than the room to the last, with a little
/// either side; `None` when nothing is (a press with nothing said).
pub fn word_span(samples: &[f32]) -> Option<(usize, usize)> {
    let levels = super::wake_try::levels_of(samples);
    let n = levels.len();
    if n < 5 {
        return None;
    }
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[n / 10];
    let peak = sorted[n - 1];
    if peak < 0.01 || peak <= floor * 3.0 {
        return None;
    }
    let loud = floor + (peak - floor) * 0.12;
    let first = levels.iter().position(|&l| l > loud)?;
    let last = levels.iter().rposition(|&l| l > loud)?;
    let per = super::wake_try::LEVEL_SAMPLES;
    let pad = per * 5;
    Some((
        (first * per).saturating_sub(pad),
        ((last + 1) * per + pad).min(samples.len()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the real quickai-voice (`QUICKAI_VOICE_BIN`, 0.5.0 or later), the wake word's model
    /// (`QUICKAI_TEST_WAKE_MODEL`) and a folder of recordings of "Sebastian" at 16 kHz (`QUICKAI_TEST_WAKE_SAID`; the word
    /// first in each): what is learnt wakes on more of them, each checked against what the others taught.
    #[test]
    #[ignore = "manual: the real quickai-voice, the wake word's model and recordings of the word"]
    fn p3_i86_what_is_learnt_from_recordings_wakes_on_more_of_them() {
        let (Some(program), Some(model), Some(said)) = (
            std::env::var_os("QUICKAI_VOICE_BIN"),
            std::env::var_os("QUICKAI_TEST_WAKE_MODEL"),
            std::env::var_os("QUICKAI_TEST_WAKE_SAID"),
        ) else {
            return;
        };
        let model = PathBuf::from(model);
        let tokenizer = super::super::wake_word::Tokenizer::load(&model.join("bpe.model")).unwrap();
        let stock = tokenizer.keyword_lines("Sebastian").unwrap();
        let mut spotter = Spotter::start(Path::new(&program), &model).unwrap();
        // the word: the first sound in each recording
        let recordings: Vec<Vec<f32>> = recordings_in(Path::new(&said))
            .iter()
            .map(|p| {
                let s = super::super::capture::read_wav(p).unwrap();
                let levels = super::super::wake_try::levels_of(&s);
                let first = levels.iter().position(|&l| l > 0.05).unwrap_or(0) as f64 / 50.0;
                let (a, b) = super::super::wake_try::word_at(&levels, first).unwrap();
                s[(a * 16000.0) as usize..((b * 16000.0) as usize).min(s.len())].to_vec()
            })
            .collect();
        let threshold = super::super::wake_word::threshold(0.5, false);
        let l = learn_only(
            &mut spotter,
            "Sebastian",
            &stock,
            threshold,
            &recordings,
            &[],
        )
        .unwrap();
        eprintln!(
            "learnt {:?}: before {}/{}, after {}/{}",
            l.lines, l.before, l.samples, l.after, l.samples
        );
        assert!(!l.lines.is_empty());
        assert!(l.after > l.before, "{l:?}");
    }

    #[test]
    fn a_word_is_found_in_a_held_recording_and_nothing_in_silence() {
        let mut s = vec![0.002f32; RATE as usize];
        for x in &mut s[6400..11200] {
            *x = 0.3;
        }
        let (a, b) = word_span(&s).unwrap();
        assert_eq!((a, b), (6400 - 1600, 11200 + 1600));
        assert_eq!(word_span(&[0.002; 16000]), None);
        assert_eq!(word_span(&[0.0; 100]), None);
    }

    #[test]
    fn recordings_and_what_was_learnt_are_kept_and_read_back() {
        let dir = std::env::temp_dir().join(format!("quickai-wake-voice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = keep_in(&dir, &[0.1; 1600]).unwrap();
        let b = keep_in(&dir, &[0.2; 1600]).unwrap();
        assert_ne!(a, b);
        assert_eq!(recordings_in(&dir), vec![a.clone(), b]);
        assert_eq!(super::super::capture::read_wav(&a).unwrap().len(), 1600);
        let l = Learnt {
            word: "Sebastian".into(),
            lines: vec!["▁SA B AS T IAN :1.5 @SEBASTIAN\n".into()],
            samples: 2,
            before: 0,
            after: 2,
            dropped: 1,
        };
        save_in(&dir, &l).unwrap();
        assert_eq!(load_in(&dir, "Sebastian"), Some(l));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_in(&dir, "Sebastian"), None);
    }
}
