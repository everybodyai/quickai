//! The steps of a run on another computer, each on a thread of its own, saying what they do as they go (WP4.33.7,
//! docs/remote-runs.md sections 3 to 3.2): what the window asks for (start, find again, stop) and what it is told.
//!
//! - **start**: what the computer is, the headless program copied there when it is not, what runs there (another
//!   run is said, and nothing is started unless the person said to override it), the configuration copied and
//!   started in the background, followed until it is ready, and its ports brought here;
//! - **find**: a run that goes on there (started earlier, from this window or another) is found, and its ports are
//!   brought here again;
//! - **stop**: what runs there is stopped;
//! - **facts**, **get**, **delete**, **send_model** (C228): what the computer has for models, a model downloaded there
//!   by that computer (in the background, followed until it ends), a model deleted there, and one of this computer's
//!   copied there without a run.
//!
//! The tunnel that comes back belongs to whoever asked; the run there does not, and goes on until it is stopped.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use quickai_core::decode::ApiDecoder;

use quickai_core::lookup::present::Download;

use crate::events::Event;
use crate::facts::ComputerFacts;
use crate::provision::{EndpointInfo, PortUse};
use crate::run_file::{RunFile, Status};
use crate::runtime::process::ephemeral_port;

use super::alternatives::{self, Found, Issue, Remedy};
use super::probe::Computer;
use super::run::{self, Launch, Started};
use super::{deploy, open_forwards, probe, slug, RemoteSpec, Tunnel, OPEN_TIMEOUT};

/// How often a run that is being prepared there is asked after.
const FOLLOW_EVERY: Duration = Duration::from_secs(2);

/// What a job says, in the order it happens.
pub enum Update {
    /// What is being done now, in a few words (`Copying QuickAI to Studio`).
    Doing(String),
    /// What the run there says of itself, while it is being prepared.
    Status(Box<Status>),
    /// Another run goes on there, and nothing was started: the window asks whether to override it (section 3.2).
    Busy(Option<Box<RunFile>>),
    /// Programs QuickAI did not start listen on ports the configuration needs there, and nothing was started: the
    /// window asks whether to override them (stop them and run ours), stop them, or leave them (section 3.2).
    Occupied(Vec<PortUse>),
    /// The configuration lacks these there, each with another way, and nothing was started: the window asks the
    /// person to accept or reject each (section 6), and starts again with the answers.
    Alternatives(Vec<Issue>),
    /// The words of `quickai-headless up` the person's accepted answers came to, for the window to keep for that computer.
    Remember(Vec<String>),
    /// It runs there, and each thing it started is reached here at `endpoints`, through `tunnel`.
    Running {
        tunnel: Tunnel,
        endpoints: Vec<EndpointInfo>,
        run: Box<RunFile>,
    },
    /// The model files the computer keeps, for the window's list of that computer.
    Models(Vec<crate::models::KeptModel>),
    /// What the computer has for models: its memory, its cards and the devices of its llama.cpp (C228).
    Facts(Box<ComputerFacts>),
    /// A download goes on there, as its run file says: how far each of its files has got.
    Getting(Box<RunFile>),
    /// The download there ended: `done`, `failed` (with why) or `stopped`; its label is what it fetched.
    GetEnded {
        label: String,
        outcome: String,
        message: Option<String>,
    },
    /// A model was deleted there: what was done, as sentences for the log.
    Deleted(Vec<String>),
    /// A model file of this computer was copied there (its file name), without a run.
    Sent(String),
    /// Nothing runs there (what `find` found).
    Nothing,
    /// What ran there has stopped (what `stop` did).
    Stopped,
    /// It could not be done, and why, in a sentence.
    Failed(String),
}

/// Who and where: the programs that connect (ssh and scp, or a test's stand-ins), the computer, and the version of
/// the headless program to run there (this release's).
#[derive(Clone)]
pub struct Job {
    pub ssh: PathBuf,
    pub scp: PathBuf,
    pub spec: RemoteSpec,
    pub version: String,
    /// The Live traffic tab is on: what it needs to see the run's conversations (`None`: the ports come straight
    /// through the tunnel).
    pub traffic: Option<Traffic>,
}

/// What the Live traffic tab is given of a run there: the readers of the APIs it shows, where what they read is sent,
/// and what wakes the window. With it, the port of the run's API comes here through the same proxy as a run here has:
/// the tunnel brings it to a free port of this computer, and the proxy listens on the one the person is shown.
#[derive(Clone)]
pub struct Traffic {
    pub decoders: Vec<ApiDecoder>,
    pub events: Sender<Event>,
    pub wake: Arc<dyn Fn() + Send + Sync>,
}

/// What a start runs: the configuration's name and text (the window's export of what it holds), flags of
/// `quickai-headless up` (what was accepted for that computer before), whether what runs there now is to be stopped first
/// (the person said Override), the person's answers to the other ways proposed (by the issue's id: accepted or not),
/// and the model files this computer has (by name, with their path and size), which can be copied there.
#[derive(Clone, Default)]
pub struct Launching {
    pub name: String,
    pub text: String,
    pub flags: Vec<String>,
    pub override_first: bool,
    pub answers: BTreeMap<String, bool>,
    pub local_models: BTreeMap<String, (PathBuf, u64)>,
}

/// Starts `launching` on the job's computer. `wake` is called after each update; `cancel` ends the following of a
/// run that is being prepared (the run there goes on).
pub fn start(
    job: Job,
    launching: Launching,
    wake: impl Fn() + Send + 'static,
    cancel: Arc<AtomicBool>,
) -> Receiver<Update> {
    spawn(wake, move |say| {
        let computer = reach(&job, say)?;
        let here = run::status(&job.ssh, &job.spec, &computer, &job.version)?;
        if let Some(running) = here.running {
            if running.name() == slug(&launching.name) {
                // it is this one, started earlier: it is followed, not started again
                return follow(&job, &computer, say, &cancel);
            }
            if !launching.override_first {
                say(Update::Busy(Some(Box::new(running))));
                return Ok(());
            }
            say(Update::Doing(format!(
                "Stopping \"{}\" on {}",
                running.name(),
                job.spec.name
            )));
            run::stop(&job.ssh, &job.spec, &computer, &job.version)?;
        }
        say(Update::Doing(format!(
            "Sending \"{}\" to {}",
            launching.name, job.spec.name
        )));
        // a file of this start's own: the same configuration may be sent to two computers at once
        static STARTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let file = std::env::temp_dir().join(format!(
            "quickai-remote-{}-{}-{}-{}.toml",
            std::process::id(),
            STARTS.fetch_add(1, Ordering::Relaxed),
            job.spec.id,
            slug(&launching.name)
        ));
        std::fs::write(&file, &launching.text)
            .map_err(|e| format!("Could not write {}: {e}", file.display()))?;
        let sent = run::send(
            &job.ssh,
            &job.scp,
            &job.spec,
            &computer,
            &Launch {
                configuration: &file,
                name: &launching.name,
                environment: None,
                flags: launching.flags.clone(),
            },
        );
        let _ = std::fs::remove_file(&file);
        let sent = sent?;
        let Some(flags) = resolve(&job, &computer, &launching, &sent, say)? else {
            // the person is asked first
            return Ok(());
        };
        say(Update::Doing(format!(
            "Starting \"{}\" on {}",
            launching.name, job.spec.name
        )));
        let started = run::start_sent(&job.ssh, &job.spec, &computer, &job.version, &sent, &flags);
        match started? {
            Started::Started => follow(&job, &computer, say, &cancel),
            Started::Busy(running) => {
                say(Update::Busy(running));
                Ok(())
            }
        }
    })
}

/// Finds a run that goes on on the job's computer and brings its ports here; `Nothing` when none does (or the
/// headless program of this release is not there, so nothing of it can run).
pub fn find(job: Job, wake: impl Fn() + Send + 'static) -> Receiver<Update> {
    spawn(wake, move |say| {
        let computer = probe::probe(&job.ssh, &job.spec, &job.version)?;
        if computer.headless.is_none() {
            // QuickAI of this release is not there yet: it keeps no model QuickAI knows of
            say(Update::Models(Vec::new()));
            say(Update::Nothing);
            return Ok(());
        }
        let here = run::status(&job.ssh, &job.spec, &computer, &job.version)?;
        say_facts(&job, &computer, say);
        // a download that goes on there is said once: the window follows it (`follow_get`)
        if let Ok(Some(getting)) =
            run::get_status(&job.ssh, &job.spec, &computer, &job.version).map(|s| s.running)
        {
            say(Update::Getting(Box::new(getting)));
        }
        match here.running {
            // its models are said once its ports are here
            Some(_) => follow(&job, &computer, say, &AtomicBool::new(false)),
            None => {
                say_models(&job, &computer, say);
                say(Update::Nothing);
                Ok(())
            }
        }
    })
}

/// Asks the job's computer which model files it keeps (the Refresh of its list), and says them.
pub fn models(job: Job, wake: impl Fn() + Send + 'static) -> Receiver<Update> {
    spawn(wake, move |say| {
        let computer = probe::probe(&job.ssh, &job.spec, &job.version)?;
        if computer.headless.is_none() {
            say(Update::Models(Vec::new()));
            return Ok(());
        }
        let models = run::models(&job.ssh, &job.spec, &computer, &job.version)?;
        say(Update::Models(models));
        say_facts(&job, &computer, say);
        Ok(())
    })
}

/// The model files the computer keeps, said for the window's list; a listing that fails says nothing, and the list
/// stays as it was.
fn say_models(job: &Job, computer: &Computer, say: &dyn Fn(Update)) {
    if let Ok(models) = run::models(&job.ssh, &job.spec, computer, &job.version) {
        say(Update::Models(models));
    }
}

/// What the computer has for models, said for the window's panel; asking that fails says nothing, and the window keeps
/// what it was told before.
fn say_facts(job: &Job, computer: &Computer, say: &dyn Fn(Update)) {
    if let Ok(facts) = run::facts(&job.ssh, &job.spec, computer, &job.version) {
        say(Update::Facts(Box::new(facts)));
    }
}

/// Asks what the job's computer has for models (the ↻ of its foot in the panel): QuickAI is copied there first when it
/// is not, since it is what answers.
pub fn facts(job: Job, wake: impl Fn() + Send + 'static) -> Receiver<Update> {
    spawn(wake, move |say| {
        let computer = reach(&job, say)?;
        let facts = run::facts(&job.ssh, &job.spec, &computer, &job.version)?;
        say(Update::Facts(Box::new(facts)));
        Ok(())
    })
}

/// Has the job's computer download `download` itself, in the background there, over at most `connections` connections
/// a file (0 is its default), and follows it until it ends (then says the models it keeps). `cancel` ends the
/// following, not the download, which goes on there.
pub fn get(
    job: Job,
    download: Download,
    connections: usize,
    wake: impl Fn() + Send + 'static,
    cancel: Arc<AtomicBool>,
) -> Receiver<Update> {
    spawn(wake, move |say| {
        let computer = reach(&job, say)?;
        let what = download
            .primary()
            .map(|w| w.store_as.clone())
            .unwrap_or_default();
        say(Update::Doing(format!(
            "Starting the download of {what} on {}",
            job.spec.name
        )));
        run::get_start(
            &job.ssh,
            &job.scp,
            &job.spec,
            &computer,
            &job.version,
            &download,
            None,
            connections,
        )?;
        follow_download(&job, &computer, say, &cancel)
    })
}

/// Follows the download that goes on on the job's computer (one found by `find`, or started by another window) until it
/// ends. `cancel` ends the following, not the download.
pub fn follow_get(
    job: Job,
    wake: impl Fn() + Send + 'static,
    cancel: Arc<AtomicBool>,
) -> Receiver<Update> {
    spawn(wake, move |say| {
        let computer = probe::probe(&job.ssh, &job.spec, &job.version)?;
        if computer.headless.is_none() {
            return Ok(());
        }
        follow_download(&job, &computer, say, &cancel)
    })
}

/// Stops the download that goes on on the job's computer, then says it stopped and the models it keeps.
pub fn cancel_get(job: Job, wake: impl Fn() + Send + 'static) -> Receiver<Update> {
    spawn(wake, move |say| {
        let computer = probe::probe(&job.ssh, &job.spec, &job.version)?;
        if computer.headless.is_none() {
            return Ok(());
        }
        let label = run::get_status(&job.ssh, &job.spec, &computer, &job.version)
            .ok()
            .and_then(|s| s.running)
            .map(|r| r.configuration)
            .unwrap_or_default();
        run::get_cancel(&job.ssh, &job.spec, &computer, &job.version)?;
        say(Update::GetEnded {
            label,
            outcome: "stopped".into(),
            message: None,
        });
        say_models(&job, &computer, say);
        Ok(())
    })
}

/// Deletes the model file `file` on the job's computer, then says what was done and the models it keeps. One it may
/// not delete (it came with QuickAI there, or its run uses it) fails with what it said.
pub fn delete(job: Job, file: String, wake: impl Fn() + Send + 'static) -> Receiver<Update> {
    spawn(wake, move |say| {
        let computer = probe::probe(&job.ssh, &job.spec, &job.version)?;
        if computer.headless.is_none() {
            return Err(format!(
                "QuickAI is not on {} yet: it keeps no model QuickAI knows of",
                job.spec.name
            ));
        }
        let said = run::delete_model(&job.ssh, &job.spec, &computer, &job.version, &file)?;
        say(Update::Deleted(said));
        say_models(&job, &computer, say);
        Ok(())
    })
}

/// Copies the model file `local` of this computer to the job's computer, where a run finds the files copied for it,
/// without starting anything; then says it and the models it keeps.
pub fn send_model(
    job: Job,
    local: PathBuf,
    file: String,
    wake: impl Fn() + Send + 'static,
) -> Receiver<Update> {
    spawn(wake, move |say| {
        let computer = reach(&job, say)?;
        say(Update::Doing(format!(
            "Copying {file} to {}",
            job.spec.name
        )));
        let (relative, _) = alternatives::copied_model(&computer, &file);
        deploy::copy_big_file(&job.ssh, &job.scp, &job.spec, &computer, &local, &relative)?;
        say(Update::Sent(file));
        say_models(&job, &computer, say);
        Ok(())
    })
}

/// Follows the download there: how far it has got every two seconds while it goes on, then how it ended and the
/// models the computer keeps now. `cancel` ends the following.
fn follow_download(
    job: &Job,
    computer: &Computer,
    say: &dyn Fn(Update),
    cancel: &AtomicBool,
) -> Result<(), String> {
    loop {
        let status = run::get_status(&job.ssh, &job.spec, computer, &job.version)?;
        match status.running {
            Some(getting) => say(Update::Getting(Box::new(getting))),
            None => {
                let (label, outcome, message) = status.last.map_or_else(
                    || (String::new(), "done".to_string(), None),
                    |last| (last.configuration, last.outcome, last.message),
                );
                say(Update::GetEnded {
                    label,
                    outcome,
                    message,
                });
                say_models(job, computer, say);
                return Ok(());
            }
        }
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        std::thread::sleep(FOLLOW_EVERY);
    }
}

/// Stops the programs QuickAI did not start that listen on `ports` of the job's computer.
pub fn free(job: Job, ports: Vec<u16>, wake: impl Fn() + Send + 'static) -> Receiver<Update> {
    spawn(wake, move |say| {
        say(Update::Doing(format!(
            "Stopping what holds those ports on {}",
            job.spec.name
        )));
        let computer = reach(&job, say)?;
        run::free(&job.ssh, &job.spec, &computer, &job.version, &ports)?;
        say(Update::Stopped);
        Ok(())
    })
}

/// Stops what runs on the job's computer.
pub fn stop(job: Job, wake: impl Fn() + Send + 'static) -> Receiver<Update> {
    spawn(wake, move |say| {
        say(Update::Doing(format!(
            "Stopping the run on {}",
            job.spec.name
        )));
        let computer = probe::probe(&job.ssh, &job.spec, &job.version)?;
        if computer.headless.is_some() {
            run::stop(&job.ssh, &job.spec, &computer, &job.version)?;
        }
        say(Update::Stopped);
        // what its cards hold now that the model has gone from them
        if computer.headless.is_some() {
            say_facts(&job, &computer, say);
        }
        Ok(())
    })
}

/// What the configuration `sent` there lacks, and the other way for each (section 6): checked, and the ways the
/// person accepted done (a flag added, a model file copied), until nothing is lacking. The flags to start it with,
/// or `None` when the person is asked first (the issues are said as `Alternatives`). A rejected way ends it with what
/// then.
fn resolve(
    job: &Job,
    computer: &Computer,
    launching: &Launching,
    sent: &run::Sent,
    say: &dyn Fn(Update),
) -> Result<Option<Vec<String>>, String> {
    let mut flags = launching.flags.clone();
    // the configuration is the person's own, made by their window: what it asks is what they asked for
    if !flags.iter().any(|f| f == "--accept-review") {
        flags.push("--accept-review".into());
    }
    let mut remember = Vec::new();
    for _ in 0..4 {
        say(Update::Doing(format!(
            "Checking what {} needs for \"{}\"",
            job.spec.name, launching.name
        )));
        let found = alternatives::check(
            &job.ssh,
            &job.spec,
            computer,
            &job.version,
            &sent.configuration,
            &flags,
            &launching.local_models,
        )?;
        let issues = match found {
            Found::Taken(ports) if launching.override_first => {
                say(Update::Doing(format!(
                    "Stopping what holds the ports of \"{}\" on {}",
                    launching.name, job.spec.name
                )));
                let numbers: Vec<u16> = ports.iter().map(|p| p.port).collect();
                run::free(&job.ssh, &job.spec, computer, &job.version, &numbers)?;
                continue;
            }
            Found::Taken(ports) => {
                say(Update::Occupied(ports));
                return Ok(None);
            }
            Found::Fine => {
                if !remember.is_empty() {
                    say(Update::Remember(remember));
                }
                return Ok(Some(flags));
            }
            Found::Blocked(why) => {
                return Err(format!(
                    "\"{}\" cannot run on {}: {why}",
                    launching.name, job.spec.name
                ))
            }
            Found::Issues(issues) => issues,
        };
        if issues
            .iter()
            .any(|i| !launching.answers.contains_key(&i.id))
        {
            say(Update::Alternatives(issues));
            return Ok(None);
        }
        for issue in issues {
            let remedy = if launching.answers.get(&issue.id) == Some(&true) {
                issue.remedy
            } else {
                match issue.on_reject {
                    // rejected, and it goes on as it is
                    Some(remedy) => remedy,
                    None => return Err(issue.then),
                }
            };
            let added = match remedy {
                Remedy::Flags(added) => added,
                Remedy::CopyModel { local, file } => {
                    say(Update::Doing(format!(
                        "Copying {file} to {}",
                        job.spec.name
                    )));
                    let (relative, whole) = alternatives::copied_model(computer, &file);
                    deploy::copy_big_file(
                        &job.ssh, &job.scp, &job.spec, computer, &local, &relative,
                    )?;
                    vec!["--model-source".into(), format!("{file}={whole}")]
                }
            };
            remember.extend(added.iter().cloned());
            flags.extend(added);
        }
    }
    Err(format!(
        "\"{}\" still lacks something on {} after what was accepted; the log has what it said.",
        launching.name, job.spec.name
    ))
}

/// What the computer is, with the headless program of this release there (copied when it is not).
fn reach(job: &Job, say: &dyn Fn(Update)) -> Result<Computer, String> {
    say(Update::Doing(format!("Connecting to {}", job.spec.name)));
    let mut computer = probe::probe(&job.ssh, &job.spec, &job.version)?;
    if computer.headless.is_none() {
        say(Update::Doing(format!(
            "Copying QuickAI to {} ({})",
            job.spec.name,
            computer.describe()
        )));
        deploy::ensure_program(&job.ssh, &job.scp, &job.spec, &computer, &job.version)?;
        computer.headless = Some(format!("quickai-headless {}", job.version));
    }
    Ok(computer)
}

/// Follows the run there until it is ready (saying what it says as it goes), then brings its ports here. A run
/// that ended before it was ready says why.
fn follow(
    job: &Job,
    computer: &Computer,
    say: &dyn Fn(Update),
    cancel: &AtomicBool,
) -> Result<(), String> {
    loop {
        let status = run::status(&job.ssh, &job.spec, computer, &job.version)?;
        match &status.running {
            Some(running) if running.state == "ready" => {
                let running = running.clone();
                say(Update::Doing(format!(
                    "Bringing the ports of {} here",
                    job.spec.name
                )));
                let tunnel = bring_here(job, &running)?;
                let endpoints = run::local_endpoints(&running, &tunnel);
                say(Update::Running {
                    tunnel,
                    endpoints,
                    run: Box::new(running),
                });
                // what it keeps now: the run may have fetched or been sent its model; and what its cards hold now
                say_models(job, computer, say);
                say_facts(job, computer, say);
                return Ok(());
            }
            Some(_) => say(Update::Status(Box::new(status))),
            None => {
                let why = status
                    .last
                    .and_then(|last| last.message.or(Some(last.outcome)))
                    .unwrap_or_else(|| "it ended before it was ready".into());
                return Err(format!("The run on {} stopped: {why}", job.spec.name));
            }
        }
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        std::thread::sleep(FOLLOW_EVERY);
    }
}

/// Opens the tunnel of `running`. With the Live traffic tab on, the port of its API is brought to a free port here,
/// and the proxy that shows its conversations listens on the port the person is shown, in front of it.
fn bring_here(job: &Job, running: &RunFile) -> Result<Tunnel, String> {
    let mut forwards = run::forwards(running, &job.spec)?;
    let api = running
        .endpoints
        .iter()
        .find(|e| e.role == "api")
        .and_then(|e| run::url_port(&e.url));
    let proxied = job.traffic.as_ref().zip(api).and_then(|(traffic, there)| {
        forwards
            .iter()
            .position(|(_, t)| *t == there)
            .map(|i| (traffic, i))
    });
    let Some((traffic, i)) = proxied else {
        return open_forwards(&job.ssh, &job.spec, &forwards, OPEN_TIMEOUT);
    };
    // the port the person is shown: the one the tunnel would have had, else any free one
    let shown = match forwards[i].0 {
        Some(port) => port,
        None => ephemeral_port().map_err(|e| format!("No free port on this computer: {e}"))?,
    };
    forwards[i].0 = None;
    let mut tunnel = open_forwards(&job.ssh, &job.spec, &forwards, OPEN_TIMEOUT)?;
    let wake = traffic.wake.clone();
    let proxy = crate::proxy::spawn(
        shown,
        tunnel.forwards[i].0,
        traffic.decoders.clone(),
        traffic.events.clone(),
        Arc::new(move || wake()),
    )
    .map_err(|e| {
        format!(
            "Port {shown} of this computer was taken as the run's API was brought here ({e}). Start it again."
        )
    })?;
    tunnel.hold(proxy, i, shown);
    Ok(tunnel)
}

/// Runs `steps` on a thread of its own: what it says goes to the receiver (and wakes the window), and a failure is
/// said last.
fn spawn(
    wake: impl Fn() + Send + 'static,
    steps: impl FnOnce(&dyn Fn(Update)) -> Result<(), String> + Send + 'static,
) -> Receiver<Update> {
    let (tx, rx): (Sender<Update>, Receiver<Update>) = crossbeam_channel::unbounded();
    std::thread::spawn(move || {
        let say = |update: Update| {
            let _ = tx.send(update);
            wake();
        };
        if let Err(why) = steps(&say) {
            say(Update::Failed(why));
        }
    });
    rx
}
