//! Background jobs: a download, a local import, a runtime install (and, later, a model pull). One
//! worker thread reports to the UI over a channel that is drained once per frame, the same
//! thread-plus-channel shape as `ServerManager`. The UI holds a `Job<T>`; the worker gets a `send`
//! function.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;

use crate::hardware::format_bytes;

/// What a worker tells the UI while it runs. `T` is what a successful job produces: the file name
/// of a download, the binary of an install.
pub enum JobEvent<T> {
    Progress {
        downloaded: u64,
        total: Option<u64>,
    },
    /// How far along it is, from 0 to 1, when bytes are not what the work is counted in (a model
    /// pull adds up layers the engine announces as it goes).
    Fraction(f32),
    /// A line about what the job is doing now (`Unpacking ollama-linux-amd64.tar.zst`, or an
    /// engine's own words while it pulls a model), for the log.
    Status(String),
    /// What it is doing right now, in more words than the progress line has (the step, the file,
    /// how fast): each one replaces the one before, and none is kept in the log.
    Detail(String),
    Done(T),
    Failed(String),
}

/// How far along `downloaded` of `total` is, from 0 to 1: more than the total announced is all of
/// it, and a total that is not there, or is 0, says nothing about how far along it is.
pub fn fraction_of(downloaded: u64, total: Option<u64>) -> Option<f32> {
    total
        .filter(|t| *t > 0)
        .map(|total| (downloaded as f64 / total as f64).min(1.0) as f32)
}

/// What was in at the last few moments, for how long the rest will take.
#[derive(Default)]
struct Pace {
    marks: VecDeque<(Instant, u64)>,
}

impl Pace {
    /// How far back the speed is taken over, so that it neither jumps about nor lags behind.
    const OVER: Duration = Duration::from_secs(10);
    /// How long bytes must have come before a time is said, and how long after the last of them one still is.
    const SURE: Duration = Duration::from_secs(3);
    const APART: Duration = Duration::from_millis(500);

    fn at(&mut self, now: Instant, bytes: u64) {
        if let Some((last, had)) = self.marks.back().copied() {
            if bytes < had {
                // begun again (a server that does not give the rest of a file)
                self.marks.clear();
            } else if now.duration_since(last) < Self::APART {
                return;
            }
        }
        self.marks.push_back((now, bytes));
        while self.marks.len() > 2 && now.duration_since(self.marks[0].0) > Self::OVER {
            self.marks.pop_front();
        }
    }

    /// How long `rest` more bytes take at the speed of the last moments; `None` at first, and while nothing comes.
    fn left(&self, now: Instant, rest: u64) -> Option<Duration> {
        let ((from, had), (to, have)) = (*self.marks.front()?, *self.marks.back()?);
        let over = to.duration_since(from);
        if over < Self::SURE || now.duration_since(to) > Self::SURE || have <= had {
            return None;
        }
        let a_second = (have - had) as f64 / over.as_secs_f64();
        Duration::try_from_secs_f64(rest as f64 / a_second).ok()
    }
}

/// A running job as the UI holds it: the receiving end of the channel plus what the progress line
/// needs.
pub struct Job<T> {
    rx: Receiver<JobEvent<T>>,
    pub label: String,
    /// "Downloading", "Importing" or "Installing": the verb of the progress line, so a local file
    /// copy does not claim to be a network download.
    pub verb: &'static str,
    pub downloaded: u64,
    pub total: Option<u64>,
    pace: Pace,
    /// Set instead of the two above by a job that reports a fraction.
    fraction_only: Option<f32>,
    /// What the job has said since the interface last asked (`take_statuses`).
    statuses: Vec<String>,
    /// The last thing it said about what it is doing right now (`JobEvent::Detail`).
    detail: Option<String>,
    /// Set by `cancel`: a worker that was given it (`spawn_cancellable`) stops at its next look.
    cancel: Arc<AtomicBool>,
}

/// What a job that was cancelled ends with.
pub const CANCELLED: &str = "cancelled";

impl<T: Send + 'static> Job<T> {
    /// Runs `work` on a new thread and returns at once. Every event `work` passes to its `send`
    /// reaches the UI, and `wake` is called after each so the UI repaints promptly.
    pub fn spawn(
        label: String,
        verb: &'static str,
        wake: impl Fn() + Send + Sync + 'static,
        work: impl FnOnce(&dyn Fn(JobEvent<T>)) + Send + 'static,
    ) -> Self {
        Self::spawn_cancellable(label, verb, wake, move |send, _| work(send))
    }

    /// `spawn`, for a worker that looks at the flag `cancel` sets (between the chunks of a download) and ends
    /// with `CANCELLED` when it is set.
    pub fn spawn_cancellable(
        label: String,
        verb: &'static str,
        wake: impl Fn() + Send + Sync + 'static,
        work: impl FnOnce(&dyn Fn(JobEvent<T>), &AtomicBool) + Send + 'static,
    ) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        std::thread::spawn(move || {
            let send = |event: JobEvent<T>| {
                let _ = tx.send(event);
                wake();
            };
            work(&send, &flag);
        });
        Self {
            rx,
            label,
            verb,
            downloaded: 0,
            total: None,
            pace: Pace::default(),
            fraction_only: None,
            statuses: Vec::new(),
            detail: None,
            cancel,
        }
    }
}

impl<T> Job<T> {
    /// Drains the channel once: updates the progress counters and returns the outcome when the job
    /// has finished, `None` while it is still running. Call once per frame.
    pub fn poll(&mut self) -> Option<Result<T, String>> {
        let mut outcome = None;
        while let Ok(event) = self.rx.try_recv() {
            match event {
                JobEvent::Progress { downloaded, total } => {
                    self.pace.at(Instant::now(), downloaded);
                    self.downloaded = downloaded;
                    self.total = total;
                }
                JobEvent::Fraction(f) => self.fraction_only = Some(f.clamp(0.0, 1.0)),
                JobEvent::Status(line) => self.statuses.push(line),
                JobEvent::Detail(text) => self.detail = Some(text),
                JobEvent::Done(value) => outcome = Some(Ok(value)),
                JobEvent::Failed(message) => outcome = Some(Err(message)),
            }
        }
        outcome
    }

    /// Asks the worker to stop. One that was not made with `spawn_cancellable` does not look.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// The lines the job has said since the last call, oldest first: for the log pane.
    pub fn take_statuses(&mut self) -> Vec<String> {
        std::mem::take(&mut self.statuses)
    }

    /// What the job is doing right now, if it has said: shown under the progress line.
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// The progress line: "Downloading model.gguf: 1.2 GB / 4.0 GB", or without the total when the
    /// server did not announce one.
    pub fn progress_line(&self) -> String {
        if let Some(fraction) = self.fraction_only {
            return format!(
                "{} {}: {}%",
                self.verb,
                self.label,
                (fraction * 100.0).floor() as u32
            );
        }
        match self.total.filter(|t| *t > 0) {
            Some(total) => format!(
                "{} {}: {} / {}",
                self.verb,
                self.label,
                format_bytes(self.downloaded),
                format_bytes(total)
            ),
            None => format!(
                "{} {}: {}",
                self.verb,
                self.label,
                format_bytes(self.downloaded)
            ),
        }
    }

    /// How far along it is, for a progress bar; `None` when the total is not known.
    pub fn fraction(&self) -> Option<f32> {
        if self.fraction_only.is_some() {
            return self.fraction_only;
        }
        fraction_of(self.downloaded, self.total)
    }

    /// How long the rest takes at the speed of the last moments; `None` when that cannot be said (yet).
    pub fn left(&self) -> Option<Duration> {
        let rest = self.total?.checked_sub(self.downloaded)?;
        self.pace.left(Instant::now(), rest)
    }

    /// Blocks until the job finishes or `timeout` passes. For tests, which have no frame loop.
    #[cfg(test)]
    pub fn wait(&mut self, timeout: Duration) -> Option<Result<T, String>> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(outcome) = self.poll() {
                return Some(outcome);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn progress_then_done_is_reported_in_order_and_wakes_the_ui() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = wakes.clone();
        let mut job = Job::spawn(
            "model.gguf".into(),
            "Downloading",
            move || {
                counted.fetch_add(1, Ordering::SeqCst);
            },
            |send| {
                send(JobEvent::Progress {
                    downloaded: 10,
                    total: Some(100),
                });
                send(JobEvent::Done("model.gguf".to_string()));
            },
        );
        let outcome = job.wait(Duration::from_secs(5)).expect("the job finishes");
        assert_eq!(outcome.unwrap(), "model.gguf");
        assert_eq!((job.downloaded, job.total), (10, Some(100)));
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failure_carries_its_message() {
        let mut job: Job<()> = Job::spawn(
            "x".into(),
            "Installing",
            || {},
            |send| {
                send(JobEvent::Failed("disk full".to_string()));
            },
        );
        let outcome = job.wait(Duration::from_secs(5)).expect("the job finishes");
        assert_eq!(outcome.unwrap_err(), "disk full");
    }

    #[test]
    fn poll_is_none_while_the_job_is_running() {
        let (release_tx, release_rx) = crossbeam_channel::bounded::<()>(0);
        let mut job: Job<u8> = Job::spawn(
            "slow".into(),
            "Installing",
            || {},
            move |send| {
                let _ = release_rx.recv();
                send(JobEvent::Done(7));
            },
        );
        assert!(job.poll().is_none());
        release_tx.send(()).unwrap();
        assert_eq!(job.wait(Duration::from_secs(5)).unwrap().unwrap(), 7);
    }

    #[test]
    fn p3_w02c_a_total_of_zero_says_nothing_and_more_than_the_total_is_all_of_it() {
        assert_eq!(fraction_of(5, Some(0)), None, "a total of 0");
        assert_eq!(fraction_of(5, None), None, "no total announced");
        assert_eq!(fraction_of(0, Some(100)), Some(0.0));
        assert_eq!(fraction_of(25, Some(100)), Some(0.25));
        assert_eq!(fraction_of(100, Some(100)), Some(1.0), "exactly the total");
        assert_eq!(
            fraction_of(150, Some(100)),
            Some(1.0),
            "more than the total"
        );
        assert_eq!(fraction_of(u64::MAX, Some(1)), Some(1.0));
        assert_eq!(fraction_of(u64::MAX, Some(u64::MAX)), Some(1.0));
        // and a job reports the same
        let mut job: Job<()> = Job::spawn("m.gguf".into(), "Downloading", || {}, |_| {});
        job.downloaded = 3_000;
        job.total = Some(2_000);
        assert_eq!(job.fraction(), Some(1.0));
    }

    #[test]
    fn p3_f77_a_job_says_what_it_is_doing_in_a_line_that_replaces_the_last_and_is_not_logged() {
        let mut job: Job<u8> = Job::spawn(
            "v1".into(),
            "Installing",
            || {},
            |send| {
                send(JobEvent::Detail("step 1 of 3".into()));
                send(JobEvent::Status("Using Python 3.13".into()));
                send(JobEvent::Detail("step 2 of 3".into()));
                send(JobEvent::Done(1));
            },
        );
        assert_eq!(job.detail(), None, "nothing said yet");
        assert!(job.wait(Duration::from_secs(5)).is_some());
        assert_eq!(
            job.detail(),
            Some("step 2 of 3"),
            "the last one is the one kept"
        );
        assert_eq!(
            job.take_statuses(),
            ["Using Python 3.13"],
            "a detail is not a line of the log"
        );
    }

    #[test]
    fn the_time_left_is_the_rest_at_the_speed_of_the_last_moments() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut pace = Pace::default();
        // what an earlier try left is the start, not bytes that came
        pace.at(at(0), 5_000);
        assert_eq!(pace.left(at(0), 1_000), None, "nothing came yet");
        pace.at(at(2), 5_200);
        assert_eq!(pace.left(at(2), 1_000), None, "two seconds say little");
        pace.at(at(4), 5_400);
        assert_eq!(
            pace.left(at(4), 1_000),
            Some(Duration::from_secs(10)),
            "100 bytes a second"
        );
        // ten times as fast: after a while only that speed counts
        for second in 5..=20 {
            pace.at(at(second), 5_400 + (second - 4) * 1_000);
        }
        assert_eq!(pace.left(at(20), 5_000), Some(Duration::from_secs(5)));
        // nothing comes for a while (a checksum, a server that does not answer): no time is said
        assert_eq!(pace.left(at(30), 5_000), None);
        // begun again from the start
        pace.at(at(31), 0);
        assert_eq!(pace.left(at(31), 5_000), None);
        pace.at(at(35), 400);
        assert_eq!(pace.left(at(35), 400), Some(Duration::from_secs(4)));
    }

    #[test]
    fn the_progress_line_matches_what_the_panels_showed() {
        let mut job: Job<()> = Job::spawn("m.gguf".into(), "Downloading", || {}, |_| {});
        job.downloaded = 1024 * 1024;
        assert_eq!(job.progress_line(), "Downloading m.gguf: 1.0 MB");
        assert_eq!(job.fraction(), None);
        job.total = Some(4 * 1024 * 1024);
        assert_eq!(job.progress_line(), "Downloading m.gguf: 1.0 MB / 4.0 MB");
        assert_eq!(job.fraction(), Some(0.25));
        job.total = Some(0);
        assert_eq!(job.progress_line(), "Downloading m.gguf: 1.0 MB");
        assert_eq!(job.fraction(), None);
    }
}
