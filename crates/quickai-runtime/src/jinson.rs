//! Jinson, EverybodyAI's assistant for the desktop, which QuickAI tells of at the foot of its sidebar (C247): what of
//! it there is for this computer, getting it into the person's Downloads folder once they have asked for it, and
//! starting it.
//!
//! Nothing here runs until the person presses Download: then GitHub is asked for Jinson's releases, and the newest one's
//! file for this computer is fetched and held to the size and the SHA-256 GitHub lists for it. A file without a SHA-256 is
//! not fetched.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use quickai_core::lookup::present::{safe_file_name, Download, Piece};

use crate::downloader::{self, FetchWith};
use crate::jobs::{Job, JobEvent, CANCELLED};
use crate::prims::feed;

pub const SITE: &str = "https://jinson.everybodyai.dev";
pub const DISCLAIMER: &str = "https://jinson.everybodyai.dev/disclaimer";

const RELEASES: &str = "/repos/everybodyai/jinson/releases?per_page=20";

/// Where Jinson is had from.
#[derive(Clone, Debug)]
struct Host {
    /// The root of the API that lists its releases.
    api: String,
    /// Every file of Jinson is under this address; one that is not is not fetched.
    files: String,
}

impl Host {
    fn github() -> Host {
        Host {
            api: feed::GITHUB_API.to_string(),
            files: "https://github.com/everybodyai/jinson/releases/download/".to_string(),
        }
    }
}

/// What there is of Jinson for a computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The system, as the button says it.
    pub system: &'static str,
    /// How the name of its file ends.
    ending: &'static str,
    /// The file is a program that can be started as it is; else it is an archive to unpack.
    pub runs: bool,
}

/// What there is of Jinson for this computer that QuickAI may fetch: nothing where there is no build of it, and nothing
/// in the packages of the Snap and Microsoft stores, which do not fetch and start other applications. There the site is
/// what is offered.
pub fn offer(os: &str, arch: &str, package: &str) -> Option<Offer> {
    if matches!(package, "snap" | "msix") {
        return None;
    }
    let (system, ending, runs) = match (os, arch) {
        ("linux", "x86_64") => ("Linux", "-x86_64.AppImage", true),
        ("windows", "x86_64") => ("Windows", "-windows-x86_64.zip", false),
        ("macos", "aarch64") => ("macOS", "-macos-aarch64.zip", false),
        ("macos", "x86_64") => ("macOS", "-macos-x86_64.zip", false),
        _ => return None,
    };
    Some(Offer {
        system,
        ending,
        runs,
    })
}

/// `offer` for the computer and the package this is.
pub fn offer_here() -> Option<Offer> {
    let exe = std::env::current_exe().unwrap_or_default();
    let env = |key: &str| std::env::var(key).ok();
    let os = std::env::consts::OS;
    let package = crate::report::environment::package(&exe, &env, os);
    offer(os, std::env::consts::ARCH, package)
}

/// The file of a release.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Found {
    version: Vec<u32>,
    name: String,
    url: String,
    size: u64,
    sha256: String,
}

/// `v0.3.3` as numbers; what is not a version of Jinson has none.
fn version(tag: &str) -> Option<Vec<u32>> {
    let numbers: Option<Vec<u32>> = tag
        .strip_prefix('v')?
        .split('.')
        .map(|n| n.parse().ok())
        .collect();
    numbers.filter(|n| n.len() >= 2)
}

/// The file for `offer` of the newest release that has one, by its version and not by its place in the list.
fn newest(releases: &[feed::GhRelease], offer: Offer, files: &str) -> Option<Found> {
    releases
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let asset = r.assets.iter().find(|a| a.name.ends_with(offer.ending))?;
            let sha256 = asset.digest.as_deref()?.strip_prefix("sha256:")?;
            let whole = sha256.len() == 64 && sha256.chars().all(|c| c.is_ascii_hexdigit());
            if !whole || !asset.browser_download_url.starts_with(files) {
                return None;
            }
            Some(Found {
                version: version(&r.tag_name)?,
                name: asset.name.clone(),
                url: asset.browser_download_url.clone(),
                size: asset.size?,
                sha256: sha256.to_ascii_lowercase(),
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

/// The version in the name of a file of Jinson: `jinson-0.3.3-x86_64.AppImage`.
fn version_of_file(path: &Path) -> Option<Vec<u32>> {
    let name = path.file_name()?.to_str()?;
    version(&format!("v{}", name.split('-').nth(1)?))
}

/// `path` is the very file `found`.
fn is_it(path: &Path, found: &Found, cancel: &AtomicBool) -> Result<bool, String> {
    let Ok(is) = std::fs::symlink_metadata(path) else {
        return Ok(false);
    };
    if !is.is_file() || is.len() != found.size {
        return Ok(false);
    }
    Ok(downloader::hash_file(path, &found.name, &|_| {}, cancel)? == found.sha256)
}

/// `name`, then `name-2`, `name-3` and so on: what a file is called when something else has its name.
fn names(name: &str) -> impl Iterator<Item = String> + '_ {
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) => (stem, format!(".{ending}")),
        None => (name, String::new()),
    };
    std::iter::once(name.to_string()).chain((2..).map(move |n| format!("{stem}-{n}{ending}")))
}

/// Fetches the newest Jinson for `offer` into `folder`, on a thread of its own: the job's result is where it is. The person
/// asked. `have` is the one they have; when there is no newer one it is the result, and nothing is fetched.
pub fn spawn_get(
    offer: Offer,
    have: Option<PathBuf>,
    folder: PathBuf,
    wake: impl Fn() + Send + Sync + 'static,
) -> Job<PathBuf> {
    spawn_get_from(Host::github(), offer, have, folder, wake)
}

fn spawn_get_from(
    host: Host,
    offer: Offer,
    have: Option<PathBuf>,
    folder: PathBuf,
    wake: impl Fn() + Send + Sync + 'static,
) -> Job<PathBuf> {
    Job::spawn_cancellable(
        "Jinson".to_string(),
        "Downloading",
        wake,
        move |send, cancel| {
            let got = feed::releases(&format!("{}{RELEASES}", host.api))
                .and_then(|releases| {
                    newest(&releases, offer, &host.files).ok_or_else(|| {
                        format!("there is no file for {} in its releases", offer.system)
                    })
                })
                .and_then(|found| {
                    if let Some(have) = &have {
                        // a release that was taken back leaves an earlier one as GitHub's newest: no step back
                        let later = version_of_file(have).is_some_and(|v| v > found.version);
                        if later || is_it(have, &found, cancel)? {
                            return Ok(have.clone());
                        }
                    }
                    get(&found, &folder, send, cancel)
                });
            send(match got {
                Ok(path) => JobEvent::Done(path),
                Err(why) => JobEvent::Failed(why),
            });
        },
    )
}

/// One download at a time: one that was cancelled may still be waiting for GitHub when the next is asked for, and both
/// would write the same file.
fn turn(cancel: &AtomicBool) -> Result<MutexGuard<'static, ()>, String> {
    static TURN: Mutex<()> = Mutex::new(());
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELLED.to_string());
        }
        match TURN.try_lock() {
            Ok(turn) => return Ok(turn),
            Err(TryLockError::Poisoned(turn)) => return Ok(turn.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// The file `found` in `folder`: the one that is there already when it is the same, else fetched and checked.
fn get(
    found: &Found,
    folder: &Path,
    send: &dyn Fn(JobEvent<PathBuf>),
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let _turn = turn(cancel)?;
    // no file of the person's is written over: the first name nothing has, unless one before it is this very file
    let mut name = String::new();
    for next in names(&safe_file_name(&found.name)) {
        let there = folder.join(&next);
        if std::fs::symlink_metadata(&there).is_err() {
            name = next;
            break;
        }
        if is_it(&there, found, cancel)? {
            make_runnable(&there)?;
            return Ok(there);
        }
    }
    let mut job = downloader::spawn_files_with(
        Download {
            files: vec![Piece {
                kind: None,
                label: "Jinson".to_string(),
                url: found.url.clone(),
                store_as: name,
                name: found.name.clone(),
                size: Some(found.size),
                sha256: Some(found.sha256.clone()),
                place: None,
            }],
            bundle: None,
            source: String::new(),
            mode: None,
        },
        folder.to_path_buf(),
        FetchWith {
            strict_size: true,
            ..Default::default()
        },
        || {},
    );
    let mut said = None;
    let path = loop {
        if cancel.load(Ordering::SeqCst) {
            job.cancel();
        }
        let ended = job.poll();
        if said != Some(job.downloaded) {
            said = Some(job.downloaded);
            send(JobEvent::Progress {
                downloaded: job.downloaded,
                total: Some(found.size),
            });
        }
        match ended {
            Some(Ok(name)) => break folder.join(name),
            Some(Err(why)) => return Err(why),
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    if cancel.load(Ordering::SeqCst) {
        // pressed while its last bytes came: it is not wanted, and nobody would hear that it is there
        let _ = std::fs::remove_file(&path);
        return Err(CANCELLED.to_string());
    }
    make_runnable(&path)?;
    Ok(path)
}

/// An AppImage is started as a program is, which a file that was downloaded may not be.
#[cfg(unix)]
fn make_runnable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if path.extension().is_none_or(|e| e != "AppImage") {
        return Ok(());
    }
    std::fs::metadata(path)
        .and_then(|m| {
            let mut mode = m.permissions();
            mode.set_mode(mode.mode() | 0o755);
            std::fs::set_permissions(path, mode)
        })
        .map_err(|e| format!("{} could not be made a program: {e}", path.display()))
}

#[cfg(not(unix))]
fn make_runnable(_: &Path) -> Result<(), String> {
    Ok(())
}

/// How soon a program that ends with an error is one that did not start.
const STARTS_WITHIN: Duration = Duration::from_secs(15);

/// Why Jinson did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotStarted {
    /// The system would not start the file, and why.
    Refused(String),
    /// It ended with an error soon after its start, as it does on a Linux too old for it.
    Closed,
}

fn did_not_start(ended_well: bool, after: Duration) -> bool {
    !ended_well && after < STARTS_WITHIN
}

/// Starts Jinson, which goes on when QuickAI ends. What the receiver gives, if anything, is why it did not start.
pub fn open(path: &Path, wake: impl Fn() + Send + 'static) -> Receiver<NotStarted> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let mut cmd = Command::new(path);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::runtime::process::without_package_loader_env(&mut cmd);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    match crate::runtime::process::spawn_retrying(&mut cmd) {
        Err(e) => {
            let _ = tx.send(NotStarted::Refused(e.to_string()));
        }
        Ok(mut child) => {
            let started = Instant::now();
            // waited for, so that its end leaves no zombie
            std::thread::spawn(move || {
                let ended = child.wait();
                if ended.is_ok_and(|status| did_not_start(status.success(), started.elapsed())) {
                    let _ = tx.send(NotStarted::Closed);
                    wake();
                }
            });
        }
    }
    rx
}

/// The person's Downloads folder, whatever their system calls it.
pub fn downloads_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|d| d.download_dir().map(Path::to_path_buf))
        .unwrap_or_else(|| crate::paths::home_dir().join("Downloads"))
}

#[cfg(test)]
mod tests;
