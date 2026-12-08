//! The microphone, as samples of 16 kHz mono from -1 to 1, gathered on a thread of its own and taken by the window
//! as it draws; and a recording played back on the same sound system (`play`: Settings › Voice › Try it), which needs
//! no voice and no program of QuickAI's.
//!
//! - Linux: ALSA's "default" device (which PipeWire and PulseAudio serve), or one the person chose, loaded from
//!   `libasound.so.2` when the microphone is first used: the window links no sound library, so it starts on a system
//!   that has none, and only the microphone says it cannot work there.
//! - Windows and macOS: cpal (WASAPI, CoreAudio), resampled here.
//! - `QUICKAI_FAKE_MIC=<file.wav>`: the file is played in the microphone's place, in real time, then silence (for
//!   tests); several files separated by `;` are one for each time the microphone is opened, in order, the last one
//!   again after that (waiting for the wake word, then the conversation, C231); `QUICKAI_FAKE_MIC=blocked` is a
//!   microphone the system keeps from the app. Such a recording is cleaned up (`clean`) only with
//!   `QUICKAI_CLEAN_FAKE_MIC` set; a microphone's is when the person wants it (Settings › Voice, on by default).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use super::RATE;

/// Why the microphone does not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MicError {
    /// The system keeps the microphone from apps (Windows' and macOS' privacy settings).
    Blocked(String),
    /// There is none, or not the one chosen.
    NoMicrophone(String),
    /// No sound system to ask (no `libasound.so.2`).
    NoSoundSystem(String),
    Failed(String),
}

impl MicError {
    /// What went wrong, in the system's words.
    pub fn detail(&self) -> &str {
        match self {
            MicError::Blocked(d)
            | MicError::NoMicrophone(d)
            | MicError::NoSoundSystem(d)
            | MicError::Failed(d) => d,
        }
    }
}

/// A microphone the person can choose: what the sound system knows it by, and what it is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Microphone {
    pub id: String,
    pub name: String,
}

/// What the thread of a recording shares with the window.
#[derive(Default)]
struct Shared {
    samples: Mutex<Vec<f32>>,
    error: Mutex<Option<MicError>>,
    /// Some sample was not silence: a blocked microphone on macOS gives silence and no error.
    sound: AtomicBool,
    /// What cleans the samples as they come (`clean`, C232), when the person wants it and it could be set up; it is
    /// dropped, and the samples given as they are, once it fails.
    cleaner: Mutex<Option<super::clean::Cleaner>>,
}

/// A recording that goes on until it is dropped.
pub struct Recording {
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Recording {
    /// The samples that came since the last time.
    pub fn take(&self) -> Vec<f32> {
        self.shared
            .samples
            .lock()
            .map(|mut s| std::mem::take(&mut *s))
            .unwrap_or_default()
    }

    /// Why it stopped, when it did.
    pub fn error(&self) -> Option<MicError> {
        self.shared.error.lock().ok().and_then(|e| e.clone())
    }

    /// Anything but silence came.
    pub fn heard_sound(&self) -> bool {
        self.shared.sound.load(Ordering::Relaxed)
    }

    /// A recording of `samples` (16 kHz mono) in a microphone's place: they come in real time, then silence (tests,
    /// and `QUICKAI_FAKE_MIC`).
    pub fn of_samples(samples: Vec<f32>) -> Recording {
        Recording::of_samples_cleaned(samples, false)
    }

    /// `of_samples`, cleaned up as a microphone is (`clean`) when `clean` is true.
    fn of_samples_cleaned(samples: Vec<f32>, clean: bool) -> Recording {
        let shared = Arc::new(Shared::with_cleaner(clean));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = fake::play_in(samples, Arc::clone(&shared), Arc::clone(&stop));
        Recording {
            shared,
            stop,
            worker: Some(worker),
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Shared {
    /// For a recording whose samples are cleaned up (`clean`) when `clean` is true and a cleaner could be set up.
    fn with_cleaner(clean: bool) -> Shared {
        Shared {
            cleaner: Mutex::new(if clean {
                super::clean::Cleaner::new()
            } else {
                None
            }),
            ..Shared::default()
        }
    }

    fn give(&self, samples: &[f32]) {
        if samples.iter().any(|s| s.abs() > 1e-4) {
            self.sound.store(true, Ordering::Relaxed);
        }
        let cleaned = match self.cleaner.lock() {
            Ok(mut cleaner) => match cleaner.as_mut().map(|c| c.clean(samples)) {
                Some(Some(out)) => Some(out),
                // it failed: the samples as they are, from now on
                Some(None) => {
                    *cleaner = None;
                    None
                }
                None => None,
            },
            Err(_) => None,
        };
        let samples = cleaned.as_deref().unwrap_or(samples);
        if let Ok(mut all) = self.samples.lock() {
            // a window that stopped taking them (it hangs) does not fill the memory: ten minutes at most
            if all.len() < RATE as usize * 600 {
                all.extend_from_slice(samples);
            }
        }
    }

    fn fail(&self, error: MicError) {
        if let Ok(mut e) = self.error.lock() {
            e.get_or_insert(error);
        }
    }
}

/// Starts recording from `microphone` (`None`: the system's own choice).
pub fn start(microphone: Option<&str>) -> Result<Recording, MicError> {
    let clean = super::clean::enabled();
    let stop = Arc::new(AtomicBool::new(false));
    if let Some(fake) = std::env::var_os("QUICKAI_FAKE_MIC") {
        let fake = fake.to_string_lossy().into_owned();
        if fake == "blocked" {
            return Err(MicError::Blocked(
                "the test's microphone is kept from apps".into(),
            ));
        }
        static OPENED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let files: Vec<&str> = fake.split(';').filter(|f| !f.is_empty()).collect();
        let n = OPENED.fetch_add(1, Ordering::SeqCst);
        let file = files
            .get(n.min(files.len().saturating_sub(1)))
            .copied()
            .unwrap_or("");
        let samples = fake::read_wav(std::path::Path::new(file)).map_err(MicError::NoMicrophone)?;
        // a test's recording is cleaned only when the test asks (QUICKAI_CLEAN_FAKE_MIC): the others expect it as it is
        let clean = clean && std::env::var_os("QUICKAI_CLEAN_FAKE_MIC").is_some();
        return Ok(Recording::of_samples_cleaned(samples, clean));
    }
    let shared = Arc::new(Shared::with_cleaner(clean));
    let worker = platform::start(microphone, Arc::clone(&shared), Arc::clone(&stop))?;
    Ok(Recording {
        shared,
        stop,
        worker: Some(worker),
    })
}

/// A recording being played back, on a thread of its own: it stops when told, or when it is dropped.
pub struct Playback {
    stop: Arc<AtomicBool>,
    done: Arc<Mutex<Option<Result<(), String>>>>,
    worker: Option<JoinHandle<()>>,
}

impl Playback {
    /// It has been heard to its end, or stopped (`Ok`), or could not be (`Err`, why); `None` while it plays.
    pub fn finished(&self) -> Option<Result<(), String>> {
        self.done.lock().ok().and_then(|d| d.clone())
    }

    /// Ends it now.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Plays `samples` (16 kHz mono, -1 to 1) on the system's own speaker or headphones. With `QUICKAI_FAKE_MIC` (tests),
/// nothing is heard: it lasts as long as the sound would.
pub fn play(samples: Vec<f32>) -> Playback {
    play_on(samples, std::env::var_os("QUICKAI_FAKE_MIC").is_some())
}

/// `play`, on the sound system, or (`fake`) on nothing, for as long as it would last.
fn play_on(samples: Vec<f32>, fake: bool) -> Playback {
    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(Mutex::new(None));
    let (s, d) = (Arc::clone(&stop), Arc::clone(&done));
    let worker = std::thread::Builder::new()
        .name("play back".into())
        .spawn(move || {
            let result = if fake {
                let until = std::time::Instant::now()
                    + Duration::from_secs_f64(samples.len() as f64 / f64::from(RATE));
                while !s.load(Ordering::SeqCst) && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(())
            } else {
                platform::play(&samples, &s)
            };
            if let Ok(mut done) = d.lock() {
                *done = Some(result);
            }
        })
        .ok();
    if worker.is_none() {
        if let Ok(mut d) = done.lock() {
            *d = Some(Err("a thread to play it could not be started".into()));
        }
    }
    Playback { stop, done, worker }
}

/// The microphones the person can choose from (the system's own choice is not among them: it is `None`).
pub fn microphones() -> Vec<Microphone> {
    if std::env::var_os("QUICKAI_FAKE_MIC").is_some() {
        return vec![Microphone {
            id: "fake".into(),
            name: "The test's recording".into(),
        }];
    }
    platform::microphones()
}

/// Turns samples of any rate and any number of channels into 16 kHz mono: the channels are averaged, the rate is
/// changed by linear steps after a box filter as wide as a step (enough for a voice, which whisper hears at 16 kHz).
pub struct Resampler {
    channels: usize,
    /// Input samples to an output one.
    step: f64,
    /// Where the next output sample is, in `filtered`.
    pos: f64,
    filtered: Vec<f32>,
    /// The box filter: its last samples and their sum.
    window: std::collections::VecDeque<f32>,
    width: usize,
    sum: f32,
}

impl Resampler {
    pub fn new(rate: u32, channels: usize) -> Resampler {
        let step = rate as f64 / RATE as f64;
        Resampler {
            channels: channels.max(1),
            step,
            pos: 0.0,
            filtered: Vec::new(),
            window: std::collections::VecDeque::new(),
            width: (step.round() as usize).max(1),
            sum: 0.0,
        }
    }

    /// Takes interleaved samples; what they make at 16 kHz is added to `out`.
    pub fn push(&mut self, interleaved: &[f32], out: &mut Vec<f32>) {
        // 16 kHz mono already: as it is
        if self.channels == 1 && (self.step - 1.0).abs() < 1e-9 {
            out.extend_from_slice(interleaved);
            return;
        }
        for frame in interleaved.chunks(self.channels) {
            let mono = frame.iter().sum::<f32>() / frame.len() as f32;
            self.window.push_back(mono);
            self.sum += mono;
            if self.window.len() > self.width {
                self.sum -= self.window.pop_front().unwrap_or(0.0);
            }
            self.filtered.push(self.sum / self.window.len() as f32);
        }
        if (self.step - 1.0).abs() < 1e-9 {
            out.append(&mut self.filtered);
            return;
        }
        while self.pos + 1.0 < self.filtered.len() as f64 {
            let i = self.pos as usize;
            let frac = (self.pos - i as f64) as f32;
            out.push(self.filtered[i] * (1.0 - frac) + self.filtered[i + 1] * frac);
            self.pos += self.step;
        }
        let used = (self.pos as usize).min(self.filtered.len());
        self.filtered.drain(..used);
        self.pos -= used as f64;
    }
}

/// A WAV file played as the microphone.
/// The samples of a WAV file of 16-bit PCM, at 16 kHz mono (a recording given in the microphone's place).
pub use fake::read_wav;

mod fake {
    use super::*;

    pub fn play_in(
        samples: Vec<f32>,
        shared: Arc<Shared>,
        stop: Arc<AtomicBool>,
    ) -> JoinHandle<()> {
        std::thread::spawn(move || {
            // paced by the clock, not by the sleeps: a busy computer that oversleeps still gets the samples in real
            // time (in larger pieces), as a microphone gives them
            let started = std::time::Instant::now();
            let chunk = (RATE / 50) as usize;
            let mut given = 0usize;
            while !stop.load(Ordering::SeqCst) {
                let due = (started.elapsed().as_secs_f64() * f64::from(RATE)) as usize;
                let due = due.max(given + 1).div_ceil(chunk) * chunk;
                while given < due {
                    let piece: Vec<f32> = if given < samples.len() {
                        samples[given..(given + chunk).min(samples.len())].to_vec()
                    } else {
                        vec![0.0; chunk]
                    };
                    given += chunk;
                    shared.give(&piece);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    }

    /// The samples of a WAV file of 16-bit PCM, at 16 kHz mono.
    pub fn read_wav(path: &std::path::Path) -> Result<Vec<f32>, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err(format!("{} is not a WAV file", path.display()));
        }
        let (mut channels, mut rate, mut bits) = (1u16, RATE, 16u16);
        let mut at = 12;
        while at + 8 <= bytes.len() {
            let id = &bytes[at..at + 4];
            let len =
                u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
                    as usize;
            let body = &bytes[at + 8..(at + 8 + len).min(bytes.len())];
            if id == b"fmt " && body.len() >= 16 {
                channels = u16::from_le_bytes([body[2], body[3]]);
                rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                bits = u16::from_le_bytes([body[14], body[15]]);
            } else if id == b"data" {
                if bits != 16 {
                    return Err(format!("{} is not 16-bit PCM", path.display()));
                }
                let pcm: Vec<f32> = body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| i16::from_le_bytes(*c) as f32 / 32768.0)
                    .collect();
                let mut out = Vec::new();
                Resampler::new(rate, channels as usize).push(&pcm, &mut out);
                return Ok(out);
            }
            at += 8 + len + (len & 1);
        }
        Err(format!("{} has no sound in it", path.display()))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    //! ALSA, from `libasound.so.2`, loaded once.

    use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr, CString};
    use std::sync::OnceLock;

    use super::*;

    const STREAM_PLAYBACK: c_int = 0;
    const STREAM_CAPTURE: c_int = 1;
    const FORMAT_S16_LE: c_int = 2;
    const ACCESS_RW_INTERLEAVED: c_int = 3;

    struct Alsa {
        _lib: libloading::Library,
        open: unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int,
        set_params:
            unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int,
        readi: unsafe extern "C" fn(*mut c_void, *mut c_void, c_ulong) -> c_long,
        writei: unsafe extern "C" fn(*mut c_void, *const c_void, c_ulong) -> c_long,
        drain: unsafe extern "C" fn(*mut c_void) -> c_int,
        drop: unsafe extern "C" fn(*mut c_void) -> c_int,
        recover: unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int,
        close: unsafe extern "C" fn(*mut c_void) -> c_int,
        strerror: unsafe extern "C" fn(c_int) -> *const c_char,
        hint: unsafe extern "C" fn(c_int, *const c_char, *mut *mut *mut c_void) -> c_int,
        get_hint: unsafe extern "C" fn(*const c_void, *const c_char) -> *mut c_char,
        free_hint: unsafe extern "C" fn(*mut *mut c_void) -> c_int,
    }

    fn alsa() -> Result<&'static Alsa, MicError> {
        static ALSA: OnceLock<Result<Alsa, String>> = OnceLock::new();
        ALSA.get_or_init(|| {
            // SAFETY: libasound is a C library with no initialisers that run code of ours; the functions are looked up by
            // the names and signatures of its public header (alsa/pcm.h, alsa/control.h)
            unsafe {
                let lib = libloading::Library::new("libasound.so.2").map_err(|e| e.to_string())?;
                macro_rules! get {
                    ($name:literal) => {
                        *lib.get(concat!($name, "\0").as_bytes())
                            .map_err(|e| e.to_string())?
                    };
                }
                Ok(Alsa {
                    open: get!("snd_pcm_open"),
                    set_params: get!("snd_pcm_set_params"),
                    readi: get!("snd_pcm_readi"),
                    writei: get!("snd_pcm_writei"),
                    drain: get!("snd_pcm_drain"),
                    drop: get!("snd_pcm_drop"),
                    recover: get!("snd_pcm_recover"),
                    close: get!("snd_pcm_close"),
                    strerror: get!("snd_strerror"),
                    hint: get!("snd_device_name_hint"),
                    get_hint: get!("snd_device_name_get_hint"),
                    free_hint: get!("snd_device_name_free_hint"),
                    _lib: lib,
                })
            }
        })
        .as_ref()
        .map_err(|e| {
            MicError::NoSoundSystem(format!(
                "the sound system's library (libasound.so.2) could not be loaded: {e}"
            ))
        })
    }

    fn words(alsa: &Alsa, code: c_int) -> String {
        // SAFETY: snd_strerror returns a static string for any code
        unsafe {
            CStr::from_ptr((alsa.strerror)(code))
                .to_string_lossy()
                .into_owned()
        }
    }

    /// The handle of an open device, handed to the recording's thread.
    struct Pcm(*mut c_void);
    // SAFETY: the handle is used by the one thread it is handed to, and closed by it
    unsafe impl Send for Pcm {}

    pub fn start(
        microphone: Option<&str>,
        shared: Arc<Shared>,
        stop: Arc<AtomicBool>,
    ) -> Result<JoinHandle<()>, MicError> {
        let alsa = alsa()?;
        let name = microphone.unwrap_or("default");
        let c_name = CString::new(name)
            .map_err(|_| MicError::NoMicrophone(format!("{name:?} is not a device")))?;
        let mut pcm: *mut c_void = std::ptr::null_mut();
        // SAFETY: the arguments are as snd_pcm_open takes them; `pcm` is written on success
        let opened = unsafe { (alsa.open)(&mut pcm, c_name.as_ptr(), STREAM_CAPTURE, 0) };
        if opened < 0 {
            let said = format!("{name}: {}", words(alsa, opened));
            return Err(match -opened {
                1 | 13 => MicError::Blocked(said),
                2 | 6 | 19 => MicError::NoMicrophone(said),
                _ => MicError::Failed(said),
            });
        }
        // 16-bit mono at 16 kHz, converted by ALSA's plug layer when the device has other ones; 100 ms of latency
        // SAFETY: `pcm` is open
        let set = unsafe {
            (alsa.set_params)(
                pcm,
                FORMAT_S16_LE,
                ACCESS_RW_INTERLEAVED,
                1,
                RATE,
                1,
                100_000,
            )
        };
        if set < 0 {
            let said = format!("{name} does not record as asked: {}", words(alsa, set));
            // SAFETY: `pcm` is open
            unsafe { (alsa.close)(pcm) };
            return Err(MicError::Failed(said));
        }
        let pcm = Pcm(pcm);
        Ok(std::thread::spawn(move || {
            let pcm = pcm;
            let frames = (RATE / 50) as usize;
            let mut buf = vec![0i16; frames];
            while !stop.load(Ordering::SeqCst) {
                // SAFETY: `buf` holds `frames` samples of one channel
                let got =
                    unsafe { (alsa.readi)(pcm.0, buf.as_mut_ptr().cast(), frames as c_ulong) };
                if got < 0 {
                    // an overrun (the thread was late): recovered, and on
                    // SAFETY: `pcm` is open
                    let again = unsafe { (alsa.recover)(pcm.0, got as c_int, 1) };
                    if again < 0 {
                        shared.fail(MicError::Failed(words(alsa, again)));
                        break;
                    }
                    continue;
                }
                let samples: Vec<f32> = buf[..got as usize]
                    .iter()
                    .map(|s| *s as f32 / 32768.0)
                    .collect();
                shared.give(&samples);
            }
            // SAFETY: `pcm` is open, and closed once
            unsafe { (alsa.close)(pcm.0) };
        }))
    }

    /// `samples` played on ALSA's "default" device, 16-bit mono at 16 kHz (its plug layer converts), a fiftieth of a
    /// second at a time, until they end (and the device has played them) or `stop`.
    pub fn play(samples: &[f32], stop: &AtomicBool) -> Result<(), String> {
        let alsa = alsa().map_err(|e| e.detail().to_string())?;
        let mut pcm: *mut c_void = std::ptr::null_mut();
        // SAFETY: the arguments are as snd_pcm_open takes them; `pcm` is written on success
        let opened = unsafe { (alsa.open)(&mut pcm, c"default".as_ptr(), STREAM_PLAYBACK, 0) };
        if opened < 0 {
            return Err(format!("the speaker: {}", words(alsa, opened)));
        }
        // SAFETY: `pcm` is open
        let set = unsafe {
            (alsa.set_params)(
                pcm,
                FORMAT_S16_LE,
                ACCESS_RW_INTERLEAVED,
                1,
                RATE,
                1,
                100_000,
            )
        };
        if set < 0 {
            // SAFETY: `pcm` is open
            unsafe { (alsa.close)(pcm) };
            return Err(format!(
                "the speaker does not play as asked: {}",
                words(alsa, set)
            ));
        }
        let pcm16: Vec<i16> = samples
            .iter()
            .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
            .collect();
        let step = (RATE / 50) as usize;
        let mut at = 0;
        let mut result = Ok(());
        while at < pcm16.len() && !stop.load(Ordering::SeqCst) {
            let chunk = &pcm16[at..(at + step).min(pcm16.len())];
            // SAFETY: `chunk` holds `chunk.len()` samples of one channel
            let wrote =
                unsafe { (alsa.writei)(pcm, chunk.as_ptr().cast(), chunk.len() as c_ulong) };
            if wrote < 0 {
                // an underrun (the thread was late): recovered, and on
                // SAFETY: `pcm` is open
                let again = unsafe { (alsa.recover)(pcm, wrote as c_int, 1) };
                if again < 0 {
                    result = Err(words(alsa, again));
                    break;
                }
                continue;
            }
            at += wrote as usize;
        }
        // SAFETY: `pcm` is open, and closed once: what is left is played to its end, unless it was stopped
        unsafe {
            if stop.load(Ordering::SeqCst) {
                (alsa.drop)(pcm);
            } else {
                (alsa.drain)(pcm);
            }
            (alsa.close)(pcm);
        }
        result
    }

    pub fn microphones() -> Vec<Microphone> {
        let Ok(alsa) = alsa() else {
            return Vec::new();
        };
        let mut hints: *mut *mut c_void = std::ptr::null_mut();
        // SAFETY: the arguments are as snd_device_name_hint takes them; the list is freed below
        if unsafe { (alsa.hint)(-1, c"pcm".as_ptr(), &mut hints) } < 0 || hints.is_null() {
            return Vec::new();
        }
        let get = |hint: *const c_void, what: &CStr| -> Option<String> {
            // SAFETY: `hint` is an item of the list; the string it gives is the caller's to free
            unsafe {
                let p = (alsa.get_hint)(hint, what.as_ptr());
                if p.is_null() {
                    return None;
                }
                let s = CStr::from_ptr(p).to_string_lossy().into_owned();
                libc::free(p.cast());
                Some(s)
            }
        };
        let mut found = Vec::new();
        let mut at = hints;
        // SAFETY: the list ends with a null item
        while !unsafe { *at }.is_null() {
            let hint = unsafe { *at } as *const c_void;
            at = unsafe { at.add(1) };
            let Some(name) = get(hint, c"NAME") else {
                continue;
            };
            // a device that only plays is not a microphone
            if get(hint, c"IOID").is_some_and(|io| io == "Output") {
                continue;
            }
            // the ones a person would pick: the sound servers and each card through the plug layer (which converts)
            let wanted = ["pipewire", "pulse"].contains(&name.as_str())
                || name.starts_with("sysdefault:")
                || name.starts_with("plughw:");
            if !wanted {
                continue;
            }
            let desc = get(hint, c"DESC").unwrap_or_default();
            let desc = desc
                .lines()
                .filter(|l| !l.trim().is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            found.push(Microphone {
                name: if desc.is_empty() { name.clone() } else { desc },
                id: name,
            });
        }
        // SAFETY: the list came from snd_device_name_hint
        unsafe { (alsa.free_hint)(hints) };
        found
    }
}

#[cfg(all(feature = "voice", any(windows, target_os = "macos")))]
mod platform {
    //! cpal: WASAPI on Windows, CoreAudio on macOS. Its stream is made and kept on the recording's thread (it may not
    //! be sent between threads), which says whether it started before the window goes on.

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    use super::*;

    fn device(host: &cpal::Host, microphone: Option<&str>) -> Result<cpal::Device, MicError> {
        match microphone {
            Some(id) => {
                let wanted: cpal::DeviceId = id.parse().map_err(|_| {
                    MicError::NoMicrophone(format!("{id} is not the id of a microphone"))
                })?;
                host.device_by_id(&wanted).ok_or_else(|| {
                    MicError::NoMicrophone(format!("the microphone chosen ({id}) is not there"))
                })
            }
            None => host
                .default_input_device()
                .ok_or_else(|| MicError::NoMicrophone("this computer has no microphone".into())),
        }
    }

    fn mic_error(e: &cpal::Error) -> MicError {
        let said = e.to_string();
        match e.kind() {
            cpal::ErrorKind::PermissionDenied => MicError::Blocked(said),
            cpal::ErrorKind::DeviceNotAvailable => MicError::NoMicrophone(said),
            cpal::ErrorKind::HostUnavailable => MicError::NoSoundSystem(said),
            _ if said.contains("0x80070005")
                || said.to_lowercase().contains("access is denied") =>
            {
                MicError::Blocked(said)
            }
            _ => MicError::Failed(said),
        }
    }

    fn stream<T>(
        device: &cpal::Device,
        config: cpal::StreamConfig,
        shared: Arc<Shared>,
    ) -> Result<cpal::Stream, cpal::Error>
    where
        T: cpal::SizedSample,
        f32: cpal::FromSample<T>,
    {
        let mut resampler = Resampler::new(config.sample_rate, config.channels as usize);
        let errors = Arc::clone(&shared);
        device.build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| {
                let floats: Vec<f32> = data
                    .iter()
                    .map(|s| <f32 as cpal::FromSample<T>>::from_sample_(*s))
                    .collect();
                let mut out = Vec::with_capacity(floats.len() / 2);
                resampler.push(&floats, &mut out);
                shared.give(&out);
            },
            move |e| errors.fail(mic_error(&e)),
            Some(Duration::from_secs(3)),
        )
    }

    pub fn start(
        microphone: Option<&str>,
        shared: Arc<Shared>,
        stop: Arc<AtomicBool>,
    ) -> Result<JoinHandle<()>, MicError> {
        let microphone = microphone.map(str::to_string);
        let (said, started) = std::sync::mpsc::channel::<Result<(), MicError>>();
        let worker = std::thread::spawn(move || {
            let host = cpal::default_host();
            let made = device(&host, microphone.as_deref()).and_then(|device| {
                let supported = device.default_input_config().map_err(|e| mic_error(&e))?;
                let config = supported.config();
                let s = match supported.sample_format() {
                    cpal::SampleFormat::F32 => stream::<f32>(&device, config, Arc::clone(&shared)),
                    cpal::SampleFormat::I16 => stream::<i16>(&device, config, Arc::clone(&shared)),
                    cpal::SampleFormat::U16 => stream::<u16>(&device, config, Arc::clone(&shared)),
                    cpal::SampleFormat::I32 => stream::<i32>(&device, config, Arc::clone(&shared)),
                    other => {
                        return Err(MicError::Failed(format!(
                        "the microphone gives samples of a kind QuickAI does not read ({other:?})"
                    )))
                    }
                }
                .map_err(|e| mic_error(&e))?;
                s.play().map_err(|e| mic_error(&e))?;
                Ok(s)
            });
            match made {
                Ok(s) => {
                    let _ = said.send(Ok(()));
                    while !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(30));
                    }
                    drop(s);
                }
                Err(e) => {
                    let _ = said.send(Err(e));
                }
            }
        });
        match started.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(worker),
            Ok(Err(e)) => {
                let _ = worker.join();
                Err(e)
            }
            Err(_) => Err(MicError::Failed(
                "the microphone did not start in 5 seconds".into(),
            )),
        }
    }

    /// `samples` played on the system's own speaker or headphones, at its rate and on each of its channels (a straight
    /// line between ours), until they end or `stop`.
    pub fn play(samples: &[f32], stop: &AtomicBool) -> Result<(), String> {
        use std::sync::atomic::AtomicUsize;
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("this computer has no speaker or headphones")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let config = supported.config();
        let (rate, channels) = (config.sample_rate, usize::from(config.channels.max(1)));
        let step = f64::from(RATE) / f64::from(rate);
        let count = (samples.len() as f64 / step) as usize;
        let sound: Arc<Vec<f32>> = Arc::new(
            (0..count)
                .map(|i| {
                    let at = i as f64 * step;
                    let k = at as usize;
                    let (a, b) = (
                        samples.get(k).copied().unwrap_or(0.0),
                        samples.get(k + 1).copied().unwrap_or(0.0),
                    );
                    a + (b - a) * (at - k as f64) as f32
                })
                .collect(),
        );
        let at = Arc::new(AtomicUsize::new(0));
        fn output<T>(
            device: &cpal::Device,
            config: cpal::StreamConfig,
            sound: Arc<Vec<f32>>,
            at: Arc<AtomicUsize>,
            channels: usize,
        ) -> Result<cpal::Stream, cpal::Error>
        where
            T: cpal::SizedSample + cpal::FromSample<f32>,
        {
            device.build_output_stream::<T, _, _>(
                config,
                move |out: &mut [T], _| {
                    for frame in out.chunks_mut(channels) {
                        let i = at.fetch_add(1, Ordering::Relaxed);
                        let v = sound.get(i).copied().unwrap_or(0.0);
                        for s in frame {
                            *s = <T as cpal::FromSample<f32>>::from_sample_(v);
                        }
                    }
                },
                |_| {},
                Some(Duration::from_secs(3)),
            )
        }
        let (s, a) = (Arc::clone(&sound), Arc::clone(&at));
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => output::<f32>(&device, config, s, a, channels),
            cpal::SampleFormat::I16 => output::<i16>(&device, config, s, a, channels),
            cpal::SampleFormat::U16 => output::<u16>(&device, config, s, a, channels),
            cpal::SampleFormat::I32 => output::<i32>(&device, config, s, a, channels),
            other => {
                return Err(format!(
                    "the speaker takes samples of a kind QuickAI does not make ({other:?})"
                ))
            }
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        while !stop.load(Ordering::SeqCst) && at.load(Ordering::Relaxed) < sound.len() {
            std::thread::sleep(Duration::from_millis(20));
        }
        // what the device has taken but not yet played
        if !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(150));
        }
        drop(stream);
        Ok(())
    }

    pub fn microphones() -> Vec<Microphone> {
        let host = cpal::default_host();
        let Ok(devices) = host.input_devices() else {
            return Vec::new();
        };
        devices
            .filter_map(|d| {
                let id = d.id().ok()?.to_string();
                Some(Microphone {
                    name: d.to_string(),
                    id,
                })
            })
            .collect()
    }
}

/// The microphone of a system whose app records it itself and gives the samples here: Android, where the app's
/// AudioRecord keeps the phone's own echo canceller and the permission the system asks for. `attach` says what opens
/// and closes the microphone and plays a recording; `give` hands over what it recorded, 16 kHz mono from -1 to 1, to
/// every recording open now (waiting for the wake word and a conversation may listen at once); `fail` says why it
/// could not. The microphone is asked open with the first recording and closed with the last. Every build has it (the
/// phone's engine is tested and its bindings made on a computer); only Android's records through it.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub mod host {
    use super::*;
    use std::sync::Weak;

    /// What the app does for the runtime.
    pub trait Host: Send + Sync {
        /// Opens (`true`) or closes (`false`) the microphone.
        fn microphone(&self, open: bool);
        /// Plays 16 kHz mono samples and returns once they were heard, or once `stop_playing` ended them.
        fn play(&self, samples: Vec<f32>) -> Result<(), String>;
        /// Ends what `play` plays.
        fn stop_playing(&self);
    }

    static HOST: Mutex<Option<Arc<dyn Host>>> = Mutex::new(None);
    static OPEN: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

    /// The app that records and plays, from now on.
    pub fn attach(host: Arc<dyn Host>) {
        if let Ok(mut h) = HOST.lock() {
            *h = Some(host);
        }
    }

    pub(super) fn host() -> Option<Arc<dyn Host>> {
        HOST.lock().ok().and_then(|h| h.clone())
    }

    fn open_now() -> Vec<Arc<Shared>> {
        OPEN.lock()
            .map(|o| o.iter().filter_map(Weak::upgrade).collect())
            .unwrap_or_default()
    }

    /// What the microphone recorded since the last time, 16 kHz mono.
    pub fn give(samples: &[f32]) {
        for shared in open_now() {
            shared.give(samples);
        }
    }

    /// The microphone could not be opened, or stopped.
    pub fn fail(error: MicError) {
        for shared in open_now() {
            shared.fail(error.clone());
        }
    }

    /// Whether some recording is open, so that the microphone should be.
    pub fn listening() -> bool {
        !open_now().is_empty()
    }

    pub(super) fn open(shared: &Arc<Shared>) -> Result<(), MicError> {
        let host = host().ok_or_else(|| {
            MicError::NoSoundSystem("the app gives no microphone to QuickAI's engine".into())
        })?;
        let first = {
            let mut open = OPEN
                .lock()
                .map_err(|_| MicError::Failed("poisoned".into()))?;
            open.retain(|w| w.strong_count() > 0);
            open.push(Arc::downgrade(shared));
            open.len() == 1
        };
        if first {
            host.microphone(true);
        }
        Ok(())
    }

    pub(super) fn close(shared: &Arc<Shared>) {
        let last = match OPEN.lock() {
            Ok(mut open) => {
                open.retain(|w| {
                    w.strong_count() > 0 && !std::ptr::eq(w.as_ptr(), Arc::as_ptr(shared))
                });
                open.is_empty()
            }
            Err(_) => false,
        };
        if last {
            if let Some(host) = host() {
                host.microphone(false);
            }
        }
    }

    /// A recording of the app's microphone: open until `stop`.
    pub(super) fn start(
        shared: Arc<Shared>,
        stop: Arc<AtomicBool>,
    ) -> Result<JoinHandle<()>, MicError> {
        open(&shared)?;
        let held = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("microphone".into())
            .spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                close(&held);
            })
            .map_err(|e| {
                close(&shared);
                MicError::Failed(e.to_string())
            })
    }

    /// `samples` played by the app; `stop` ends them.
    pub(super) fn play(samples: &[f32], stop: &AtomicBool) -> Result<(), String> {
        let host =
            host().ok_or_else(|| "the app plays no sound for QuickAI's engine".to_string())?;
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::SeqCst) && !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                if stop.load(Ordering::SeqCst) {
                    host.stop_playing();
                }
            });
            let result = host.play(samples.to_vec());
            done.store(true, Ordering::SeqCst);
            result
        })
    }
}

#[cfg(target_os = "android")]
mod platform {
    use super::*;

    pub fn start(
        _: Option<&str>,
        shared: Arc<Shared>,
        stop: Arc<AtomicBool>,
    ) -> Result<JoinHandle<()>, MicError> {
        super::host::start(shared, stop)
    }

    /// The app records from the phone's own choice (its microphone, or a headset's).
    pub fn microphones() -> Vec<Microphone> {
        Vec::new()
    }

    pub fn play(samples: &[f32], stop: &AtomicBool) -> Result<(), String> {
        super::host::play(samples, stop)
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    all(feature = "voice", any(windows, target_os = "macos"))
)))]
mod platform {
    use super::*;

    pub fn start(
        _: Option<&str>,
        _: Arc<Shared>,
        _: Arc<AtomicBool>,
    ) -> Result<JoinHandle<()>, MicError> {
        Err(MicError::NoSoundSystem(
            "this build of QuickAI has no microphone".into(),
        ))
    }

    pub fn microphones() -> Vec<Microphone> {
        Vec::new()
    }

    pub fn play(_: &[f32], _: &AtomicBool) -> Result<(), String> {
        Err("this build of QuickAI cannot play sound".into())
    }
}

#[cfg(test)]
mod tests {
    /// With `QUICKAI_TEST_PLAY_SILENCE`, half a second of silence is played on this computer's own sound system (it
    /// is opened, given the samples and drained). Left out without it: a test machine has no speaker.
    #[test]
    fn silence_is_played_on_the_sound_system() {
        if std::env::var_os("QUICKAI_TEST_PLAY_SILENCE").is_none() {
            return;
        }
        let started = std::time::Instant::now();
        let silence = play_on(vec![0.0; RATE as usize / 2], false);
        while silence.finished().is_none() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "it never ended"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(silence.finished(), Some(Ok(())));
        assert!(
            started.elapsed() >= Duration::from_millis(400),
            "{:?}",
            started.elapsed()
        );
    }

    /// C232: a recording opened to be cleaned up gives what the cleaner made of it (a quiet sound brought up, in whole
    /// frames of 10 ms); one opened without gives its samples as they are.
    #[test]
    fn a_recording_is_cleaned_up_when_asked_and_given_as_it_is_otherwise() {
        let quiet: Vec<f32> = (0..RATE as usize * 2)
            .map(|i| (i as f32 * 0.05).sin() * 0.01 * ((i / 1600) % 2) as f32)
            .collect();
        // as much as was given (a debug build cleans slower than the sound comes)
        let take_all = |rec: Recording| {
            let mut got = Vec::new();
            let until = std::time::Instant::now() + Duration::from_secs(60);
            while got.len() < quiet.len() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
                got.extend(rec.take());
            }
            got
        };
        let plain = take_all(Recording::of_samples_cleaned(quiet.clone(), false));
        assert_eq!(&plain[..quiet.len()], &quiet[..]);
        let cleaned = take_all(Recording::of_samples_cleaned(quiet.clone(), true));
        assert!(
            cleaned.len() >= quiet.len() - 160 && cleaned.len() % 160 == 0,
            "{}",
            cleaned.len()
        );
        assert_ne!(&cleaned[..quiet.len() - 160], &quiet[..quiet.len() - 160]);
    }

    /// A recording played back ends by itself, or at once when stopped.
    #[test]
    fn a_recording_is_played_back_to_its_end_or_stopped() {
        let started = std::time::Instant::now();
        let short = play_on(vec![0.0; RATE as usize / 5], true);
        while short.finished().is_none() {
            assert!(started.elapsed() < Duration::from_secs(5), "it never ended");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(short.finished(), Some(Ok(())));
        assert!(
            started.elapsed() >= Duration::from_millis(150),
            "it lasts as long as the sound"
        );
        let long = play_on(vec![0.0; RATE as usize * 60], true);
        assert_eq!(long.finished(), None);
        long.stop();
        let stopped = std::time::Instant::now();
        while long.finished().is_none() {
            assert!(
                stopped.elapsed() < Duration::from_secs(2),
                "it did not stop"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    use super::*;

    #[test]
    fn samples_of_another_rate_and_two_channels_come_out_at_16_khz_mono() {
        // a second of a 440 Hz tone at 48 kHz in stereo, given in odd pieces
        let tone: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let s = (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5;
                [s, s]
            })
            .collect();
        let mut r = Resampler::new(48_000, 2);
        let mut out = Vec::new();
        for piece in tone.chunks(1234) {
            r.push(piece, &mut out);
        }
        assert!((out.len() as i64 - 16_000).abs() <= 2, "{}", out.len());
        // still a tone of about the same loudness (the box filter takes a little off)
        let rms = (out.iter().map(|x| x * x).sum::<f32>() / out.len() as f32).sqrt();
        assert!((0.3..0.36).contains(&rms), "{rms}");
        // 16 kHz mono goes through as it is
        let mut same = Resampler::new(16_000, 1);
        let mut out = Vec::new();
        same.push(&[0.1, 0.2, 0.3], &mut out);
        assert_eq!(out, [0.1, 0.2, 0.3]);
    }

    #[test]
    fn a_wav_file_is_read_as_16_khz_mono() {
        let path = std::env::temp_dir().join(format!("quickai-mic-{}.wav", std::process::id()));
        let pcm: Vec<i16> = (0..8_000).map(|i| ((i % 100) as i16 - 50) * 100).collect();
        let mut wav = Vec::new();
        let data_len = (pcm.len() * 2) as u32;
        wav.extend(b"RIFF");
        wav.extend((36 + data_len).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(8_000u32.to_le_bytes());
        wav.extend(16_000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(data_len.to_le_bytes());
        for s in &pcm {
            wav.extend(s.to_le_bytes());
        }
        std::fs::write(&path, wav).unwrap();
        let samples = fake::read_wav(&path).unwrap();
        // a second at 8 kHz is a second at 16 kHz
        assert!(
            (samples.len() as i64 - 16_000).abs() <= 2,
            "{}",
            samples.len()
        );
        assert!(fake::read_wav(&std::env::temp_dir()).is_err());
        let _ = std::fs::remove_file(&path);
    }

    /// The app's microphone (Android, `host`): opened with the first recording and closed with the last, its samples
    /// given to every recording open, a failure said to them, and a recording played by the app and stopped.
    #[test]
    fn the_apps_microphone_is_opened_for_the_recordings_and_closed_after_the_last() {
        use super::host::{self, Host};
        #[derive(Default)]
        struct App {
            said: Mutex<Vec<String>>,
            stopped: AtomicBool,
        }
        impl Host for App {
            fn microphone(&self, open: bool) {
                self.said
                    .lock()
                    .unwrap()
                    .push(if open { "open" } else { "close" }.into());
            }
            fn play(&self, samples: Vec<f32>) -> Result<(), String> {
                self.said
                    .lock()
                    .unwrap()
                    .push(format!("play {}", samples.len()));
                while !self.stopped.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(())
            }
            fn stop_playing(&self) {
                self.stopped.store(true, Ordering::SeqCst);
            }
        }
        let app = Arc::new(App::default());
        host::attach(app.clone());
        let recording = |shared: &Arc<Shared>| {
            let stop = Arc::new(AtomicBool::new(false));
            let worker = host::start(Arc::clone(shared), Arc::clone(&stop)).unwrap();
            Recording {
                shared: Arc::clone(shared),
                stop,
                worker: Some(worker),
            }
        };
        let (a, b) = (Arc::new(Shared::default()), Arc::new(Shared::default()));
        let first = recording(&a);
        let second = recording(&b);
        assert!(host::listening());
        host::give(&[0.5; 160]);
        assert_eq!((first.take().len(), second.take().len()), (160, 160));
        assert!(first.heard_sound());
        drop(first);
        host::give(&[0.25; 80]);
        assert_eq!(second.take().len(), 80);
        host::fail(MicError::Blocked("the person said no".into()));
        assert_eq!(
            second.error(),
            Some(MicError::Blocked("the person said no".into()))
        );
        drop(second);
        assert!(!host::listening());
        assert_eq!(*app.said.lock().unwrap(), ["open", "close"]);

        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                stop.store(true, Ordering::SeqCst);
            });
            assert_eq!(host::play(&[0.0; 32], &stop), Ok(()));
        });
        assert_eq!(
            app.said.lock().unwrap().last().map(String::as_str),
            Some("play 32")
        );
    }
}
