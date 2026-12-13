//! The commands of an unpacked build that run before it counts as installed (`[[acquire.install.then]]`, C238): Strata's
//! command line installs the engine for the card. Each runs with the environment the engine is started with, in the
//! folders it keeps its things in, and says how far along it is in lines of JSON when its document says where; what
//! else it prints is kept for the log, and the last of it is what a failure says.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use quickai_core::acquire::ThenStep;
use quickai_core::doc::engine::ThenProgress;
use serde_json::Value;

use super::{InstallSpec, CANCELLED};
use crate::jobs::JobEvent;
use crate::runtime::process::{without_package_loader_env, Daemon};

/// How many of the last lines a failure quotes.
const TAIL: usize = 12;

/// What one line of the step says, as its document reads it.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Said {
    pub percent: Option<f32>,
    pub message: Option<String>,
    pub error: Option<String>,
}

/// Reads one line: a JSON object is looked into where `progress` says; any other line says nothing.
pub(crate) fn read_line(line: &str, progress: Option<&ThenProgress>) -> Said {
    let (Some(progress), Ok(value)) = (progress, serde_json::from_str::<Value>(line.trim())) else {
        return Said::default();
    };
    if !value.is_object() {
        return Said::default();
    }
    let at = |pointer: &Option<String>| pointer.as_deref().and_then(|p| value.pointer(p));
    let text = |found: Option<&Value>| {
        found
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let fraction = || {
        let done = at(&progress.done).and_then(Value::as_f64)?;
        let total = at(&progress.total)
            .and_then(Value::as_f64)
            .filter(|t| *t > 0.0)?;
        Some((done / total * 100.0) as f32)
    };
    Said {
        percent: at(&progress.percent)
            .and_then(Value::as_f64)
            .map(|p| p as f32)
            .or_else(fraction)
            .map(|p| p.clamp(0.0, 100.0)),
        message: text(at(&progress.message)),
        error: text(at(&progress.error)),
    }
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

/// Runs `step` with the build's executable `binary`: its progress to the bar, what it is doing to the line under it
/// after `title` (`Step 2 of 2 · The engine for this graphics card`), its lines to the log. Fails, with what it said
/// last, when it ends with anything but 0, takes longer than its time, or is cancelled.
pub(super) fn run(
    binary: &Path,
    step: &ThenStep,
    title: &str,
    spec: &InstallSpec,
    send: &dyn Fn(JobEvent<std::path::PathBuf>),
) -> Result<(), String> {
    for dir in &step.mkdir {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not create {dir}: {e}"))?;
    }
    let mut command = Command::new(binary);
    command.args(&step.args);
    without_package_loader_env(&mut command);
    for name in &step.unset {
        command.env_remove(name);
    }
    for (name, value) in &step.env {
        command.env(name, value);
    }
    command.env("PYTHONUNBUFFERED", "1");
    let mut daemon = Daemon::start(command, true)
        .map_err(|e| format!("could not run {} for {}: {e}", binary.display(), step.label))?;
    let (out, err) = daemon.take_output();
    let (tx, rx): (Sender<String>, Receiver<String>) = crossbeam_channel::unbounded();
    pump(out, tx.clone());
    pump(err, tx);

    let began = Instant::now();
    let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut error: Option<String> = None;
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
        if spec.cancel.load(Ordering::SeqCst) {
            daemon.kill();
            let _ = daemon.wait();
            return Err(CANCELLED.to_string());
        }
        if began.elapsed() > step.timeout {
            daemon.kill();
            let _ = daemon.wait();
            let secs = step.timeout.as_secs();
            let within = if secs < 120 {
                format!("{secs} seconds")
            } else {
                format!("{} minutes", secs / 60)
            };
            return Err(format!(
                "{} did not finish within {within}, so the install was stopped",
                step.label
            ));
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => take(line),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                break daemon.wait().map_err(|e| format!("{}: {e}", step.label))?;
            }
        }
        if let Ok(Some(status)) = daemon.try_wait() {
            // what it said last
            std::thread::sleep(Duration::from_millis(50));
            while let Ok(line) = rx.try_recv() {
                take(line);
            }
            break status;
        }
    };
    daemon.sweep();
    if status.success() {
        return Ok(());
    }
    let said = match error {
        Some(error) => error,
        None => tail.iter().cloned().collect::<Vec<_>>().join("\n"),
    };
    Err(format!(
        "{} failed (`{} {}` ended with {status}){}",
        step.label,
        binary.file_name().unwrap_or_default().to_string_lossy(),
        step.args.join(" "),
        if said.is_empty() {
            String::new()
        } else {
            format!(": {said}")
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strata() -> ThenProgress {
        ThenProgress {
            percent: Some("/percent".into()),
            message: Some("/message".into()),
            error: Some("/error/message".into()),
            done: None,
            total: None,
        }
    }

    #[test]
    fn a_line_of_json_says_how_far_along_what_and_what_went_wrong_where_the_document_says() {
        let p = strata();
        assert_eq!(
            read_line(
                r#"{"schema_version":1,"event":"progress","percent":42.5,"done":1,"total":2,"label":"engine"}"#,
                Some(&p)
            ),
            Said {
                percent: Some(42.5),
                ..Said::default()
            }
        );
        assert_eq!(
            read_line(
                r#"{"schema_version":1,"event":"phase","phase":"verify","message":"Checking the signature"}"#,
                Some(&p)
            ),
            Said {
                message: Some("Checking the signature".into()),
                ..Said::default()
            }
        );
        assert_eq!(
            read_line(
                r#"{"schema_version":1,"ok":false,"error":{"code":"refused","message":"the signature does not match"}}"#,
                Some(&p)
            ),
            Said {
                error: Some("the signature does not match".into()),
                ..Said::default()
            }
        );
        // a percent beyond the ends is held to them; anything that is not an object of JSON says nothing
        assert_eq!(
            read_line(r#"{"percent":140}"#, Some(&p)).percent,
            Some(100.0)
        );
        assert_eq!(
            read_line("Downloading the engine", Some(&p)),
            Said::default()
        );
        assert_eq!(read_line("[1, 2]", Some(&p)), Said::default());
        assert_eq!(read_line(r#"{"percent":5}"#, None), Said::default());
    }
}
