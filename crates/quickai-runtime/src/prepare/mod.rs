//! The preparation of a model's files by the engine's own program (`[models.prepare]`, C238 S3c): once QuickAI has
//! downloaded every file of a configuration of the engine's list, Strata's setup reads them and writes what `strata serve`
//! runs (a run config). It is run with the environment the engine is started with, its download addresses pointed at
//! QuickAI's service on this computer (`hub`), so that nothing is fetched behind QuickAI's back; its lines of JSON say
//! how far along it is; the last that names a result is the model the engine then runs.
//!
//! What was prepared is kept in a record of QuickAI's (`<data>/prepared/<engine>/<configuration>.json`): the command it
//! was given and what it named. A preparation counts while the command is the same and its result is there; a value of
//! the engine's fields it is given (the context, the pictures) changes the command, and it runs again before the start.

pub mod hub;

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use quickai_core::models::PrepareCommand;
use serde::{Deserialize, Serialize};

use crate::jobs::JobEvent;
use crate::prims::install::then::read_line;
use crate::runtime::process::{without_package_loader_env, Daemon};

/// How many of the last lines a failure quotes.
const TAIL: usize = 12;

/// What a preparation that finished left: what it was given (`PrepareCommand::given`), what it named, and the
/// SHA-256 of what it named then. Two configurations of one pack (a context of 64K and one of 256K) are prepared into
/// the same run config: the one prepared last changed it, so the other is prepared again before it runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub given: Vec<String>,
    pub result: PathBuf,
    #[serde(default)]
    pub sha256: Option<String>,
}

/// The SHA-256 of a small file, in hex.
fn sha256_of(path: &Path) -> Option<String> {
    use sha2::Digest;
    let bytes = std::fs::read(path).ok()?;
    Some(
        sha2::Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

impl Record {
    /// Whether what it named is there as it was left.
    fn still_there(&self) -> bool {
        self.result.is_file()
            && self
                .sha256
                .as_ref()
                .is_none_or(|sum| sha256_of(&self.result).as_ref() == Some(sum))
    }
}

/// Where the record of the preparation of `configuration` for `engine` is kept.
pub fn record_path(data_dir: &Path, engine: &str, configuration: &str) -> PathBuf {
    data_dir
        .join("prepared")
        .join(engine)
        .join(format!("{configuration}.json"))
}

/// The model the engine runs for `configuration`, when it was prepared with `given` (`PrepareCommand::given`) and what it named is still there.
pub fn prepared(
    data_dir: &Path,
    engine: &str,
    configuration: &str,
    given: &[String],
) -> Option<PathBuf> {
    let text = std::fs::read_to_string(record_path(data_dir, engine, configuration)).ok()?;
    let record: Record = serde_json::from_str(&text).ok()?;
    (record.given == given && record.still_there()).then_some(record.result)
}

/// What the engine runs for `configuration` from an earlier preparation, whatever it was given then and whatever was
/// prepared into it since: for a page that says whether a pack was prepared at all.
pub fn prepared_once(data_dir: &Path, engine: &str, configuration: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(record_path(data_dir, engine, configuration)).ok()?;
    let record: Record = serde_json::from_str(&text).ok()?;
    record.result.is_file().then_some(record.result)
}

fn keep(data_dir: &Path, engine: &str, configuration: &str, record: &Record) -> Result<(), String> {
    let path = record_path(data_dir, engine, configuration);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(record).unwrap_or_default();
    let partial = path.with_extension("json.part");
    std::fs::write(&partial, text)
        .map_err(|e| format!("could not write {}: {e}", partial.display()))?;
    std::fs::rename(&partial, &path).map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// Everything a preparation is run with.
pub struct Run<'a> {
    pub engine: &'a str,
    pub configuration: &'a str,
    pub binary: &'a Path,
    pub command: &'a PrepareCommand,
    /// The engine's own environment (`[launch.spawn] env` filled in for this computer) and the folders it makes.
    pub engine_env: &'a [(String, String)],
    pub mkdir: &'a [String],
    pub data_dir: &'a Path,
    /// The service of files the variables of `hub` point at, already started; `None` when the document names none.
    pub hub: Option<&'a hub::Hub>,
}

fn pump<R: Read + Send + 'static>(pipe: Option<R>, tx: Sender<String>) {
    let Some(pipe) = pipe else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
}

/// The result a line of JSON names at `pointer`, if it names one.
pub(crate) fn result_of(line: &str, pointer: &str) -> Option<PathBuf> {
    let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let text = value.pointer(pointer)?.as_str()?.trim();
    (!text.is_empty()).then(|| PathBuf::from(text))
}

/// Runs the preparation: its progress to the bar, what it is doing to the line under it, its lines to the log; keeps the
/// record and gives the model the engine runs. Fails, with what it said last, when it ends with anything but 0, names no
/// result, takes longer than its time, or is cancelled.
pub fn run(
    run: &Run<'_>,
    send: &dyn Fn(JobEvent<PathBuf>),
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let step = run.command;
    for dir in run.mkdir {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not create {dir}: {e}"))?;
    }
    for (path, text) in &step.write {
        let path = Path::new(path);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        }
        std::fs::write(path, text)
            .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    }
    let mut command = Command::new(run.binary);
    command.args(&step.args);
    without_package_loader_env(&mut command);
    for name in &step.unset {
        command.env_remove(name);
    }
    for (name, value) in run.engine_env {
        if !step.unset.iter().any(|u| u.eq_ignore_ascii_case(name)) {
            command.env(name, value);
        }
    }
    for (name, value) in &step.env {
        command.env(name, value);
    }
    if let Some(hub) = run.hub {
        for (name, site, path) in &step.hub {
            command.env(name, format!("{}{path}", hub.address_for(site)));
        }
    }
    command.env("PYTHONUNBUFFERED", "1");
    let mut daemon = Daemon::start(command, true).map_err(|e| {
        format!(
            "could not run {} for {}: {e}",
            run.binary.display(),
            step.label
        )
    })?;
    let (out, err) = daemon.take_output();
    let (tx, rx): (Sender<String>, Receiver<String>) = crossbeam_channel::unbounded();
    pump(out, tx.clone());
    pump(err, tx);

    let began = Instant::now();
    let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut error: Option<String> = None;
    let mut result: Option<PathBuf> = None;
    let title = &step.label;
    let mut take = |line: String| {
        let said = read_line(&line, step.progress.as_ref());
        if let Some(percent) = said.percent {
            send(JobEvent::Fraction(percent / 100.0));
        }
        if let Some(message) = said.message {
            send(JobEvent::Detail(format!("{title} · {message}")));
        }
        if said.error.is_some() {
            error = said.error;
        }
        if let Some(named) = result_of(&line, &step.result) {
            result = Some(named);
        }
        let shown = line.trim();
        if !shown.is_empty() {
            send(JobEvent::Status(shown.chars().take(400).collect()));
            if tail.len() == TAIL {
                tail.pop_front();
            }
            tail.push_back(shown.to_string());
        }
    };
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            daemon.kill();
            let _ = daemon.wait();
            return Err(crate::jobs::CANCELLED.to_string());
        }
        if began.elapsed() > step.timeout {
            daemon.kill();
            let _ = daemon.wait();
            return Err(format!(
                "{} did not finish within {} minutes, so it was stopped",
                step.label,
                step.timeout.as_secs() / 60
            ));
        }
        if let Some(hub) = run.hub {
            for said in hub.take_said() {
                send(JobEvent::Status(format!("QuickAI: {said}")));
            }
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => take(line),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                break daemon.wait().map_err(|e| format!("{}: {e}", step.label))?;
            }
        }
        if let Ok(Some(status)) = daemon.try_wait() {
            std::thread::sleep(Duration::from_millis(50));
            while let Ok(line) = rx.try_recv() {
                take(line);
            }
            break status;
        }
    };
    daemon.sweep();
    let program = run
        .binary
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    if !status.success() {
        let said = error.unwrap_or_else(|| tail.iter().cloned().collect::<Vec<_>>().join("\n"));
        // what the program says of it comes first: its command is long, and the page of the models shows a few lines
        let command = format!("`{program} {}` ended with {status}", step.args.join(" "));
        return Err(if said.is_empty() {
            format!("{}: {command}", step.label)
        } else {
            format!("{}: {said} ({command})", step.label)
        });
    }
    let Some(result) = result.filter(|r| r.is_file()) else {
        return Err(format!(
            "{} ended without naming what {program} is to run",
            step.label
        ));
    };
    keep(
        run.data_dir,
        run.engine,
        run.configuration,
        &Record {
            given: step.given(),
            sha256: sha256_of(&result),
            result: result.clone(),
        },
    )?;
    Ok(result)
}
