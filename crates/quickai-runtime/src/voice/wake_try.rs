//! Settings › Voice › Try it (C233): the wake word said as often as the person likes, in one recording that runs until
//! Stop. The spotter hears it as it comes, at the threshold the wake word listens with, and each time it would have
//! woken is marked. The recording is kept, to be played back, and the person marks where they said the word: how
//! easily each of those wakes it says which setting of Wakes would catch them all. What was recorded and marked is
//! kept in `~/.quickai/voice/wake-tries`, on this computer only, to tune the wake word with later.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::json;

use super::capture::{self, Recording};
use super::standby::{Spotter, FOUND_AFTER};
use super::RATE;

/// The longest a try runs before it stops by itself.
pub const LONGEST: Duration = Duration::from_secs(30);
/// How often the worker takes the microphone's samples and gives them to the spotter.
const BLOCK: Duration = Duration::from_millis(50);
/// The levels drawn: one for each stretch of this many samples (20 ms).
pub const LEVEL_SAMPLES: usize = (RATE / 50) as usize;
/// How many tries are kept: the oldest go.
const KEPT_TRIES: usize = 20;

/// Where a try is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    /// The microphone is being opened (the spotter starts meanwhile).
    #[default]
    Opening,
    /// Recording, and heard as it comes.
    Listening,
    /// Stopped: the spotter hears the last of it.
    Finishing,
    /// Whole.
    Done,
}

#[derive(Default)]
struct Live {
    phase: Phase,
    samples: Vec<f32>,
    levels: Vec<f32>,
    heard: Vec<f64>,
    hearing: bool,
    error: Option<String>,
    spotter: Option<Spotter>,
}

/// What a try shows while it runs.
pub struct View {
    pub phase: Phase,
    /// How much was recorded, in seconds.
    pub seconds: f64,
    /// How loud each 20 ms was (the peak, 0 to 1).
    pub levels: Vec<f32>,
    /// Where the word ended each time it would have woken, in seconds.
    pub heard: Vec<f64>,
    /// The spotter hears what comes (it may still be starting).
    pub hearing: bool,
    pub error: Option<String>,
}

/// A whole try: the recording, and where the word ended each time it would have woken (seconds).
#[derive(Clone, Debug, Default)]
pub struct Try {
    pub samples: Vec<f32>,
    pub heard: Vec<f64>,
}

impl Try {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / f64::from(RATE)
    }

    /// The samples of `from` to `to` seconds with a little around them, for the spotter to score.
    pub fn stretch(&self, from: f64, to: f64) -> Vec<f32> {
        let at = |s: f64| ((s.max(0.0) * f64::from(RATE)) as usize).min(self.samples.len());
        self.samples[at(from - 0.3)..at(to + 0.5)].to_vec()
    }

    /// The stretches of a second or more where nothing was marked (a little away from each mark): what the person said
    /// that was not the word, for what is learnt of the word not to wake on (C234).
    pub fn unmarked(&self, marks: &[Mark]) -> Vec<Vec<f32>> {
        let at = |s: f64| ((s.max(0.0) * f64::from(RATE)) as usize).min(self.samples.len());
        let mut sorted: Vec<&Mark> = marks.iter().collect();
        sorted.sort_by(|a, b| a.from.total_cmp(&b.from));
        let mut out = Vec::new();
        let mut from = 0.0;
        for m in sorted
            .iter()
            .map(|m| (m.from - 0.3, m.to + 0.3))
            .chain([(self.seconds(), self.seconds())])
        {
            if m.0 - from >= 1.0 {
                out.push(self.samples[at(from)..at(m.0)].to_vec());
            }
            from = f64::max(from, m.1);
        }
        out
    }
}

/// A try running on a thread of its own.
pub struct Listening {
    live: Arc<Mutex<Live>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

/// What the spotter needs to start, when there is none running to give.
pub struct SpotterFrom {
    pub program: PathBuf,
    pub dir: PathBuf,
}

impl Listening {
    /// Starts at once: the microphone (`rec`, one already open, else `microphone` opened on the worker) and the spotter
    /// (`spotter`, one already running, else started from `from`) with `keywords`, listening at `threshold`. `wake`
    /// asks for a frame.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        rec: Option<Recording>,
        microphone: Option<String>,
        spotter: Option<Spotter>,
        from: SpotterFrom,
        keywords: String,
        threshold: f32,
        wake: impl Fn() + Send + 'static,
    ) -> Listening {
        let live = Arc::new(Mutex::new(Live::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (l, s) = (Arc::clone(&live), Arc::clone(&stop));
        let worker = std::thread::Builder::new()
            .name("wake word try".into())
            .spawn(move || {
                run(
                    &l, &s, rec, microphone, spotter, from, keywords, threshold, &wake,
                )
            })
            .ok();
        if worker.is_none() {
            if let Ok(mut l) = live.lock() {
                l.error = Some("a thread to listen on could not be started".into());
                l.phase = Phase::Done;
            }
        }
        Listening { live, stop, worker }
    }

    pub fn view(&self) -> View {
        let Ok(l) = self.live.lock() else {
            return View {
                phase: Phase::Done,
                seconds: 0.0,
                levels: Vec::new(),
                heard: Vec::new(),
                hearing: false,
                error: Some("the try stopped".into()),
            };
        };
        View {
            phase: l.phase,
            seconds: l.samples.len() as f64 / f64::from(RATE),
            levels: l.levels.clone(),
            heard: l.heard.clone(),
            hearing: l.hearing,
            error: l.error.clone(),
        }
    }

    /// Stops recording; the spotter hears the rest.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn finished(&self) -> bool {
        self.live.lock().map_or(true, |l| l.phase == Phase::Done)
    }

    /// The try, once finished, with the spotter to score the marks with (and give back), or why it could not be.
    pub fn take(mut self) -> (Result<Try, String>, Option<Spotter>) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let Ok(mut l) = self.live.lock() else {
            return (Err("the try stopped".into()), None);
        };
        let spotter = l.spotter.take();
        if l.samples.is_empty() {
            let why = l
                .error
                .take()
                .unwrap_or_else(|| "nothing was recorded".into());
            return (Err(why), spotter);
        }
        let mut heard = std::mem::take(&mut l.heard);
        heard.sort_by(f64::total_cmp);
        (
            Ok(Try {
                samples: std::mem::take(&mut l.samples),
                heard,
            }),
            spotter,
        )
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    live: &Mutex<Live>,
    stop: &AtomicBool,
    rec: Option<Recording>,
    microphone: Option<String>,
    spotter: Option<Spotter>,
    from: SpotterFrom,
    keywords: String,
    threshold: f32,
    wake: &(impl Fn() + Send),
) {
    let set = |f: &dyn Fn(&mut Live)| {
        if let Ok(mut l) = live.lock() {
            f(&mut l);
        }
        wake();
    };
    // the spotter: the one given, or one started meanwhile on a thread of its own (it takes a moment)
    let (tx, starting) = std::sync::mpsc::channel();
    match spotter {
        Some(mut s) => {
            let ready = if s.keywords.as_deref() == Some(keywords.as_str()) {
                Ok(())
            } else {
                s.set_keywords(&keywords)
            };
            let _ = tx.send(ready.map(|()| s));
        }
        None => {
            let keywords = keywords.clone();
            std::thread::spawn(move || {
                let started = Spotter::start(&from.program, &from.dir).and_then(|mut s| {
                    s.set_keywords(&keywords)?;
                    Ok(s)
                });
                let _ = tx.send(started);
            });
        }
    }
    let rec = match rec {
        Some(rec) => Ok(rec),
        None => capture::start(microphone.as_deref()),
    };
    let rec = match rec {
        Ok(rec) => rec,
        Err(e) => {
            let why = format!("The microphone does not work: {}", e.detail());
            set(&|l| {
                l.error = Some(why.clone());
                l.phase = Phase::Done;
            });
            return;
        }
    };
    // what came before the try (a microphone that was open) is not part of it
    let _ = rec.take();
    let began = Instant::now();
    set(&|l| l.phase = Phase::Listening);
    let mut spotter: Option<Spotter> = None;
    let mut fed = 0usize;
    let mut partial = 0usize;
    let hear = |s: &mut Spotter, fed: &mut usize, heard: Vec<f64>| -> Result<(), String> {
        let new: Vec<f32> = live
            .lock()
            .map(|l| l.samples[*fed..].to_vec())
            .unwrap_or_default();
        if !new.is_empty() {
            s.audio(&new)?;
            *fed += new.len();
        }
        let mut more = heard;
        more.extend(s.heard_all()?);
        if !more.is_empty() {
            if let Ok(mut l) = live.lock() {
                l.heard
                    .extend(more.into_iter().map(|at| (at - FOUND_AFTER).max(0.0)));
            }
        }
        Ok(())
    };
    let give_up = |spotter: &mut Option<Spotter>, why: String| {
        *spotter = None;
        set(&|l| {
            l.error = Some(why.clone());
            l.hearing = false;
        });
    };
    let mut no_spotter = false;
    loop {
        std::thread::sleep(BLOCK);
        let new = rec.take();
        if let Ok(mut l) = live.lock() {
            push_levels(&mut l, &new, &mut partial);
        }
        if let Some(e) = rec.error() {
            set(&|l| l.error = Some(format!("The microphone stopped: {}", e.detail())));
            break;
        }
        if spotter.is_none() && !no_spotter {
            match starting.try_recv() {
                Ok(Ok(mut s)) => match s.begin(threshold) {
                    Ok(()) => {
                        spotter = Some(s);
                        set(&|l| l.hearing = true);
                    }
                    Err(why) => {
                        no_spotter = true;
                        give_up(&mut spotter, why);
                    }
                },
                Ok(Err(why)) => {
                    no_spotter = true;
                    give_up(&mut spotter, why);
                }
                Err(_) => {}
            }
        }
        if let Some(s) = spotter.as_mut() {
            if let Err(why) = hear(s, &mut fed, Vec::new()) {
                give_up(&mut spotter, why);
            }
        }
        wake();
        if stop.load(Ordering::SeqCst) || began.elapsed() >= LONGEST {
            break;
        }
    }
    drop(rec);
    set(&|l| l.phase = Phase::Finishing);
    // a spotter still starting hears all of it once it has
    if spotter.is_none() && !no_spotter {
        if let Ok(started) = starting.recv_timeout(Duration::from_secs(20)) {
            match started.and_then(|mut s| s.begin(threshold).map(|()| s)) {
                Ok(s) => spotter = Some(s),
                Err(why) => give_up(&mut spotter, why),
            }
        }
    }
    if let Some(mut s) = spotter.take() {
        let ended = hear(&mut s, &mut fed, Vec::new())
            .and_then(|()| s.finish())
            .and_then(|last| hear(&mut s, &mut fed, last));
        match ended {
            Ok(()) => spotter = Some(s),
            Err(why) => give_up(&mut spotter, why),
        }
    }
    let kept = spotter;
    if let Ok(mut l) = live.lock() {
        l.spotter = kept;
        l.phase = Phase::Done;
    }
    wake();
}

/// Adds `new` to the samples, and a level for each 20 ms made whole (`partial` samples of the last one came before).
fn push_levels(l: &mut Live, new: &[f32], partial: &mut usize) {
    for &x in new {
        let a = x.abs().min(1.0);
        if *partial == 0 {
            l.levels.push(a);
        } else if let Some(last) = l.levels.last_mut() {
            *last = last.max(a);
        }
        *partial = (*partial + 1) % LEVEL_SAMPLES;
    }
    l.samples.extend_from_slice(new);
}

/// The levels of a recording (the peak of each 20 ms), for a try read back.
pub fn levels_of(samples: &[f32]) -> Vec<f32> {
    samples
        .chunks(LEVEL_SAMPLES)
        .map(|c| c.iter().fold(0f32, |m, x| m.max(x.abs().min(1.0))))
        .collect()
}

/// The word under `t` (seconds) in a recording's `levels` (a level for each 20 ms): the stretch louder than the room
/// around it, short pauses inside a word ("Se-bas-tian") kept, with a little either side. `None` when nothing is
/// louder than the room within 0.3 s of it.
pub fn word_at(levels: &[f32], t: f64) -> Option<(f64, f64)> {
    let n = levels.len();
    if n < 10 {
        return None;
    }
    let mut sorted = levels.to_vec();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[n / 5];
    let peak = sorted[(n * 98 / 100).min(n - 1)];
    if peak <= floor * 2.0 + 1e-4 {
        return None;
    }
    let loud = floor + (peak - floor) * 0.12;
    let at = ((t * 50.0) as usize).min(n - 1);
    // the nearest loud frame within 0.3 s
    let near = (0..=15usize).find_map(|d| {
        [at.checked_sub(d), Some(at + d).filter(|&i| i < n)]
            .into_iter()
            .flatten()
            .find(|&i| levels[i] > loud)
    })?;
    // out from it while it is loud, over pauses of up to 160 ms
    const PAUSE: usize = 8;
    let (mut left, mut quiet) = (near, 0);
    let mut k = near;
    while k > 0 && near - k < 125 {
        k -= 1;
        if levels[k] > loud {
            left = k;
            quiet = 0;
        } else {
            quiet += 1;
            if quiet > PAUSE {
                break;
            }
        }
    }
    let (mut right, mut quiet) = (near, 0);
    let mut k = near;
    while k + 1 < n && k - near < 125 {
        k += 1;
        if levels[k] > loud {
            right = k;
            quiet = 0;
        } else {
            quiet += 1;
            if quiet > PAUSE {
                break;
            }
        }
    }
    let seconds = n as f64 / 50.0;
    Some((
        (left as f64 / 50.0 - 0.06).max(0.0),
        ((right + 1) as f64 / 50.0 + 0.06).min(seconds),
    ))
}

// ---- what the marks say ---------------------------------------------------------------------------------------------

/// Where the person said the word, in seconds, and how easily it wakes the spotter there (the highest threshold that
/// wakes it, 0 when none does), once scored.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub from: f64,
    pub to: f64,
    pub score: Option<Result<f32, String>>,
}

/// A time the spotter would have woken (`end`, where the word ended) belongs to a mark when it falls in it, or just
/// after it (the end of a word is often marked a little early).
pub fn within(end: f64, mark: &Mark) -> bool {
    end >= mark.from - 0.2 && end <= mark.to + 0.6
}

/// The times it would have woken outside every mark: by mistake, once the person marked where they said it.
pub fn mistaken(heard: &[f64], marks: &[Mark]) -> usize {
    heard
        .iter()
        .filter(|&&end| !marks.iter().any(|m| within(end, m)))
        .count()
}

/// What the scores of the marks say of the setting of Wakes (`super::wake_word::threshold`, 0.40 at Seldom to 0.10 at
/// Easily).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Advice {
    /// Every mark wakes it at the setting there is.
    AllWake,
    /// This setting (0 to 1) would wake on every mark.
    MoveTo(f32),
    /// Even Easily misses some of them.
    OutOfReach,
}

/// The advice for marks scored `scores`, at the setting `sensitivity` (0 to 1).
pub fn advice(scores: &[f32], sensitivity: f32) -> Option<Advice> {
    let lowest = scores.iter().copied().reduce(f32::min)?;
    let now = super::wake_word::threshold(sensitivity, false);
    if lowest >= now - 1e-3 {
        return Some(Advice::AllWake);
    }
    // the threshold must come down to the lowest score: a setting a little past it, rounded up to a hundredth
    let needed = (0.40 - lowest) / 0.30;
    if needed > 1.0 + 1e-3 {
        return Some(Advice::OutOfReach);
    }
    Some(Advice::MoveTo(((needed * 100.0).ceil() / 100.0).min(1.0)))
}

// ---- kept on this computer --------------------------------------------------------------------------------------------

/// Where the tries are kept: a folder for each, with its recording (`try.wav`) and what was heard and marked
/// (`try.json`).
pub fn tries_dir() -> PathBuf {
    super::voices::voice_dir().join("wake-tries")
}

/// How many tries are kept.
pub fn kept() -> usize {
    std::fs::read_dir(tries_dir())
        .map(|d| d.flatten().filter(|e| e.path().is_dir()).count())
        .unwrap_or(0)
}

/// Keeps `t` in a folder of its own in `root` (`tries_dir`), with what it heard; the oldest beyond `KEPT_TRIES` go.
pub fn save_in(root: &Path, t: &Try, word: &str, threshold: f32) -> Result<PathBuf, String> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let folder = root.join(format!("try-{secs}"));
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    std::fs::write(
        folder.join("try.wav"),
        super::speak::wav16(&t.samples, RATE),
    )
    .map_err(|e| format!("{}: {e}", folder.display()))?;
    write_marks(&folder, t, word, threshold, &[])?;
    // the oldest go (the names count up in time)
    let mut all: Vec<PathBuf> = std::fs::read_dir(root)
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    all.sort();
    let over = all.len().saturating_sub(KEPT_TRIES);
    for old in &all[..over] {
        let _ = std::fs::remove_dir_all(old);
    }
    Ok(folder)
}

/// Saves a try where the person chose: the recording at `wav`, and what was heard and marked beside it (the same name,
/// `.json`).
pub fn save_as(
    wav: &Path,
    t: &Try,
    word: &str,
    threshold: f32,
    marks: &[Mark],
) -> Result<(), String> {
    std::fs::write(wav, super::speak::wav16(&t.samples, RATE))
        .map_err(|e| format!("{}: {e}", wav.display()))?;
    let text = serde_json::to_string_pretty(&marks_json(t, word, threshold, marks))
        .map_err(|e| e.to_string())?;
    let json = wav.with_extension("json");
    std::fs::write(&json, text).map_err(|e| format!("{}: {e}", json.display()))
}

/// Writes what was heard and marked in a try's folder (`try.json`).
pub fn write_marks(
    folder: &Path,
    t: &Try,
    word: &str,
    threshold: f32,
    marks: &[Mark],
) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&marks_json(t, word, threshold, marks))
        .map_err(|e| e.to_string())?;
    std::fs::write(folder.join("try.json"), text).map_err(|e| format!("{}: {e}", folder.display()))
}

/// What `try.json` holds.
fn marks_json(t: &Try, word: &str, threshold: f32, marks: &[Mark]) -> serde_json::Value {
    let marked: Vec<_> = marks
        .iter()
        .map(|m| {
            json!({
                "from": (m.from * 100.0).round() / 100.0,
                "to": (m.to * 100.0).round() / 100.0,
                "score": m.score.as_ref().and_then(|s| s.as_ref().ok().copied()),
            })
        })
        .collect();
    json!({
        "word": word,
        "threshold": threshold,
        "seconds": (t.seconds() * 100.0).round() / 100.0,
        "rate": RATE,
        "heard": t.heard.iter().map(|h| (h * 100.0).round() / 100.0).collect::<Vec<_>>(),
        "marked": marked,
        "app": env!("CARGO_PKG_VERSION"),
    })
}

/// Removes every try kept.
pub fn delete_all() -> Result<(), String> {
    let dir = tries_dir();
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(from: f64, to: f64) -> Mark {
        Mark {
            from,
            to,
            score: None,
        }
    }

    #[test]
    fn a_time_it_woke_outside_every_mark_is_a_mistake() {
        let marks = [mark(1.0, 1.8), mark(4.0, 4.9)];
        // the word's end a little after the mark is still the mark's
        assert!(within(2.3, &marks[0]));
        assert!(!within(2.6, &marks[0]));
        assert_eq!(mistaken(&[1.7, 2.3, 3.0, 4.95], &marks), 1);
        assert_eq!(mistaken(&[], &marks), 0);
    }

    #[test]
    fn the_scores_of_the_marks_say_which_setting_catches_them_all() {
        // in the middle the threshold is 0.25
        assert_eq!(advice(&[], 0.5), None);
        assert_eq!(advice(&[0.30, 0.25], 0.5), Some(Advice::AllWake));
        // 0.16 needs (0.40 - 0.16) / 0.30 = 0.8
        assert_eq!(advice(&[0.30, 0.16], 0.5), Some(Advice::MoveTo(0.8)));
        assert_eq!(advice(&[0.30, 0.05], 0.5), Some(Advice::OutOfReach));
        assert_eq!(advice(&[0.0], 0.5), Some(Advice::OutOfReach));
    }

    #[test]
    fn the_levels_are_the_peak_of_each_20_ms_as_they_come_or_after() {
        let mut l = Live::default();
        let mut partial = 0;
        let a: Vec<f32> = (0..500).map(|i| if i == 100 { 0.5 } else { 0.1 }).collect();
        push_levels(&mut l, &a[..200], &mut partial);
        push_levels(&mut l, &a[200..], &mut partial);
        assert_eq!(l.levels, vec![0.5, 0.1]);
        assert_eq!(levels_of(&a), l.levels);
        assert_eq!(l.samples.len(), 500);
    }

    #[test]
    fn p3_i85_a_try_is_kept_with_what_was_heard_and_marked_and_only_the_newest_are() {
        let root = std::env::temp_dir().join(format!("quickai-wake-tries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let t = Try {
            samples: vec![0.25; RATE as usize],
            heard: vec![0.61],
        };
        let folder = save_in(&root, &t, "Sebastian", 0.25).unwrap();
        let wav = capture::read_wav(&folder.join("try.wav")).unwrap();
        assert_eq!(wav.len(), t.samples.len());
        let marks = [Mark {
            from: 0.2,
            to: 0.7,
            score: Some(Ok(0.35)),
        }];
        write_marks(&folder, &t, "Sebastian", 0.25, &marks).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(folder.join("try.json")).unwrap())
                .unwrap();
        assert_eq!(v["word"], "Sebastian");
        assert_eq!(v["heard"][0], 0.61);
        assert_eq!(
            v["marked"][0]["score"]
                .as_f64()
                .map(|s| (s * 100.0).round()),
            Some(35.0)
        );
        for k in 0..KEPT_TRIES + 2 {
            std::fs::create_dir_all(root.join(format!("try-0{k:03}"))).unwrap();
        }
        save_in(&root, &t, "Sebastian", 0.25).unwrap();
        let left = std::fs::read_dir(&root).unwrap().count();
        assert_eq!(left, KEPT_TRIES);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A click marks the word under it: "Se-bas-tian" with its short pauses, not the room around, nor the next word.
    #[test]
    fn a_click_marks_the_word_under_it() {
        // 4 s: room, a word of three parts at 1.0-1.6 s, room, another word at 2.5-2.9 s
        let mut levels = vec![0.01f32; 200];
        for (from, to) in [(50, 62), (66, 72), (75, 80), (125, 145)] {
            for l in &mut levels[from..to] {
                *l = 0.5;
            }
        }
        let (a, b) = word_at(&levels, 1.3).unwrap();
        assert!(
            (a - 0.94).abs() < 0.01 && (b - 1.66).abs() < 0.01,
            "{a} {b}"
        );
        // a click a little before the word finds it
        assert_eq!(word_at(&levels, 0.85), Some((a, b)));
        let (c, d) = word_at(&levels, 2.7).unwrap();
        assert!(
            (c - 2.44).abs() < 0.01 && (d - 2.96).abs() < 0.01,
            "{c} {d}"
        );
        // in the room, far from both
        assert_eq!(word_at(&levels, 2.0), None);
        assert_eq!(word_at(&[0.01; 200], 1.0), None);
    }

    #[test]
    fn a_stretch_to_score_has_a_little_around_the_mark() {
        let t = Try {
            samples: (0..RATE * 3).map(|i| i as f32).collect(),
            heard: Vec::new(),
        };
        let s = t.stretch(1.0, 1.5);
        assert_eq!(s.len(), (RATE as f64 * 1.3) as usize);
        assert_eq!(s[0], (RATE as f64 * 0.7) as f32);
        // at the ends, what there is
        assert_eq!(t.stretch(0.0, 2.9).len(), RATE as usize * 3);
    }

    #[test]
    fn what_was_not_marked_is_the_stretches_of_a_second_or_more_away_from_the_marks() {
        let t = Try {
            samples: vec![0.0; RATE as usize * 6],
            heard: Vec::new(),
        };
        let secs = |v: &Vec<Vec<f32>>| -> Vec<f64> {
            v.iter().map(|s| s.len() as f64 / f64::from(RATE)).collect()
        };
        // 0..1.2 and 3.8..6; 2.3..2.7 is too short
        let got = t.unmarked(&[mark(2.7, 3.5), mark(1.5, 2.0)]);
        let got = secs(&got);
        assert_eq!(got.len(), 2);
        assert!(
            (got[0] - 1.2).abs() < 0.01 && (got[1] - 2.2).abs() < 0.01,
            "{got:?}"
        );
        assert_eq!(secs(&t.unmarked(&[])), vec![6.0]);
    }
}
