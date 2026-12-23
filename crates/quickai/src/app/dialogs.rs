//! Native file choosers that leave the window answering.
//!
//! `rfd::FileDialog` returns when the person closes the chooser, and the thread it is called on draws every window of
//! QuickAI: called in a frame, none of them was drawn or answered the desktop while the chooser was open ("QuickAI is
//! not responding", and *Add a model* could not be closed). A chooser here is asked for on the window's thread, which
//! some systems require, and waited for on a thread of its own.

use std::fmt::Debug;
use std::future::Future;
use std::hash::Hash;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use rfd::{AsyncFileDialog, FileHandle};

/// What a chooser gave: what was picked, nothing (the person closed it), or no chooser at all.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Picked {
    Paths(Vec<PathBuf>),
    Closed,
    NoDialog,
}

impl Picked {
    /// The one path picked, when one was.
    pub(super) fn path(self) -> Option<PathBuf> {
        match self {
            Picked::Paths(paths) => paths.into_iter().next(),
            Picked::Closed | Picked::NoDialog => None,
        }
    }
}

/// A chooser that is open, or about to be.
pub(super) type Chooser = Pin<Box<dyn Future<Output = Picked> + Send>>;

pub(super) fn file(dialog: AsyncFileDialog) -> Chooser {
    one(dialog.pick_file())
}

pub(super) fn folder(dialog: AsyncFileDialog) -> Chooser {
    one(dialog.pick_folder())
}

pub(super) fn save(dialog: AsyncFileDialog) -> Chooser {
    one(dialog.save_file())
}

pub(super) fn files(dialog: AsyncFileDialog) -> Chooser {
    let picked = dialog.pick_files();
    answered(async move {
        picked
            .await
            .map(|files| files.iter().map(|f| f.path().to_path_buf()).collect())
    })
}

fn one(picked: impl Future<Output = Option<FileHandle>> + Send + 'static) -> Chooser {
    answered(async move { picked.await.map(|f| vec![f.path().to_path_buf()]) })
}

/// rfd says nothing when it could show no chooser (on Linux it asks the desktop's portal, else runs zenity, and a
/// computer can have neither), and a chooser a person closes was open for longer than a moment: nothing at once is no
/// chooser.
fn answered(picked: impl Future<Output = Option<Vec<PathBuf>>> + Send + 'static) -> Chooser {
    let asked = Instant::now();
    Box::pin(async move {
        match picked.await {
            Some(paths) => Picked::Paths(paths),
            None if asked.elapsed() < Duration::from_millis(500) => Picked::NoDialog,
            None => Picked::Closed,
        }
    })
}

/// A chooser that was asked for: what it answered, once it has, and the last frame in which who asked was drawn.
struct Asked {
    answer: Option<Picked>,
    seen: u64,
}

/// The chooser of the place `key`, to be called in every frame that place is drawn: `open` starts one (in the frame of
/// the click), and the answer comes back once, in a later frame. One at a time for a place: a click while its chooser
/// is open does nothing. A place that stops being drawn (its window closed, another page shown) has given up its
/// chooser, and what that answers is dropped.
pub(super) fn ask(
    ctx: &egui::Context,
    key: impl Hash + Debug,
    open: Option<Chooser>,
) -> Option<Picked> {
    let id = egui::Id::new(("file_chooser", key));
    // the main window's frames: every other window of QuickAI is drawn in them
    let frame = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    if let Some(asked) = ctx.data(|d| d.get_temp::<Arc<Mutex<Asked>>>(id)) {
        let mut asked = asked.lock().unwrap_or_else(|e| e.into_inner());
        if frame <= asked.seen + 1 {
            asked.seen = frame;
            let answer = asked.answer.take();
            if answer.is_some() {
                ctx.data_mut(|d| d.remove::<Arc<Mutex<Asked>>>(id));
            }
            return answer;
        }
        ctx.data_mut(|d| d.remove::<Arc<Mutex<Asked>>>(id));
    }
    let chooser = open?;
    let asked = Arc::new(Mutex::new(Asked {
        answer: None,
        seen: frame,
    }));
    ctx.data_mut(|d| d.insert_temp(id, Arc::clone(&asked)));
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let picked = pollster::block_on(chooser);
        asked.lock().unwrap_or_else(|e| e.into_inner()).answer = Some(picked);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A chooser that stays open until the test says what was picked.
    fn open_one() -> (mpsc::Sender<Picked>, Chooser) {
        let (pick, picked) = mpsc::channel();
        let chooser: Chooser = Box::pin(async move { picked.recv().unwrap_or(Picked::Closed) });
        (pick, chooser)
    }

    fn frame(ctx: &egui::Context, open: Option<Chooser>, drawn: bool) -> Option<Picked> {
        let mut open = open;
        let mut got = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            if drawn {
                got = ask(ui.ctx(), "here", open.take());
            }
        });
        output.textures_delta.clear();
        got
    }

    /// The answer of a chooser whose thread has had its turn.
    fn wait_for(ctx: &egui::Context) -> Option<Picked> {
        for _ in 0..500 {
            if let Some(picked) = frame(ctx, None, true) {
                return Some(picked);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn a_frame_goes_on_while_a_chooser_is_open_and_its_answer_comes_once() {
        let ctx = egui::Context::default();
        let (pick, chooser) = open_one();
        // the frame of the click, and those after it, end with the chooser still open
        for open in [Some(chooser), None, None] {
            assert_eq!(frame(&ctx, open, true), None);
        }
        // a second click while it is open opens nothing
        let (ignored, second) = open_one();
        assert_eq!(frame(&ctx, Some(second), true), None);
        assert!(ignored.send(Picked::Closed).is_err(), "dropped, not opened");

        let picked = Picked::Paths(vec![PathBuf::from("/models/a.gguf")]);
        pick.send(picked.clone()).unwrap();
        assert_eq!(wait_for(&ctx), Some(picked));
        assert_eq!(frame(&ctx, None, true), None, "answered once");
    }

    #[test]
    fn what_is_picked_for_a_window_that_was_closed_meanwhile_is_dropped() {
        let ctx = egui::Context::default();
        let (pick, chooser) = open_one();
        assert_eq!(frame(&ctx, Some(chooser), true), None);
        for _ in 0..3 {
            frame(&ctx, None, false);
        }
        pick.send(Picked::Paths(vec![PathBuf::from("/late")]))
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(frame(&ctx, None, true), None);
        // and the place can ask again
        let (pick, chooser) = open_one();
        assert_eq!(frame(&ctx, Some(chooser), true), None);
        pick.send(Picked::Closed).unwrap();
        assert_eq!(wait_for(&ctx), Some(Picked::Closed));
    }

    #[test]
    fn no_chooser_is_waited_for_in_a_frame() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
        // `AsyncFileDialog` is the one used here; the other returns only when the chooser is closed
        let blocking = ["rfd::File", "Dialog::new"].concat();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                let text = std::fs::read_to_string(&path).unwrap();
                assert!(!text.contains(&blocking), "{}", path.display());
            }
        }
    }
}
