//! Waiting for the wake word (C231), at little cost: a thread of its own takes the microphone's samples ten times a
//! second, and the loudness check (`vad`) lets only the stretches where someone may be talking (with the half second
//! before each) through to the spotter, quickai-voice `--wake` (sherpa-onnx's keyword spotting), a program of its own
//! as quickai-voice is for reading aloud. In a quiet room only the loudness check runs. The window is not woken until
//! the word is heard, and then gets the microphone's recording, still running, with the stretch so far, so that what
//! is said right after the word ("Sebastian, what time is it") is not lost.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::capture::{MicError, Recording};
use super::settings::WAKE_MODEL;
use super::vad::{Heard, Vad};
use super::RATE;

/// How often the thread takes the microphone's samples: ten times a second.
const BLOCK: Duration = Duration::from_millis(100);
/// The sound kept from before a stretch began (the start of a word comes before it is loud enough), and the most a
/// stretch may last before it is begun again.
const PRE_ROLL: usize = RATE as usize * 6 / 10;
const LONGEST_STRETCH: usize = RATE as usize * 15;
/// The quiet that ends a stretch.
const STRETCH_QUIET_MS: u32 = 600;
/// The quietest a voice is taken to be by the gate, whatever the room: a third of the usual, for a quiet microphone
/// (2026-12-05: the gate never opened for a voice 20 dB under a usual one, which the spotter heard well; the spotter,
/// not the gate, says whether the word was said).
const LEAST_VOICE: f32 = 0.004;
/// What is kept of the microphone: two seconds.
const KEPT: usize = RATE as usize * 2;
/// How long after the word's end the spotter tells it (`at` is how much of the stretch it had been given then): 0.28 to
/// 0.52 s for "Sebastian" said by ten voices, about 0.55 s for "lovely child" (2026-12-04).
pub const FOUND_AFTER: f64 = 0.4;

/// quickai-voice `--wake`, running with the wake word's model.
pub struct Spotter {
    child: Child,
    input: ChildStdin,
    lines: Receiver<String>,
    errors: Arc<Mutex<VecDeque<String>>>,
    /// The keyword lines it was given last.
    pub keywords: Option<String>,
    /// The program's version, as it said when ready.
    pub version: Option<String>,
}

impl Spotter {
    /// Starts `program` with the model in `dir` (`WAKE_MODEL`'s files), and waits until it is ready.
    pub fn start(program: &Path, dir: &Path) -> Result<Spotter, String> {
        let file = |i: usize| dir.join(WAKE_MODEL.files[i].name);
        let mut command = Command::new(program);
        command
            .arg("--wake")
            .arg("--encoder")
            .arg(file(0))
            .arg("--decoder")
            .arg(file(1))
            .arg("--joiner")
            .arg(file(2))
            .arg("--tokens")
            .arg(file(3))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("{} could not be started: {e}", program.display()))?;
        let (Some(input), Some(output), Some(error)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            return Err("the voice program could not be talked to".into());
        };
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let errors = Arc::new(Mutex::new(VecDeque::new()));
        let kept = Arc::clone(&errors);
        std::thread::spawn(move || {
            let mut error = error;
            let mut text = String::new();
            let mut buf = [0u8; 1024];
            while let Ok(n) = error.read(&mut buf) {
                if n == 0 {
                    break;
                }
                text.push_str(&String::from_utf8_lossy(&buf[..n]));
                while let Some(end) = text.find('\n') {
                    let line: String = text.drain(..=end).collect();
                    if let Ok(mut lines) = kept.lock() {
                        lines.push_back(line.trim_end().to_string());
                        while lines.len() > 20 {
                            lines.pop_front();
                        }
                    }
                }
            }
        });
        let mut spotter = Spotter {
            child,
            input,
            lines,
            errors,
            keywords: None,
            version: None,
        };
        let ready = spotter.answer(Duration::from_secs(20), |v| v.get("ready").is_some())?;
        spotter.version = ready
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string);
        if ready.get("ready").and_then(Value::as_bool) != Some(true) {
            return Err(ready
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("the wake word's model could not be loaded")
                .to_string());
        }
        Ok(spotter)
    }

    /// The first line it says that `wanted` takes, within `within`; the lines before it are dropped.
    fn answer(
        &mut self,
        within: Duration,
        wanted: impl Fn(&Value) -> bool,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let Ok(v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if wanted(&v) {
                        return Ok(v);
                    }
                    if let Some(e) = v.get("error").and_then(Value::as_str) {
                        if v.as_object().is_some_and(|o| o.len() == 1) {
                            return Err(e.to_string());
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err("the voice program did not answer in time".into())
                }
                Err(RecvTimeoutError::Disconnected) => return Err(self.why_it_stopped()),
            }
        }
    }

    /// Why the program stopped: an old one without `--wake`, or what it said last.
    fn why_it_stopped(&mut self) -> String {
        let said = self
            .errors
            .lock()
            .map(|l| l.iter().cloned().collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        if said.contains("--wake is not an option") {
            return "this voice program is too old for the wake word: it needs quickai-voice 0.3.0 or later".into();
        }
        let _ = self.child.try_wait();
        if said.trim().is_empty() {
            "the voice program stopped".into()
        } else {
            format!("the voice program stopped: {}", said.trim())
        }
    }

    fn send(&mut self, head: &str, body: &[u8]) -> Result<(), String> {
        let mut out = Vec::with_capacity(head.len() + 1 + body.len());
        out.extend_from_slice(head.as_bytes());
        out.push(b'\n');
        out.extend_from_slice(body);
        self.input
            .write_all(&out)
            .and_then(|()| self.input.flush())
            .map_err(|_| self.why_it_stopped())
    }

    fn samples(samples: &[f32]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    /// Gives it the keyword lines (`wake_word::Tokenizer::keyword_lines`), and waits for it to take them.
    pub fn set_keywords(&mut self, lines: &str) -> Result<(), String> {
        self.drain()?;
        self.send(&format!("keywords {}", lines.len()), lines.as_bytes())?;
        let v = self.answer(Duration::from_secs(10), |v| v.get("keywords").is_some())?;
        if v.get("keywords").and_then(Value::as_bool) == Some(true) {
            self.keywords = Some(lines.to_string());
            Ok(())
        } else {
            Err(v
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("the wake word's model cannot spot this word")
                .to_string())
        }
    }

    pub fn begin(&mut self, threshold: f32) -> Result<(), String> {
        self.send(&format!("begin {threshold:.3}"), &[])
    }

    pub fn audio(&mut self, samples: &[f32]) -> Result<(), String> {
        self.send(
            &format!("audio {}", samples.len()),
            &Spotter::samples(samples),
        )
    }

    pub fn end(&mut self) -> Result<(), String> {
        self.send("end", &[])
    }

    /// What it said since it was last asked, without waiting: the seconds into the stretch where the word ended,
    /// when it heard it.
    pub fn woken(&mut self) -> Result<Option<f64>, String> {
        let mut woke = None;
        loop {
            match self.lines.try_recv() {
                Ok(line) => {
                    let Ok(v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if v.get("woke").is_some() {
                        woke = woke.or(Some(v.get("at").and_then(Value::as_f64).unwrap_or(0.0)));
                    } else if let Some(e) = v.get("error").and_then(Value::as_str) {
                        return Err(e.to_string());
                    }
                }
                Err(TryRecvError::Empty) => return Ok(woke),
                Err(TryRecvError::Disconnected) => return Err(self.why_it_stopped()),
            }
        }
    }

    /// Every time it heard the word since it was last asked, without waiting: the seconds into the stretch at which it
    /// told each (Try it, which marks them all).
    pub fn heard_all(&mut self) -> Result<Vec<f64>, String> {
        let mut heard = Vec::new();
        loop {
            match self.lines.try_recv() {
                Ok(line) => {
                    let Ok(v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if v.get("woke").is_some() {
                        heard.push(v.get("at").and_then(Value::as_f64).unwrap_or(0.0));
                    } else if let Some(e) = v.get("error").and_then(Value::as_str) {
                        return Err(e.to_string());
                    }
                }
                Err(TryRecvError::Empty) => return Ok(heard),
                Err(TryRecvError::Disconnected) => return Err(self.why_it_stopped()),
            }
        }
    }

    /// Ends the stretch and waits until it is heard to its end: the times it heard the word in its last part.
    pub fn finish(&mut self) -> Result<Vec<f64>, String> {
        self.end()?;
        let mut heard = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let Ok(v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if v.get("woke").is_some() {
                        heard.push(v.get("at").and_then(Value::as_f64).unwrap_or(0.0));
                    } else if v.get("ended").is_some() {
                        return Ok(heard);
                    } else if let Some(e) = v.get("error").and_then(Value::as_str) {
                        return Err(e.to_string());
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err("the voice program did not answer in time".into())
                }
                Err(RecvTimeoutError::Disconnected) => return Err(self.why_it_stopped()),
            }
        }
    }

    /// Drops what it said and was not read (the end of a stretch).
    fn drain(&mut self) -> Result<(), String> {
        self.woken().map(|_| ())
    }

    /// It can spell (quickai-voice 0.5.0 or later): an older one would take the samples for requests, and stop.
    pub fn can_spell(&self) -> bool {
        let parts: Vec<u64> = self
            .version
            .as_deref()
            .unwrap_or("0")
            .split(['.', '-', '+'])
            .take(2)
            .map(|p| p.parse().unwrap_or(0))
            .collect();
        matches!(parts.as_slice(), [major, minor] if (*major, *minor) >= (0, 5))
    }

    /// What the model hears in `samples`, as its tokens (QuickAI learns how a person says the word).
    pub fn spell(&mut self, samples: &[f32]) -> Result<Vec<String>, String> {
        if !self.can_spell() {
            return Err(
                "learning how you say it needs QuickAI's voice program 0.5.0 or later".into(),
            );
        }
        self.drain()?;
        self.send(
            &format!("spell {}", samples.len()),
            &Spotter::samples(samples),
        )?;
        let v = self.answer(Duration::from_secs(60), |v| v.get("spelt").is_some())?;
        Ok(v.get("tokens")
            .and_then(Value::as_array)
            .map(|t| {
                t.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default())
    }

    /// How easily `samples` (a try of the word) wake it: the highest threshold at which they do, 0 when none.
    pub fn score(&mut self, samples: &[f32]) -> Result<f32, String> {
        self.drain()?;
        self.send(
            &format!("score {}", samples.len()),
            &Spotter::samples(samples),
        )?;
        let v = self.answer(Duration::from_secs(60), |v| v.get("score").is_some())?;
        Ok(v.get("score").and_then(Value::as_f64).unwrap_or(0.0) as f32)
    }
}

impl Drop for Spotter {
    fn drop(&mut self) {
        let _ = self.input.write_all(b"quit\n");
        let _ = self.input.flush();
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Where the wake word's model is on this computer, when all of it is.
pub fn model_dir() -> Option<PathBuf> {
    WAKE_MODEL
        .found_in(
            &crate::paths::bundled_speech_dir(),
            &crate::paths::user_speech_dir(),
        )
        .and_then(|first| first.parent().map(Path::to_path_buf))
}

/// How waiting ended.
pub enum Outcome {
    /// It was stopped.
    Stopped,
    /// The word was heard: the stretch it was heard in (from the half second before it began), and where the word
    /// ended in it.
    Woke { samples: Vec<f32>, word_end: usize },
    /// The voice program failed.
    Failed(String),
    /// The microphone stopped.
    Microphone(MicError),
}

/// What a thread of waiting gives back: the recording (still running) and the spotter, for the next use.
pub struct Parts {
    pub rec: Recording,
    pub spotter: Spotter,
    pub outcome: Outcome,
}

/// A thread waiting for the wake word.
pub struct Standby {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    worker: Option<JoinHandle<Parts>>,
}

impl Standby {
    /// Waits on `rec` with `spotter` (given its keywords) at `threshold`; `wake` is called when it ends by itself (the
    /// word was heard, or something failed), for the window to look.
    pub fn start(
        rec: Recording,
        spotter: Spotter,
        threshold: f32,
        wake: impl Fn() + Send + 'static,
    ) -> Standby {
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let (s, d) = (Arc::clone(&stop), Arc::clone(&done));
        let worker = std::thread::spawn(move || {
            let parts = wait(rec, spotter, threshold, &s);
            d.store(true, Ordering::SeqCst);
            if !s.load(Ordering::SeqCst) {
                wake();
            }
            parts
        });
        Standby {
            stop,
            done,
            worker: Some(worker),
        }
    }

    /// It ended by itself: `stop` gives what came of it at once.
    pub fn finished(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }

    /// Stops it (if it has not ended), and gives back its parts. `None` only if its thread failed.
    pub fn stop(mut self) -> Option<Parts> {
        self.stop.store(true, Ordering::SeqCst);
        self.worker.take().and_then(|w| w.join().ok())
    }
}

impl Drop for Standby {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

/// The thread: stretches of sound to the spotter until it hears the word, or is stopped.
fn wait(rec: Recording, mut spotter: Spotter, threshold: f32, stop: &AtomicBool) -> Parts {
    let mut vad = Vad::with_least_voice(STRETCH_QUIET_MS, LEAST_VOICE);
    let mut kept: VecDeque<f32> = VecDeque::with_capacity(KEPT + RATE as usize);
    // the stretch being heard, and the one before it (the word may be told after its stretch ended)
    let mut stretch: Option<Vec<f32>> = None;
    let mut last: Vec<f32> = Vec::new();
    let failed = |rec, spotter, why: String| Parts {
        rec,
        spotter,
        outcome: Outcome::Failed(why),
    };
    // what it said of the last stretch after the word was taken (the end of it) is not this waiting's
    if let Err(why) = spotter.drain() {
        return failed(rec, spotter, why);
    }
    loop {
        if stop.load(Ordering::SeqCst) {
            if stretch.is_some() {
                let _ = spotter.end();
            }
            return Parts {
                rec,
                spotter,
                outcome: Outcome::Stopped,
            };
        }
        std::thread::sleep(BLOCK);
        if let Some(e) = rec.error() {
            return Parts {
                rec,
                spotter,
                outcome: Outcome::Microphone(e),
            };
        }
        let fresh = rec.take();
        if !fresh.is_empty() {
            kept.extend(fresh.iter().copied());
            while kept.len() > KEPT {
                kept.pop_front();
            }
            let heard = vad.push(&fresh);
            let sent = match &mut stretch {
                None if heard == Heard::Began => {
                    let from = kept.len().saturating_sub(PRE_ROLL);
                    let pre: Vec<f32> = kept.range(from..).copied().collect();
                    let r = spotter.begin(threshold).and_then(|()| spotter.audio(&pre));
                    stretch = Some(pre);
                    r
                }
                None => Ok(()),
                Some(s) => {
                    s.extend_from_slice(&fresh);
                    let mut r = spotter.audio(&fresh);
                    if heard == Heard::Ended || s.len() > LONGEST_STRETCH {
                        r = r.and_then(|()| spotter.end());
                        let long = s.len() > LONGEST_STRETCH;
                        last = stretch.take().unwrap_or_default();
                        // still talking after a long stretch: it begins again, with the sound before
                        if long && heard != Heard::Ended {
                            let from = kept.len().saturating_sub(PRE_ROLL);
                            let pre: Vec<f32> = kept.range(from..).copied().collect();
                            r = r
                                .and_then(|()| spotter.begin(threshold))
                                .and_then(|()| spotter.audio(&pre));
                            stretch = Some(pre);
                        }
                    }
                    r
                }
            };
            if let Err(why) = sent {
                return failed(rec, spotter, why);
            }
        }
        match spotter.woken() {
            Ok(Some(at)) => {
                let samples = match stretch.take() {
                    Some(s) => {
                        let _ = spotter.end();
                        s
                    }
                    None => std::mem::take(&mut last),
                };
                let word_end =
                    (((at - FOUND_AFTER).max(0.0) * f64::from(RATE)) as usize).min(samples.len());
                return Parts {
                    rec,
                    spotter,
                    outcome: Outcome::Woke { samples, word_end },
                };
            }
            Ok(None) => {}
            Err(why) => return failed(rec, spotter, why),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::testkit::{scratch, wait_until};
    use std::sync::atomic::AtomicUsize;

    /// A stand-in for quickai-voice `--wake`: it wakes once a stretch has had 0.7 s of loud sound, refuses keywords
    /// with BAD in them, scores 0.45 what has loud sound and 0 what has not, and writes each request's first line to
    /// `calls` beside it. Named `dies…`, it ends at the first audio; named `old…`, it is a voice program without
    /// `--wake`.
    const FAKE: &str = r#"#!/usr/bin/env python3
import json, os, struct, sys
me = os.path.basename(sys.argv[0])
here = os.path.dirname(os.path.abspath(__file__))
def say(o):
    sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def note(line):
    with open(os.path.join(here, "calls"), "a") as f: f.write(line + "\n")
if me.startswith("old") or "--wake" not in sys.argv:
    sys.stderr.write("--wake is not an option\n"); sys.exit(2)
say({"ready": True, "version": "0.3.0", "sherpa_onnx": "stand-in"})
seen = loud = 0; woke = False
def samples(n):
    data = sys.stdin.buffer.read(4 * n)
    return struct.unpack("<%df" % (len(data) // 4), data)
while True:
    line = sys.stdin.buffer.readline()
    if not line: break
    line = line.decode().strip(); note(line)
    head, _, arg = line.partition(" ")
    if head == "keywords":
        text = sys.stdin.buffer.read(int(arg)).decode()
        say({"keywords": False, "error": "no such token: BAD"} if "BAD" in text else {"keywords": True})
    elif head == "begin":
        seen = loud = 0; woke = False
    elif head == "audio":
        if me.startswith("dies"): sys.exit(3)
        for v in samples(int(arg)):
            seen += 1
            if abs(v) > 0.3: loud += 1
            if loud > 0.7 * 16000 and not woke:
                woke = True; say({"woke": "SEBASTIAN", "at": seen / 16000})
    elif head == "end":
        say({"ended": True})
    elif head == "score":
        say({"score": 0.45 if any(abs(v) > 0.3 for v in samples(int(arg))) else 0})
    elif head == "quit":
        break
"#;

    struct Fake {
        dir: crate::testkit::Scratch,
    }

    impl Fake {
        fn new(name: &str) -> Fake {
            use std::os::unix::fs::PermissionsExt;
            let dir = scratch(name);
            for program in ["quickai-voice", "dies", "old"] {
                let path = dir.join(program);
                std::fs::write(&path, FAKE).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            Fake { dir }
        }

        fn spotter(&self, program: &str) -> Result<Spotter, String> {
            let mut s = Spotter::start(&self.dir.join(program), &self.dir)?;
            s.set_keywords("▁SE B AS T IAN :1.5 @SEBASTIAN\n")?;
            Ok(s)
        }

        fn calls(&self) -> Vec<String> {
            std::fs::read_to_string(self.dir.join("calls"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    fn python() -> bool {
        Command::new("python3")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// Quiet for `before` seconds, loud (a word) for `word`, then quiet for `after`.
    fn said(before: f32, word: f32, after: f32) -> Vec<f32> {
        let n = |s: f32| (s * RATE as f32) as usize;
        let mut out = vec![0.0; n(before)];
        out.extend((0..n(word)).map(|i| 0.5 * (i as f32 * 0.07).sin().signum()));
        out.extend(vec![0.0; n(after)]);
        out
    }

    fn waited(fake: &Fake, program: &str, sound: Vec<f32>, within: Duration) -> (Parts, bool) {
        let woken = Arc::new(AtomicUsize::new(0));
        let w = Arc::clone(&woken);
        let standby = Standby::start(
            Recording::of_samples(sound),
            fake.spotter(program).unwrap(),
            0.25,
            move || {
                w.fetch_add(1, Ordering::SeqCst);
            },
        );
        let deadline = Instant::now() + within;
        while !standby.finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let finished = standby.finished();
        let parts = standby.stop().expect("the thread ends");
        assert_eq!(
            woken.load(Ordering::SeqCst),
            usize::from(finished),
            "the window is woken only when it ends by itself"
        );
        (parts, finished)
    }

    /// C231: a word wakes it, and what is given back is the stretch it was heard in, from just before it began, with
    /// the word's end inside it; the recording goes on, for what is said next.
    #[test]
    fn p3_i80_the_word_wakes_it_with_the_stretch_it_was_heard_in() {
        if !python() {
            return;
        }
        let fake = Fake::new("standby-woke");
        let (parts, finished) = waited(
            &fake,
            "quickai-voice",
            said(1.0, 1.0, 3.0),
            Duration::from_secs(10),
        );
        assert!(finished, "it ended by itself");
        let Outcome::Woke { samples, word_end } = parts.outcome else {
            panic!("it did not wake");
        };
        // the stretch begins in the quiet before the word (the pre-roll), and the word ends inside it
        assert!(
            samples[..RATE as usize / 4].iter().all(|s| *s == 0.0),
            "the quiet before the word is kept"
        );
        // the word ends after it began, inside the stretch. Not after all of the pre-roll: on a slow computer the
        // loudness check hears the word late, and the pre-roll then holds its start (macOS on CI, 2026-12-08).
        let began = samples
            .iter()
            .position(|s| s.abs() > 0.3)
            .expect("the word is in the stretch");
        assert!(
            word_end > began && word_end <= samples.len(),
            "{word_end} of {}, the word began at {began}",
            samples.len()
        );
        let calls = fake.calls();
        assert_eq!(
            calls.iter().filter(|c| c.starts_with("begin")).count(),
            1,
            "{calls:?}"
        );
        assert!(calls.iter().any(|c| c == "begin 0.250"), "{calls:?}");
        // the recording goes on
        wait_until(Duration::from_secs(2), "more sound", || {
            !parts.rec.take().is_empty()
        });
    }

    /// C231: silence never reaches the spotter (it is not even told a stretch began), and waiting that is stopped gives
    /// back a spotter that still works.
    #[test]
    fn silence_never_reaches_the_spotter() {
        if !python() {
            return;
        }
        let fake = Fake::new("standby-quiet");
        let (parts, finished) = waited(
            &fake,
            "quickai-voice",
            vec![0.0; RATE as usize * 3],
            Duration::from_millis(1500),
        );
        assert!(!finished);
        assert!(matches!(parts.outcome, Outcome::Stopped));
        let calls = fake.calls();
        assert!(
            !calls
                .iter()
                .any(|c| c.starts_with("begin") || c.starts_with("audio")),
            "{calls:?}"
        );
        let mut spotter = parts.spotter;
        assert_eq!(spotter.score(&said(0.1, 0.5, 0.1)).unwrap(), 0.45);
        assert_eq!(spotter.score(&[0.0; 1600]).unwrap(), 0.0);
    }

    /// C231: a program that stops while it waits is said (and the microphone given back); one too old for the wake
    /// word says which version it needs; keywords it cannot spot are refused with why.
    #[test]
    fn what_goes_wrong_is_said() {
        if !python() {
            return;
        }
        let fake = Fake::new("standby-wrong");
        let (parts, finished) = waited(&fake, "dies", said(0.5, 1.0, 1.0), Duration::from_secs(10));
        assert!(finished);
        assert!(matches!(parts.outcome, Outcome::Failed(_)));
        let old = Spotter::start(&fake.dir.join("old"), &fake.dir)
            .err()
            .unwrap();
        assert!(old.contains("quickai-voice 0.3.0"), "{old}");
        let mut s = Spotter::start(&fake.dir.join("quickai-voice"), &fake.dir).unwrap();
        let refused = s.set_keywords("BAD :1.5 @X\n").unwrap_err();
        assert!(refused.contains("BAD"), "{refused}");
        assert_eq!(s.keywords, None);
    }

    /// With the real quickai-voice (`QUICKAI_VOICE_BIN`, 0.3.0 or later) and the wake word's model
    /// (`QUICKAI_TEST_WAKE_MODEL`): the model's own recording, given as the microphone, wakes it on "lovely child",
    /// after the first seconds of speech (they are about 6 s into it). Without them, nothing is checked.
    #[test]
    #[ignore = "manual: the real quickai-voice (QUICKAI_VOICE_BIN) and the wake word's model (QUICKAI_TEST_WAKE_MODEL)"]
    fn p3_i81_the_real_spotter_wakes_on_a_real_recording() {
        let (Some(program), Some(dir)) = (
            std::env::var_os("QUICKAI_VOICE_BIN"),
            std::env::var_os("QUICKAI_TEST_WAKE_MODEL"),
        ) else {
            return;
        };
        let dir = PathBuf::from(dir);
        let tokenizer = crate::voice::wake_word::Tokenizer::load(&dir.join("bpe.model")).unwrap();
        let mut spotter = Spotter::start(Path::new(&program), &dir).unwrap();
        spotter
            .set_keywords(&tokenizer.keyword_lines("Lovely child").unwrap())
            .unwrap();
        let recording = super::super::capture::read_wav(&dir.join("test_wavs/1.wav")).unwrap();
        let mut sound = vec![0.0; RATE as usize];
        sound.extend(&recording);
        let woken = Arc::new(AtomicBool::new(false));
        let w = Arc::clone(&woken);
        let threshold = crate::voice::wake_word::threshold(0.5, false);
        let standby = Standby::start(
            Recording::of_samples(sound),
            spotter,
            threshold,
            move || w.store(true, Ordering::SeqCst),
        );
        wait_until(Duration::from_secs(30), "the word", || standby.finished());
        let parts = standby.stop().unwrap();
        let Outcome::Woke { samples, word_end } = parts.outcome else {
            panic!("it did not wake");
        };
        assert!(woken.load(Ordering::SeqCst));
        let end = word_end as f32 / RATE as f32;
        assert!(
            (3.0..9.0).contains(&end),
            "the words end {end} s into the stretch of {} s",
            samples.len() as f32 / RATE as f32
        );
    }
}
