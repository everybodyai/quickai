//! How a person says the wake word (C234). The person records the word a few times (holding a button while they say it,
//! or marking it in a try); the wake word's model writes down what it hears in each (quickai-voice's `spell`), and the
//! spellings close to the word are listened for too (`wake_word::learnt_lines`). Measured on ten voices saying
//! "Sebastian" (2026-12-06): the model heard "SABASTIAN" in 20 of 30 recordings, and the stock spelling alone woke on
//! 15 of 30; with the spellings learnt from each voice's two other recordings, 25 of 30, and none of 20 recordings of
//! other speech woke it. What was recorded and learnt is kept in `~/.quickai/voice/wake-voice/<WORD>`, on this computer,
//! readable by the person alone (the folder 0700 and its files 0600 on Unix).
//!
//! Since C237 the recordings also teach the word by its sound (`wake_sound`), with no spelling in between: a voice the
//! model spells differently every time is still known. It is learnt from the files each time waiting starts
//! (`own_voice`), so nothing more is kept, and those who recorded their voice before have it without recording again.
//! And the speech model's ways of writing the person's recordings (`learn`'s `written`) are accepted by the check after a
//! wake (`wake_word::after_wake_word_or`), since it mishears these voices too.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::standby::Spotter;
use super::wake_sound::{word_in, Voice};
use super::wake_word::{learnt_lines, normalized, written_spellings};
use super::RATE;

/// The newest recordings the sound of the word is learnt from (C237): more cost more to listen with (0.8 % of a core with
/// 47, release build) and to learn.
pub const NEWEST: usize = 40;
/// A recording whose nearest other is this far is likely not the word (cut short, or another word): the word said in
/// another sitting came to 0.34 to 0.47, other speech to 0.57 and more (`wake_sound`, 2026-12-12).
pub const FAR: f32 = 0.57;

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
    /// The wake word's model spelled the recordings (it can be missing, or too old to spell): the counts above say what
    /// it learnt. Files written before C237 have no such key, and it did.
    pub spelt: bool,
    /// How the speech model wrote the recordings, in lower case: what the check after a wake accepts besides the word
    /// (C237, `wake_word::written_spellings`). Files written before C237 have none.
    pub written: Vec<String>,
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
    keep_in(&private_dir_of(word)?, samples)
}

fn keep_in(dir: &Path, samples: &[f32]) -> Result<PathBuf, String> {
    private_dir(dir)?;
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
    write_private(&path, &super::speak::wav16(samples, RATE))?;
    Ok(path)
}

/// Makes `dir` if it is not there, and makes it readable by the person alone (0700 on Unix).
pub(crate) fn private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// Makes the folder of the words' recordings (`~/.quickai/voice/wake-voice`), each word's folder and every file in them
/// readable by the person alone: those made before C237 too, which kept the usual modes. Nothing is made where nothing
/// is.
pub fn keep_private() -> Result<(), String> {
    private_tree(&super::voices::voice_dir().join("wake-voice"))
}

/// `root` and the folders under it 0700, the files 0600 (on Unix; elsewhere the user's folder keeps its own
/// permissions). Links are left as they are: what they point to is not QuickAI's.
pub(crate) fn private_tree(root: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = std::fs::symlink_metadata(root) else {
            return Ok(());
        };
        let failed = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
        let mode = if meta.is_dir() {
            0o700
        } else if meta.is_file() {
            0o600
        } else {
            return Ok(());
        };
        if meta.permissions().mode() & 0o777 != mode {
            std::fs::set_permissions(root, std::fs::Permissions::from_mode(mode))
                .map_err(|e| failed(root, e))?;
        }
        if meta.is_dir() {
            for entry in std::fs::read_dir(root)
                .map_err(|e| failed(root, e))?
                .flatten()
            {
                private_tree(&entry.path())?;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = root;
    Ok(())
}

/// The folder of `word`'s recordings (`dir_of`), with the folder of all the words, its parent, made readable by the
/// person alone: what was made before C237 too.
fn private_dir_of(word: &str) -> Result<PathBuf, String> {
    let dir = dir_of(word);
    within_private(&dir)?;
    Ok(dir)
}

/// `dir` and its parent, readable by the person alone.
fn within_private(dir: &Path) -> Result<(), String> {
    if let Some(parent) = dir.parent() {
        private_dir(parent)?;
    }
    private_dir(dir)
}

/// Writes `bytes` to `path`, readable by the person alone (0600 on Unix, from the moment it is made).
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        // a file made before with another mode keeps it when opened: it is set too
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(failed)?;
        }
    }
    use std::io::Write;
    options
        .open(path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(failed)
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
        spelt: v.get("spelt").and_then(Value::as_bool).unwrap_or(true),
        written: v
            .get("written")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_lowercase)
                    .collect()
            })
            .unwrap_or_default(),
    })
}

fn save_in(dir: &Path, l: &Learnt) -> Result<(), String> {
    private_dir(dir)?;
    let value = json!({
        "word": l.word,
        "lines": l.lines.iter().map(|s| s.trim_end()).collect::<Vec<_>>(),
        "samples": l.samples,
        "before": l.before,
        "after": l.after,
        "dropped": l.dropped,
        "spelt": l.spelt,
        "written": l.written,
    });
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    write_private(&dir.join("learnt.json"), text.as_bytes())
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
/// others. `written` is what the speech model wrote of each recording, of which the ways the check after a wake is to
/// accept are kept (C237). Kept with the recordings (`dir_of`). The spotter's keywords are changed: the caller sets its
/// own again.
///
/// Without a spotter, or when it fails, the model's part is left out and why is given beside what was learnt: the ways
/// it was written are still kept, and the word is still known by its sound (`own_voice`), which needs neither. An error
/// only when nothing could be kept.
pub fn learn(
    spotter: Option<&mut Spotter>,
    word: &str,
    stock: &str,
    threshold: f32,
    recordings: &[Vec<f32>],
    other: &[Vec<f32>],
    written: &[String],
) -> Result<(Learnt, Option<String>), String> {
    let (learnt, why) = learn_from(spotter, word, stock, threshold, recordings, other, written);
    save_in(&private_dir_of(word)?, &learnt)?;
    Ok((learnt, why))
}

/// `learn` without keeping it.
#[allow(clippy::too_many_arguments)]
fn learn_from(
    spotter: Option<&mut Spotter>,
    word: &str,
    stock: &str,
    threshold: f32,
    recordings: &[Vec<f32>],
    other: &[Vec<f32>],
    written: &[String],
) -> (Learnt, Option<String>) {
    let (mut learnt, why) = match spotter {
        Some(s) => match learn_only(s, word, stock, threshold, recordings, other) {
            Ok(l) => (l, None),
            Err(why) => (Learnt::default(), Some(why)),
        },
        None => (Learnt::default(), None),
    };
    learnt.word = word.to_string();
    learnt.samples = recordings.len();
    learnt.written = written_spellings(word, written);
    (learnt, why)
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
        spelt: true,
        written: Vec::new(),
    })
}

/// What the speech model is given of a recording to write down when learning (C237): a little silence before the word
/// and more after, as it hears a word said in a room.
pub fn for_writing(samples: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; RATE as usize / 4];
    out.extend_from_slice(samples);
    out.extend(std::iter::repeat_n(0.0, RATE as usize / 2));
    out
}

/// The word known by the sound of the person's voice (C237), learnt from the newest `NEWEST` of `paths` (oldest first,
/// as `recordings` gives them): what listens for it, and for each recording used how near the nearest other came to it
/// (`None` when it holds no word, or could not be read).
pub struct OwnVoice {
    /// `None` with fewer than `Voice::LEAST` recordings that hold a word: the wake word is listened for as before.
    pub voice: Option<Voice>,
    pub files: Vec<(PathBuf, Option<f32>)>,
}

impl OwnVoice {
    /// The recordings far from all the others (`FAR`): likely cut short, or another word.
    pub fn far(&self) -> Vec<&Path> {
        self.files
            .iter()
            .filter(|(_, d)| d.is_some_and(|d| d >= FAR))
            .map(|(p, _)| p.as_path())
            .collect()
    }
}

/// Learns the sound of the word from the recordings at `paths` (reads them: call it off the window's thread).
pub fn own_voice(paths: &[PathBuf]) -> OwnVoice {
    let newest = &paths[paths.len().saturating_sub(NEWEST)..];
    let read: Vec<Option<Vec<f32>>> = newest
        .iter()
        .map(|p| {
            super::capture::read_wav(p)
                .ok()
                .and_then(|s| word_in(&s).map(<[f32]>::to_vec))
        })
        .collect();
    let words: Vec<Vec<f32>> = read.iter().flatten().cloned().collect();
    let voice = Voice::learn(&words);
    // each word learnt from is a file read
    let mut nearest = voice.as_ref().map(|v| v.nearest.iter());
    let files = newest
        .iter()
        .zip(&read)
        .map(|(p, r)| {
            let d = match (r, &mut nearest) {
                (Some(_), Some(n)) => n.next().copied().flatten(),
                _ => None,
            };
            (p.clone(), d)
        })
        .collect();
    OwnVoice { voice, files }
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
            spelt: true,
            written: vec!["bastian".into()],
        };
        save_in(&dir, &l).unwrap();
        assert_eq!(load_in(&dir, "Sebastian"), Some(l));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_in(&dir, "Sebastian"), None);
    }

    /// C237: what was recorded before C237 (folders 0755, files 0644) is made the person's alone, all of it; a link is
    /// left as it is, and nothing is made where nothing was.
    #[cfg(unix)]
    #[test]
    fn what_was_recorded_before_is_made_private() {
        use std::os::unix::fs::PermissionsExt;
        let root = crate::testkit::scratch("wake-voice-before").join("wake-voice");
        let word = root.join("sebastian");
        std::fs::create_dir_all(&word).unwrap();
        let wav = word.join("said-00000000000001-00.wav");
        std::fs::write(&wav, b"RIFF").unwrap();
        let outside = root.parent().unwrap().join("outside.txt");
        std::fs::write(&outside, b"not ours").unwrap();
        std::os::unix::fs::symlink(&outside, word.join("link")).unwrap();
        let set = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        set(&root, 0o755);
        set(&word, 0o755);
        set(&wav, 0o644);
        set(&outside, 0o644);
        private_tree(&root).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            (mode(&root), mode(&word), mode(&wav)),
            (0o700, 0o700, 0o600)
        );
        assert_eq!(
            mode(&outside),
            0o644,
            "what a link points to is not touched"
        );
        let nowhere = root.parent().unwrap().join("never-made");
        private_tree(&nowhere).unwrap();
        assert!(!nowhere.exists());
    }

    /// C237: a recording is written down with a little quiet before it and more after, as the speech model hears a
    /// word said alone best.
    #[test]
    fn a_recording_is_written_down_with_quiet_around_it() {
        let said = vec![0.5; 1000];
        let padded = for_writing(&said);
        let (before, after) = (RATE as usize / 4, RATE as usize / 2);
        assert_eq!(padded.len(), before + 1000 + after);
        assert!(padded[..before].iter().all(|v| *v == 0.0));
        assert_eq!(&padded[before..before + 1000], &said[..]);
        assert!(padded[before + 1000..].iter().all(|v| *v == 0.0));
    }

    /// C237: what was learnt before the ways of writing it were (0.2.15) still loads: the model spelled the recordings
    /// then, and nothing written is accepted.
    #[test]
    fn an_older_learnt_file_still_loads() {
        let dir = crate::testkit::scratch("wake-voice-old");
        std::fs::write(
            dir.join("learnt.json"),
            r#"{"word": "Sebastian", "lines": ["▁SA B AS T IAN :1.5 @SEBASTIAN"], "samples": 3, "before": 1,
                "after": 3, "dropped": 0}"#,
        )
        .unwrap();
        let l = load_in(&dir, "Sebastian").unwrap();
        assert_eq!(
            l.lines,
            vec!["▁SA B AS T IAN :1.5 @SEBASTIAN\n".to_string()]
        );
        assert!(l.spelt);
        assert!(l.written.is_empty());
        assert_eq!((l.samples, l.before, l.after), (3, 1, 3));
    }

    /// C237: without the wake word's model (no spotter, or one that fails), what the speech model wrote is still learnt
    /// and kept, and it says the model did not spell them.
    #[test]
    fn the_ways_it_was_written_are_learnt_without_the_model() {
        let recordings = vec![vec![0.1; 1600]; 3];
        let written: Vec<String> = ["Bastion.", "Sebastian.", "Bastion"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (l, why) = learn_from(None, "Sebastian", "", 0.25, &recordings, &[], &written);
        assert_eq!(why, None);
        assert!(!l.spelt);
        assert!(l.lines.is_empty());
        assert_eq!(l.samples, 3);
        assert_eq!(l.written, vec!["bastion".to_string()]);
        assert_eq!(l.word, "Sebastian");
    }

    /// C237: a recording kept, and what was learnt, are readable by the person alone; so is their folder, and the
    /// folder of all the words.
    #[cfg(unix)]
    #[test]
    fn recordings_are_readable_by_the_person_alone() {
        use std::os::unix::fs::PermissionsExt;
        let root = crate::testkit::scratch("wake-voice-private");
        let dir = root.join("wake-voice").join("sebastian");
        std::fs::create_dir_all(&dir).unwrap();
        // made before C237 with the usual modes
        for d in [&root.join("wake-voice"), &dir] {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let old = dir.join("learnt.json");
        std::fs::write(&old, "{}").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
        // as `keep` and `learn` keep them
        within_private(&dir).unwrap();
        let wav = keep_in(&dir, &[0.1; 1600]).unwrap();
        save_in(&dir, &Learnt::default()).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&root.join("wake-voice")), 0o700);
        assert_eq!(mode(&wav), 0o600);
        assert_eq!(mode(&old), 0o600);
    }

    /// Recordings of a made-up word (gliding tones, as `wake_sound`'s tests make it), kept as files in `dir`; the last
    /// `others` are of another word.
    fn recorded(dir: &Path, paces: &[f32], others: usize) -> Vec<PathBuf> {
        use super::super::wake_sound::tests::{noise, word, IT, OTHER};
        let mut out = Vec::new();
        for (k, pace) in paces.iter().enumerate() {
            let glides = if k >= paces.len() - others {
                &OTHER
            } else {
                &IT
            };
            let mut r = noise(4800, 0.002);
            r.extend(word(glides, *pace, 0.2));
            r.extend(noise(4800, 0.002));
            out.push(keep_in(dir, &r).unwrap());
        }
        out
    }

    /// C237: with fewer than four recordings that hold the word, nothing listens for its sound (as before C237); with
    /// four or more, it does, from the newest, and a recording of another word is far from all the others.
    #[test]
    fn the_sound_of_the_word_is_learnt_from_four_recordings_or_more() {
        let dir = crate::testkit::scratch("wake-voice-sound");
        let three = recorded(&dir, &[0.95, 1.0, 1.05], 0);
        // a press with nothing said is no word
        std::fs::write(
            dir.join("said-00000000000000-99.wav"),
            super::super::speak::wav16(&[0.002; 8000], RATE),
        )
        .unwrap();
        let mut paths = recordings_in(&dir);
        let v = own_voice(&paths);
        assert!(v.voice.is_none(), "three words are too few");
        assert_eq!(v.files.len(), 4);
        assert!(v.files.iter().all(|(_, d)| d.is_none()));
        let more = recorded(&dir, &[0.9, 1.1, 1.0], 1);
        paths = recordings_in(&dir);
        let v = own_voice(&paths);
        let voice = v.voice.as_ref().expect("five words and another");
        assert_eq!(voice.recordings(), 6);
        assert_eq!(voice.recognised, 5);
        assert_eq!(v.far(), vec![more[2].as_path()]);
        assert!(three
            .iter()
            .all(|p| v.files.iter().any(|(f, d)| f == p && d.is_some())));
        // only the newest are learnt from
        let many: Vec<PathBuf> = (0..NEWEST + 5).map(|_| paths[0].clone()).collect();
        assert_eq!(own_voice(&many).files.len(), NEWEST);
    }

    /// The word by its sound, measured on a person's own recordings, by sitting (C237): `QUICKAI_TEST_WAKE_VOICE` is a
    /// folder of recordings of the word (16 kHz WAV, as Your voice keeps them), either a folder for each sitting or the
    /// files of Your voice, whose names carry the time (a sitting ends where two are an hour apart). Each sitting is
    /// learnt from and the others are listened to, as waiting listens: in blocks of 0.1 s, after a second of quiet. A
    /// random split measures the recordings of one sitting against each other, which flatters (87 % on the recordings
    /// measured for C237, where the sittings gave 58 to 100 %); never split at random.
    /// `QUICKAI_TEST_WAKE_OTHER`, a folder of other speech, says how often it is taken for the word. Both must be
    /// absolute paths. Never commit the recordings: the repository is public. Synthetic voices in three sittings, with
    /// sentences that sound like the word, are made by the GUI tests' `resources/synth_voice.py` (Kokoro's voices, read by
    /// quickai-voice into nothing).
    #[test]
    #[ignore = "manual: a person's recordings of the wake word (QUICKAI_TEST_WAKE_VOICE)"]
    fn p3_i91_the_word_is_known_by_its_sound_in_another_sitting() {
        use super::super::wake_sound::Matcher;
        let Some(root) = std::env::var_os("QUICKAI_TEST_WAKE_VOICE") else {
            return;
        };
        let root = PathBuf::from(root);
        // cargo runs a test in its crate's folder: a relative path would be read from there
        assert!(
            root.is_absolute(),
            "QUICKAI_TEST_WAKE_VOICE must be an absolute path: {}",
            root.display()
        );
        let sittings = sittings_in(&root);
        assert!(
            sittings.len() >= 2,
            "{} holds {} sittings of recordings: two at least are needed",
            root.display(),
            sittings.len()
        );
        let other: Vec<Vec<f32>> = std::env::var_os("QUICKAI_TEST_WAKE_OTHER")
            .map(|d| {
                recordings_in(Path::new(&d))
                    .iter()
                    .filter_map(|p| super::super::capture::read_wav(p).ok())
                    .collect()
            })
            .unwrap_or_default();
        // as waiting hears it: a second of quiet, the recording, half a second of quiet, a tenth of a second at a time
        let heard = |m: &mut Matcher, samples: &[f32], threshold: f32| -> Option<f32> {
            m.reset();
            let mut sound = vec![0.0; RATE as usize];
            sound.extend_from_slice(samples);
            sound.extend(vec![0.0; RATE as usize / 2]);
            sound
                .chunks(RATE as usize / 10)
                .filter_map(|c| m.push(c, threshold))
                .map(|(d, _)| d)
                .reduce(f32::min)
        };
        let (mut found, mut tried) = (0, 0);
        for (name, paths) in &sittings {
            let own = own_voice(paths);
            let far = own
                .far()
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>();
            let Some(voice) = own.voice else {
                eprintln!("{name}: fewer than {} words", Voice::LEAST);
                continue;
            };
            let threshold = voice.threshold_at(0.5);
            let sure_below = voice.sure;
            eprintln!(
                "trained on {name} ({} recordings, {} recognised by the others, sure below {sure_below:.2}, far {:?})",
                voice.recordings(),
                voice.recognised,
                far
            );
            let mut m = Matcher::new(voice);
            for (test, test_paths) in sittings.iter().filter(|(n, _)| n != name) {
                let mut distances = Vec::new();
                let (mut hit, mut sure) = (0, 0);
                for p in test_paths {
                    let Ok(s) = super::super::capture::read_wav(p) else {
                        continue;
                    };
                    let d = heard(&mut m, &s, threshold);
                    hit += usize::from(d.is_some());
                    sure += usize::from(d.is_some_and(|d| d <= sure_below));
                    distances.push(m.closest);
                    eprintln!(
                        "    {}: {:.2}{}",
                        p.file_name().unwrap_or_default().to_string_lossy(),
                        m.closest,
                        match d {
                            Some(d) if d <= sure_below => ", surely the word",
                            Some(_) => ", the word if the speech model says so",
                            None => "",
                        }
                    );
                }
                distances.sort_by(f32::total_cmp);
                let median = distances
                    .get(distances.len() / 2)
                    .copied()
                    .unwrap_or(f32::NAN);
                eprintln!(
                    "  tested on {test}: recognised {hit} of {}, {sure} of them sure; median distance {median:.2}",
                    test_paths.len()
                );
                found += hit;
                tried += test_paths.len();
            }
            if !other.is_empty() {
                let mut taken = 0;
                let mut closest = f32::INFINITY;
                for s in &other {
                    taken += usize::from(heard(&mut m, s, threshold).is_some());
                    closest = closest.min(m.closest);
                }
                eprintln!(
                    "  other speech taken for the word: {taken} of {} (the closest at {closest:.2})",
                    other.len()
                );
            }
        }
        eprintln!("in all: {found} of {tried}");
        assert!(tried > 0 && found * 2 >= tried, "{found} of {tried}");
    }

    /// The sittings of a folder of recordings: its folders, each a sitting; else its files, a sitting ending where the
    /// times in two names (`said-<ms>-…`) are an hour apart.
    fn sittings_in(root: &Path) -> Vec<(String, Vec<PathBuf>)> {
        let mut folders: Vec<PathBuf> = std::fs::read_dir(root)
            .map(|d| {
                d.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        folders.sort();
        if !folders.is_empty() {
            return folders
                .iter()
                .map(|f| {
                    (
                        f.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        recordings_in(f),
                    )
                })
                .filter(|(_, p)| !p.is_empty())
                .collect();
        }
        let ms = |p: &Path| -> Option<u64> {
            p.file_stem()?
                .to_str()?
                .strip_prefix("said-")?
                .split('-')
                .next()?
                .parse()
                .ok()
        };
        let mut out: Vec<(String, Vec<PathBuf>)> = Vec::new();
        let mut last = None;
        for p in recordings_in(root) {
            let at = ms(&p);
            let new = match (last, at) {
                (Some(a), Some(b)) => b.saturating_sub(a) > 3_600_000,
                _ => out.is_empty(),
            };
            if new {
                out.push((format!("sitting {}", out.len() + 1), Vec::new()));
            }
            if let Some(s) = out.last_mut() {
                s.1.push(p);
            }
            last = at.or(last);
        }
        out
    }
}
