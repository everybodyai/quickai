//! What was said, written down by quickai-whisper (everybodyai/quickai-whisper: whisper.cpp in a program of its own,
//! which the packages carry next to the app, as they carry llama-server), or, with Parakeet and Omnilingual, by
//! quickai-voice `--hear` (everybodyai/quickai-voice, downloaded with the model), or, with TinyASR, by this thread itself
//! (`tiny`, C249), loaded and let go at the same times. The program is started with the speech
//! model as someone begins to talk (`prepare`), so that it loads meanwhile, kept running, so that it is loaded once, and
//! ended when nothing was written down for ten minutes, which gives the memory back (C243); a recording goes to it on its
//! input and its words come back as a line of JSON (the protocol is quickai-whisper's README's; quickai-voice
//! talks the same). A thread of its own talks to it, so the window never waits.
//!
//! Both run on the processor alone. `quickai-whisper-avx2` is taken where the processor has AVX2, FMA, F16C and BMI2 (two
//! to five times as fast), else `quickai-whisper`; `QUICKAI_WHISPER_BIN` names one (tests, development), as
//! `QUICKAI_VOICE_BIN` names quickai-voice. Any other is run only in the version this QuickAI pins (`SPEECH_PROGRAM`,
//! C246): the one next to the app and the one in `~/.quickai/speech/bin` are asked for theirs.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::runtime::process::spawn_bound;

use super::settings::SpeechEngine;
use super::tiny::Tiny;
use super::voices::{SPEECH_PROGRAM, VOICE_PROGRAM};
use super::RATE;

/// What the thread is asked.
enum Ask {
    /// Someone begins to talk: have the model loaded.
    Prepare {
        engine: SpeechEngine,
        model: PathBuf,
    },
    Write(Job),
}

/// What to write down.
struct Job {
    id: u64,
    engine: SpeechEngine,
    model: PathBuf,
    samples: Vec<f32>,
    language: Option<String>,
}

/// What came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Written {
    /// The words (empty when nothing was said), and the language heard.
    Words {
        id: u64,
        text: String,
        language: Option<String>,
    },
    Failed {
        id: u64,
        why: String,
    },
}

/// The thread that writes down; it ends, and the program with it, when this is dropped.
pub struct Transcriber {
    asks: Sender<Ask>,
    written: Receiver<Written>,
}

/// How long the program may take to load a model, and to write down a recording (ten minutes of speech on a slow
/// processor).
const LOADING: Duration = Duration::from_secs(120);
const WRITING: Duration = Duration::from_secs(600);
/// How long the model stays loaded with nothing to write down: Parakeet takes 1 GB of memory, and more after a long recording.
const UNUSED: Duration = Duration::from_secs(600);

impl Transcriber {
    /// `wake` is called when something is written, for the window to look.
    pub fn new(wake: impl Fn() + Send + 'static) -> Transcriber {
        Transcriber::with(wake, None, UNUSED)
    }

    /// `new`, by `program` when one is given (a test's), its model let go after `unused`.
    fn with(
        wake: impl Fn() + Send + 'static,
        program: Option<PathBuf>,
        unused: Duration,
    ) -> Transcriber {
        let (asks, inbox) = std::sync::mpsc::channel::<Ask>();
        let (out, written) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("speech to text".into())
            .spawn(move || {
                let mut running: Option<Loaded> = None;
                loop {
                    // with nothing loaded there is nothing to let go, and nothing to wake for
                    let ask = match &running {
                        Some(_) => inbox.recv_timeout(unused),
                        None => inbox.recv().map_err(RecvTimeoutError::from),
                    };
                    let job = match ask {
                        Ok(Ask::Write(job)) => job,
                        Ok(Ask::Prepare { engine, model }) => {
                            // what goes wrong is said when there is something to write down
                            let _ = run(&mut running, engine, &model, program.as_deref());
                            continue;
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if let Some(mut r) = running.take() {
                                r.end();
                            }
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    let id = job.id;
                    let done = write_down_by(&mut running, job, program.as_deref())
                        .unwrap_or_else(|why| Written::Failed { id, why });
                    if out.send(done).is_err() {
                        break;
                    }
                    wake();
                }
                if let Some(mut r) = running {
                    r.end();
                }
            })
            .expect("a thread for speech to text");
        Transcriber { asks, written }
    }

    /// Someone begins to talk: `model`, which `engine` runs, loads meanwhile, unless it is loaded. This waits for
    /// nothing.
    pub fn prepare(&self, engine: SpeechEngine, model: &Path) {
        let _ = self.asks.send(Ask::Prepare {
            engine,
            model: model.to_path_buf(),
        });
    }

    /// Asks for `samples` (16 kHz mono) to be written down with `model` (the path of its model file), which `engine`
    /// runs; the answer comes with `id`.
    pub fn write(
        &self,
        id: u64,
        engine: SpeechEngine,
        model: &Path,
        samples: Vec<f32>,
        language: Option<String>,
    ) {
        let _ = self.asks.send(Ask::Write(Job {
            id,
            engine,
            model: model.to_path_buf(),
            samples,
            language,
        }));
    }

    /// What was written since the last time.
    pub fn take(&self) -> Vec<Written> {
        self.written.try_iter().collect()
    }
}

/// Writes down each of `recordings` with `model` (which `engine` runs), one after another, on the calling thread, with a
/// program of its own that ends after: learning how a person's wake word is written (C237), and Try it's check of the
/// times it heard the word. Each comes back as the words, or why not; once the program cannot be started, the rest are
/// not tried.
pub fn write_each(
    engine: SpeechEngine,
    model: &Path,
    recordings: &[Vec<f32>],
    language: Option<String>,
) -> Vec<Result<String, String>> {
    write_each_by(None, engine, model, recordings, language)
}

/// `write_each`, by `program` when one is given (a test's), else by the one `engine` is run by.
fn write_each_by(
    program: Option<&Path>,
    engine: SpeechEngine,
    model: &Path,
    recordings: &[Vec<f32>],
    language: Option<String>,
) -> Vec<Result<String, String>> {
    let mut running: Option<Loaded> = None;
    let mut out = Vec::with_capacity(recordings.len());
    let mut failed: Option<String> = None;
    for (id, samples) in recordings.iter().enumerate() {
        if let Some(why) = &failed {
            out.push(Err(why.clone()));
            continue;
        }
        let job = Job {
            id: id as u64,
            engine,
            model: model.to_path_buf(),
            samples: samples.clone(),
            language: language.clone(),
        };
        match write_down_by(&mut running, job, program) {
            Ok(Written::Words { text, .. }) => out.push(Ok(text)),
            Ok(Written::Failed { why, .. }) => out.push(Err(why)),
            Err(why) => {
                if running.is_none() {
                    failed = Some(why.clone());
                }
                out.push(Err(why));
            }
        }
    }
    if let Some(mut r) = running {
        r.end();
    }
    out
}

/// The program that runs `engine`'s models, where it is: quickai-whisper (`program`), or quickai-voice
/// (`voices::program`). TinyASR is run by none.
pub fn program_for(engine: SpeechEngine) -> Option<PathBuf> {
    match engine {
        SpeechEngine::Whisper => program(),
        SpeechEngine::Omnilingual | SpeechEngine::Parakeet | SpeechEngine::Spotter => {
            super::voices::program()
        }
        SpeechEngine::Tiny => None,
    }
}

/// quickai-whisper, where it is: the release this QuickAI runs (`voices::SPEECH_PROGRAM`) and no other, downloaded into
/// `~/.quickai/speech/bin/<version>`, or in the first of `paths::speech_program_dirs` where the program says it is that
/// release; the faster build where the processor can run it. `QUICKAI_WHISPER_BIN` names one that is taken as it is.
pub fn program() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("QUICKAI_WHISPER_BIN") {
        return Some(PathBuf::from(named)).filter(|p| p.is_file());
    }
    program_in(&program_bin(), &crate::paths::speech_program_dirs())
}

/// Where the releases of quickai-whisper are unpacked, each in a folder of its version: `~/.quickai/speech/bin`.
pub fn program_bin() -> PathBuf {
    crate::paths::user_speech_dir().join("bin")
}

fn program_in(bin: &Path, beside: &[PathBuf]) -> Option<PathBuf> {
    let mut names = Vec::new();
    if fast_processor() {
        names.push(format!(
            "quickai-whisper-avx2{}",
            std::env::consts::EXE_SUFFIX
        ));
    }
    names.push(format!("quickai-whisper{}", std::env::consts::EXE_SUFFIX));
    names
        .iter()
        .find_map(|name| SPEECH_PROGRAM.find_in(bin, name))
        .or_else(|| {
            beside
                .iter()
                .flat_map(|dir| names.iter().map(|name| dir.join(name)))
                .find(|path| says_version(path).as_deref() == Some(SPEECH_PROGRAM.version))
        })
}

/// The release a quickai-whisper that lies in no version's folder says it is. It is run to be asked, so what it said, or
/// that it said nothing, is remembered until the file changes.
fn says_version(program: &Path) -> Option<String> {
    use crate::prims::exec_probe::{probe_version, PROBE_TIMEOUT};
    type Said =
        std::collections::HashMap<(PathBuf, u64, Option<std::time::SystemTime>), Option<String>>;
    static SAID: Mutex<Option<Said>> = Mutex::new(None);
    let meta = std::fs::metadata(program).ok().filter(|m| m.is_file())?;
    let file = (program.to_path_buf(), meta.len(), meta.modified().ok());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    said.get_or_insert_with(Said::new)
        .entry(file)
        .or_insert_with(|| {
            let version = r"quickai-whisper (\d+\.\d+\.\d+)";
            probe_version(program, &["--version"], version, PROBE_TIMEOUT)
        })
        .clone()
}

/// The release of quickai-whisper that is here in place of the one this QuickAI runs, if any.
pub fn other_program() -> Option<String> {
    SPEECH_PROGRAM.others_in(&program_bin()).pop().or_else(|| {
        let name = format!("quickai-whisper{}", std::env::consts::EXE_SUFFIX);
        crate::paths::speech_program_dirs()
            .iter()
            .find_map(|dir| says_version(&dir.join(&name)))
            .filter(|v| v != SPEECH_PROGRAM.version)
    })
}

/// The processor runs the avx2 build: AVX2, FMA, F16C and BMI2.
fn fast_processor() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("f16c")
            && std::arch::is_x86_feature_detected!("bmi2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// What writes down, with its model loaded.
enum Loaded {
    Program(Running),
    Tiny(Box<Tiny>),
}

impl Loaded {
    fn end(&mut self) {
        // TinyASR's memory goes with it
        if let Loaded::Program(r) = self {
            r.end();
        }
    }
}

/// The program running with a model: its input, the lines it says, and the last of what it said on its error output.
struct Running {
    child: Child,
    input: ChildStdin,
    lines: Receiver<String>,
    errors: Arc<Mutex<VecDeque<String>>>,
    program: PathBuf,
    model: PathBuf,
}

impl Running {
    fn start(program: &Path, engine: SpeechEngine, model: &Path) -> Result<Running, String> {
        let mut command = Command::new(program);
        if engine != SpeechEngine::Whisper {
            // its tokens are beside the model
            command
                .arg("--hear")
                .arg("--tokens")
                .arg(model.with_file_name("tokens.txt"));
        }
        if engine == SpeechEngine::Parakeet {
            // the model is its encoder; the other two parts are beside it
            command
                .arg("--encoder")
                .arg(model)
                .arg("--decoder")
                .arg(model.with_file_name("decoder.int8.onnx"))
                .arg("--joiner")
                .arg(model.with_file_name("joiner.int8.onnx"));
        } else {
            command.arg("--model").arg(model);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = spawn_bound(command)
            .map_err(|e| format!("{} could not be started: {e}", program.display()))?;
        let (Some(input), Some(output), Some(error)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            return Err("the speech program could not be talked to".into());
        };
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            let mut bytes = Vec::new();
            loop {
                bytes.clear();
                match output.read_until(b'\n', &mut bytes) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                // whisper can cut a character in two (a word it made up, or its last token): what it wrote is still
                // read, with the broken character replaced, and the program is still listened to
                let line = String::from_utf8_lossy(&bytes);
                if tx
                    .send(line.trim_end_matches(['\n', '\r']).to_string())
                    .is_err()
                {
                    break;
                }
            }
        });
        let errors = Arc::new(Mutex::new(VecDeque::new()));
        let kept = Arc::clone(&errors);
        std::thread::spawn(move || {
            let mut text = String::new();
            let mut error = error;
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
        let mut running = Running {
            child,
            input,
            lines,
            errors,
            program: program.to_path_buf(),
            model: model.to_path_buf(),
        };
        let hello = running.line(LOADING)?;
        let said: serde_json::Value = serde_json::from_str(&hello)
            .map_err(|_| format!("the speech program said something else: {hello}"))?;
        if said.get("ready").and_then(serde_json::Value::as_bool) != Some(true) {
            let why = said
                .get("error")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("it did not start");
            running.end();
            return Err(why.to_string());
        }
        Ok(running)
    }

    /// The next line it says, within `wait`; why not, when it does not.
    fn line(&mut self, wait: Duration) -> Result<String, String> {
        match self.lines.recv_timeout(wait) {
            Ok(line) => Ok(line),
            Err(RecvTimeoutError::Timeout) => {
                let _ = self.child.kill();
                Err(format!(
                    "the speech program said nothing in {} s",
                    wait.as_secs()
                ))
            }
            Err(RecvTimeoutError::Disconnected) => {
                let status = self
                    .child
                    .wait()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|e| e.to_string());
                let said = self.errors.lock().map(|l| {
                    l.iter()
                        .rev()
                        .take(3)
                        .rev()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                Err(match said.unwrap_or_default() {
                    s if s.is_empty() => format!("the speech program stopped ({status})"),
                    s => format!("the speech program stopped ({status}): {s}"),
                })
            }
        }
    }

    fn end(&mut self) {
        let _ = self.input.write_all(b"quit\n");
        let _ = self.input.flush();
        // a moment to end by itself, then it is stopped
        for _ in 0..20 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `running` with `model` loaded, by `program` when one is given, else by what `engine` is run by: as it is, or
/// started, or started again for another model or program, or after it stopped.
fn run<'a>(
    running: &'a mut Option<Loaded>,
    engine: SpeechEngine,
    model: &Path,
    program: Option<&Path>,
) -> Result<&'a mut Loaded, String> {
    let program = match (engine, program) {
        (SpeechEngine::Tiny, _) => None,
        (_, Some(p)) => Some(p.to_path_buf()),
        (_, None) => Some(program_for(engine).ok_or_else(|| missing_for(engine))?),
    };
    let current = match (running.as_mut(), &program) {
        (Some(Loaded::Program(r)), Some(program)) => {
            r.model == model && r.program == *program && matches!(r.child.try_wait(), Ok(None))
        }
        (Some(Loaded::Tiny(t)), None) => t.model == model,
        _ => false,
    };
    if !current {
        if let Some(mut old) = running.take() {
            old.end();
        }
        *running = Some(match &program {
            Some(program) => Loaded::Program(Running::start(program, engine, model)?),
            None => Loaded::Tiny(Box::new(Tiny::load(model)?)),
        });
    }
    running
        .as_mut()
        .ok_or_else(|| "the speech program is not running".to_string())
}

/// Writes `job` down, by `program` when one is given, else by what the job's engine is run by.
fn write_down_by(
    running: &mut Option<Loaded>,
    job: Job,
    program: Option<&Path>,
) -> Result<Written, String> {
    // too short to be words (a click of the button): nothing was said, and nothing need be started
    if job.samples.len() < RATE as usize / 4 {
        return Ok(Written::Words {
            id: job.id,
            text: String::new(),
            language: None,
        });
    }
    let r = match run(running, job.engine, &job.model, program)? {
        Loaded::Program(r) => r,
        Loaded::Tiny(t) => {
            let text = t.write(&job.samples, job.language.as_deref())?;
            return Ok(Written::Words {
                id: job.id,
                text: clean(&text),
                language: job.language,
            });
        }
    };
    // whisper is told only a language it knows: another it tells by itself (Omnilingual and Parakeet, told any, tell it anyway)
    let language = job
        .language
        .as_deref()
        .filter(|l| !l.is_empty())
        .filter(|l| job.engine != SpeechEngine::Whisper || super::languages::whisper_hears(l))
        .unwrap_or("auto");
    let mut request =
        format!("transcribe {} {} {language}\n", job.id, job.samples.len()).into_bytes();
    request.reserve(job.samples.len() * 4);
    for s in &job.samples {
        request.extend_from_slice(&s.to_le_bytes());
    }
    if let Err(e) = r.input.write_all(&request).and_then(|()| r.input.flush()) {
        let why = r
            .line(Duration::from_millis(200))
            .err()
            .unwrap_or_else(|| e.to_string());
        *running = None;
        return Err(why);
    }
    let answer = match r.line(WRITING) {
        Ok(line) => line,
        Err(why) => {
            *running = None;
            return Err(why);
        }
    };
    let said: serde_json::Value = serde_json::from_str(&answer)
        .map_err(|_| format!("the speech program said something else: {answer}"))?;
    if let Some(why) = said.get("error").and_then(serde_json::Value::as_str) {
        return Err(why.to_string());
    }
    let text = said
        .get("text")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let language = said
        .get("language")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    Ok(Written::Words {
        id: job.id,
        text: clean(text),
        language,
    })
}

/// Why speech to text with `engine`'s models cannot work here: its program is not there, in the release this QuickAI runs.
pub fn missing_for(engine: SpeechEngine) -> String {
    let (what, program) = match engine {
        SpeechEngine::Whisper => ("speech program", &SPEECH_PROGRAM),
        _ => ("voice program", &VOICE_PROGRAM),
    };
    format!(
        "QuickAI's {what} ({} {}) is not on this computer. Settings › Voice downloads it.",
        program.name, program.version
    )
}

/// What whisper wrote, without what it writes for sounds that are not words (`[BLANK_AUDIO]`, `(music)`) and the words
/// it is known to make up from silence.
pub fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            _ => out.push(c),
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let bare = out
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    const MADE_UP: [&str; 7] = [
        "thank you",
        "thanks for watching",
        "thank you for watching",
        "you",
        "bye",
        "subtitles by the amara.org community",
        "please subscribe",
    ];
    if bare.is_empty() || MADE_UP.contains(&bare.as_str()) {
        return String::new();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the pinned quickai-whisper is run: beside the app or put in ~/.quickai/speech/bin by hand, one that says it
    /// is another release, or says nothing, is not; one downloaded into its version's folder is.
    #[cfg(unix)]
    #[test]
    fn only_the_pinned_quickai_whisper_is_run() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testkit::scratch("whisper-strict");
        let (beside, bin) = (dir.join("app"), dir.join("bin"));
        std::fs::create_dir_all(&beside).unwrap();
        let program = |path: &Path, says: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("#!/bin/sh\necho '{says}'\n")).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let found = || program_in(&bin, std::slice::from_ref(&beside));
        let here = beside.join("quickai-whisper");
        assert_eq!(found(), None);
        program(&here, "quickai-whisper 0.1.0 (whisper.cpp 1.8.3)");
        assert_eq!(found(), None, "an older one");
        program(&here, "hello, I am something else");
        assert_eq!(found(), None, "one that does not say");
        let pinned = SPEECH_PROGRAM.version;
        program(
            &here,
            &format!("quickai-whisper {pinned} (whisper.cpp 1.8.3)"),
        );
        assert_eq!(found(), Some(here));
        let came = bin.join(pinned).join("inner/quickai-whisper");
        program(&came, "not asked");
        assert_eq!(found(), Some(came));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sounds_and_made_up_words_are_not_what_was_said() {
        assert_eq!(clean(" [BLANK_AUDIO]"), "");
        assert_eq!(
            clean(" (music playing) Hello there. [laughs]"),
            "Hello there."
        );
        assert_eq!(clean(" Thank you."), "");
        assert_eq!(
            clean(" Thank you for the recipe."),
            "Thank you for the recipe."
        );
        assert_eq!(clean("  What can I   cook?  "), "What can I cook?");
    }

    /// C237: each recording is written down in turn by one program, which ends after; one too short to be words is ""
    /// without the program; a program that cannot be started is tried once, and each recording says why.
    #[cfg(unix)]
    #[test]
    fn each_recording_is_written_down_in_turn() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testkit::scratch("write-each");
        let program = dir.join("fake-whisper");
        // ready, then each request answered with its id and how many samples it was sent; started once
        std::fs::write(
            &program,
            "#!/usr/bin/env python3\nimport json, os, sys\n\
             with open(os.path.join(os.path.dirname(__file__), 'started'), 'a') as f: f.write('x')\n\
             print(json.dumps({'ready': True}), flush=True)\n\
             while True:\n    line = sys.stdin.buffer.readline().decode().split()\n\
             \x20   if not line or line[0] != 'transcribe': break\n\
             \x20   n = int(line[2]); sys.stdin.buffer.read(4 * n)\n\
             \x20   print(json.dumps({'id': int(line[1]), 'text': f'heard {n}'}), flush=True)\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let recordings = vec![vec![0.1; 8000], vec![0.1; 100], vec![0.2; 12000]];
        let written = write_each_by(
            Some(&program),
            SpeechEngine::Whisper,
            Path::new("/nowhere/model.bin"),
            &recordings,
            Some("en".into()),
        );
        assert_eq!(
            written,
            vec![
                Ok("heard 8000".to_string()),
                Ok(String::new()),
                Ok("heard 12000".to_string())
            ]
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("started")).unwrap(),
            "x",
            "one program for all of them"
        );
        let none = dir.join("not-here");
        let written = write_each_by(
            Some(&none),
            SpeechEngine::Whisper,
            Path::new("/nowhere/model.bin"),
            &[vec![0.1; 8000], vec![0.1; 8000]],
            None,
        );
        assert_eq!(written.len(), 2);
        assert!(written.iter().all(|w| w
            .as_ref()
            .is_err_and(|why| why.contains("could not be started"))));
    }

    /// A line with a character cut in two (whisper's made-up words do that) is read with the character replaced, and
    /// the program is still listened to.
    #[cfg(unix)]
    #[test]
    fn a_character_cut_in_two_is_read_and_the_program_still_listened_to() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("quickai-cut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("fake-whisper");
        // ready, then each request answered with words whose last character lacks its last byte (of U+0D02)
        std::fs::write(
            &program,
            "#!/bin/sh\necho '{\"ready\":true}'\nwhile read -r line; do printf \
             '{\"id\":1,\"text\":\"ok \\340\\264\",\"language\":\"ml\",\"ms\":1}\\n'; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut r = Running::start(
            &program,
            SpeechEngine::Whisper,
            Path::new("/nowhere/model.bin"),
        )
        .unwrap();
        for _ in 0..2 {
            r.input.write_all(b"transcribe 1 0 ml\n").unwrap();
            r.input.flush().unwrap();
            let line = r.line(Duration::from_secs(10)).unwrap();
            let said: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(said["text"], "ok \u{FFFD}", "{line}");
        }
        r.end();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// C243: the model loads as someone begins to talk, with nothing written down yet; what they say is written by that
    /// same program; it is let go when nothing was written down for a while, and loaded again for the next.
    #[cfg(unix)]
    #[test]
    fn p3_i97_the_model_loads_as_someone_begins_to_talk_and_is_let_go_unused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testkit::scratch("prepare");
        let program = dir.join("fake-whisper");
        std::fs::write(
            &program,
            "#!/bin/sh\nd=$(dirname \"$0\")\nprintf s >> \"$d/log\"\necho '{\"ready\":true}'\n\
             while read -r what id n language; do\n  [ \"$what\" = quit ] && { printf q >> \"$d/log\"; exit; }\n\
             \x20 head -c $((n * 4)) > /dev/null\n  printf w >> \"$d/log\"\n\
             \x20 echo \"{\\\"id\\\":$id,\\\"text\\\":\\\"heard $n\\\"}\"\ndone\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        // s: started, w: wrote something down, q: told to end
        let comes_to = |wanted: &str| {
            let until = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
                if log == wanted {
                    return;
                }
                assert!(
                    wanted.starts_with(&log) && std::time::Instant::now() < until,
                    "{log}, not {wanted}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let model = Path::new("/nowhere/model.bin");
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = move || {
            let _ = tx.send(());
        };
        let t = Transcriber::with(wake, Some(program), Duration::from_secs(2));
        t.prepare(SpeechEngine::Whisper, model);
        comes_to("s");
        t.prepare(SpeechEngine::Whisper, model);
        for (id, log) in [(1, "sw"), (2, "swqsw")] {
            t.write(id, SpeechEngine::Whisper, model, vec![0.1; 8000], None);
            rx.recv_timeout(Duration::from_secs(20)).unwrap();
            assert_eq!(
                t.take(),
                [Written::Words {
                    id,
                    text: "heard 8000".into(),
                    language: None
                }]
            );
            comes_to(log);
            comes_to(&format!("{log}q"));
        }
        // nothing is said of a model that does not load until there is something to write down
        let t = Transcriber::with(|| {}, Some(dir.join("not-here")), UNUSED);
        t.prepare(SpeechEngine::Whisper, model);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(t.take(), []);
    }

    /// A program that is not there is said, and nothing is started for a click of the button.
    #[test]
    fn a_missing_program_is_said_and_a_click_needs_none() {
        let (tx, rx) = std::sync::mpsc::channel();
        let t = Transcriber::new(move || {
            let _ = tx.send(());
        });
        t.write(
            1,
            SpeechEngine::Whisper,
            Path::new("/nowhere/model.bin"),
            vec![0.0; 100],
            None,
        );
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(
            t.take(),
            [Written::Words {
                id: 1,
                text: String::new(),
                language: None
            }]
        );
        let mut gone: Option<Loaded> = None;
        let job = Job {
            id: 2,
            engine: SpeechEngine::Whisper,
            model: PathBuf::from("/nowhere/model.bin"),
            samples: vec![0.0; 16_000],
            language: None,
        };
        // QUICKAI_WHISPER_BIN naming a file that is not there is no program
        if std::env::var_os("QUICKAI_WHISPER_BIN").is_none() && program().is_none() {
            assert!(write_down_by(&mut gone, job, None)
                .unwrap_err()
                .contains("quickai-whisper"));
        }
    }

    /// With quickai-voice (where `voices::program` finds it, as `QUICKAI_VOICE_BIN`), the Omnilingual model
    /// (`QUICKAI_TEST_OMNILINGUAL_MODEL`, its model.int8.onnx with tokens.txt beside it) and a recording of a sentence
    /// (`QUICKAI_TEST_OMNILINGUAL_WAV`, 16 kHz mono: the model's own `test_wavs/en.wav` made so), what it says is
    /// written down, without capitals or punctuation, and the language asked for is said back. Left out when they are
    /// not there. (Not whisper.cpp's sample: the old recording comes out empty from this model past its first words.)
    #[test]
    fn a_recording_is_written_down_by_omnilingual() {
        let (Some(model), Some(wav)) = (
            std::env::var_os("QUICKAI_TEST_OMNILINGUAL_MODEL"),
            std::env::var_os("QUICKAI_TEST_OMNILINGUAL_WAV"),
        ) else {
            return;
        };
        if program_for(SpeechEngine::Omnilingual).is_none() {
            return;
        }
        let bytes = std::fs::read(wav).unwrap();
        let samples: Vec<f32> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c) as f32 / 32768.0)
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = Transcriber::new(move || {
            let _ = tx.send(());
        });
        t.write(
            1,
            SpeechEngine::Omnilingual,
            Path::new(&model),
            samples,
            Some("en".into()),
        );
        rx.recv_timeout(Duration::from_secs(120)).unwrap();
        match &t.take()[..] {
            [Written::Words {
                id: 1,
                text,
                language,
            }] => {
                assert!(
                    text.contains("ask not what your country can do for you"),
                    "{text}"
                );
                assert_eq!(language.as_deref(), Some("en"));
            }
            other => panic!("{other:?}"),
        }
    }

    /// With quickai-voice 0.6.0 or later (as `QUICKAI_VOICE_BIN`), Parakeet's encoder (`QUICKAI_TEST_PARAKEET_MODEL`, the
    /// other files beside it) and the recording of the test above, what it says is written down, with capitals and
    /// punctuation; a second of silence is no words. Left out when they are not there.
    #[test]
    fn a_recording_is_written_down_by_parakeet() {
        let (Some(model), Some(wav)) = (
            std::env::var_os("QUICKAI_TEST_PARAKEET_MODEL"),
            std::env::var_os("QUICKAI_TEST_OMNILINGUAL_WAV"),
        ) else {
            return;
        };
        if program_for(SpeechEngine::Parakeet).is_none() {
            return;
        }
        let bytes = std::fs::read(wav).unwrap();
        let samples: Vec<f32> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c) as f32 / 32768.0)
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = Transcriber::new(move || {
            let _ = tx.send(());
        });
        let model = Path::new(&model);
        t.write(1, SpeechEngine::Parakeet, model, samples, None);
        rx.recv_timeout(Duration::from_secs(120)).unwrap();
        match &t.take()[..] {
            [Written::Words { id: 1, text, .. }] => {
                assert!(
                    text.to_lowercase()
                        .contains("ask not what your country can do for you"),
                    "{text}"
                );
                assert!(text.starts_with(char::is_uppercase), "{text}");
                assert!(text.ends_with(['.', '!', '?']), "{text}");
            }
            other => panic!("{other:?}"),
        }
        t.write(2, SpeechEngine::Parakeet, model, vec![0.0; 16000], None);
        rx.recv_timeout(Duration::from_secs(120)).unwrap();
        match &t.take()[..] {
            [Written::Words { id: 2, text, .. }] => assert_eq!(text, ""),
            other => panic!("{other:?}"),
        }
    }

    /// TinyASR (C249), run by QuickAI itself: with its pack for English (`QUICKAI_TEST_TINY_MODEL`, en-ru-uk.tzf.gz, the voice
    /// detector beside it) and the recording of the tests above, what it says is written down, with capitals and
    /// punctuation; a second of silence is no words; a language the pack does not have, or none, is an answer that says so,
    /// and the next recording is still written down. Left out when they are not there.
    #[test]
    fn a_recording_is_written_down_by_tinyasr() {
        let (Some(model), Some(wav)) = (
            std::env::var_os("QUICKAI_TEST_TINY_MODEL"),
            std::env::var_os("QUICKAI_TEST_OMNILINGUAL_WAV"),
        ) else {
            return;
        };
        let bytes = std::fs::read(wav).unwrap();
        let samples: Vec<f32> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c) as f32 / 32768.0)
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = Transcriber::new(move || {
            let _ = tx.send(());
        });
        let model = Path::new(&model);
        t.prepare(SpeechEngine::Tiny, model);
        let said = |samples: Vec<f32>, language: Option<&str>| {
            t.write(
                7,
                SpeechEngine::Tiny,
                model,
                samples,
                language.map(str::to_string),
            );
            rx.recv_timeout(Duration::from_secs(120)).unwrap();
            match t.take().pop() {
                Some(Written::Words {
                    id: 7,
                    text,
                    language,
                }) => Ok((text, language)),
                Some(Written::Failed { id: 7, why }) => Err(why),
                other => panic!("{other:?}"),
            }
        };
        for _ in 0..2 {
            let (text, language) = said(samples.clone(), Some("en")).unwrap();
            assert!(
                text.to_lowercase()
                    .contains("ask not what your country can do for you"),
                "{text}"
            );
            assert!(text.starts_with(char::is_uppercase), "{text}");
            assert!(text.ends_with(['.', '!', '?']), "{text}");
            assert_eq!(language.as_deref(), Some("en"));
            assert_eq!(said(vec![0.0; 16_000], Some("en")).unwrap().0, "");
            assert!(said(samples.clone(), None)
                .unwrap_err()
                .contains("Settings"));
            assert!(said(samples.clone(), Some("ml")).is_err());
        }
    }

    /// A pack that is not there, or broken, is an answer with why, as a program that does not start is; the thread goes on.
    #[test]
    fn a_missing_pack_is_said_and_ends_nothing() {
        let (tx, rx) = std::sync::mpsc::channel();
        let t = Transcriber::new(move || {
            let _ = tx.send(());
        });
        let model = Path::new("/nowhere/ta-te-kn-ml.tzf.gz");
        t.prepare(SpeechEngine::Tiny, model);
        for id in 1..3 {
            t.write(
                id,
                SpeechEngine::Tiny,
                model,
                vec![0.1; 16_000],
                Some("ml".into()),
            );
            rx.recv_timeout(Duration::from_secs(20)).unwrap();
            match &t.take()[..] {
                [Written::Failed { id: said, why }] => {
                    assert_eq!(*said, id);
                    assert!(why.contains("ta-te-kn-ml.tzf.gz"), "{why}");
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(program_for(SpeechEngine::Tiny).is_none());
    }

    /// With the program, the model and the recording of whisper.cpp's own sample (the program where `program` finds it,
    /// `QUICKAI_TEST_WHISPER_MODEL`, `QUICKAI_TEST_WHISPER_WAV`), what it says is written down, and the program stays
    /// running for the next one. Left out when they are not there.
    #[test]
    fn a_recording_is_written_down_by_the_program() {
        let (Some(model), Some(wav)) = (
            std::env::var_os("QUICKAI_TEST_WHISPER_MODEL"),
            std::env::var_os("QUICKAI_TEST_WHISPER_WAV"),
        ) else {
            return;
        };
        if program().is_none() {
            return;
        }
        let bytes = std::fs::read(wav).unwrap();
        let samples: Vec<f32> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c) as f32 / 32768.0)
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = Transcriber::new(move || {
            let _ = tx.send(());
        });
        t.write(
            1,
            SpeechEngine::Whisper,
            Path::new(&model),
            samples.clone(),
            None,
        );
        t.write(
            2,
            SpeechEngine::Whisper,
            Path::new(&model),
            samples[..16_000 * 3].to_vec(),
            Some("en".into()),
        );
        let mut all = Vec::new();
        while all.len() < 2 {
            rx.recv_timeout(Duration::from_secs(120)).unwrap();
            all.extend(t.take());
        }
        match &all[..] {
            [Written::Words {
                id: 1,
                text,
                language,
            }, Written::Words {
                id: 2, text: short, ..
            }] => {
                assert!(
                    text.contains("ask not what your country can do for you"),
                    "{text}"
                );
                assert_eq!(language.as_deref(), Some("en"));
                assert!(short.contains("fellow Americans"), "{short}");
            }
            other => panic!("{other:?}"),
        }
    }
}
