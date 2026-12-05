//! What the microphone hears, cleaned up (C232): the low hum cut, steady noise lowered, a quiet voice brought up to an
//! even level, and the answer QuickAI is reading taken out of it (echo cancellation), so that the wake word is heard
//! from a quiet microphone and over an answer, and a question is not cut short. It is sonora, WebRTC's audio processing
//! ported to Rust (AEC3, its noise suppression and gain, BSD-3-Clause), on 10 ms frames at 16 kHz.
//!
//! - What QuickAI reads aloud is played by quickai-voice, which says what its sound device plays (`monitor on`, 0.4.0 and
//!   later; `engine`): that comes here (`played`), as it is played, and each frame of the microphone is cleaned
//!   against what was played at the time. With an older quickai-voice, or a reader of another kind, nothing comes, and
//!   the rest of the cleaning goes on.
//! - The gain is off while something plays (it would raise what is left of the answer with the voice), and on again a
//!   moment after.
//! - It is a choice (Settings › Voice, on by default), and only a help: when sonora cannot be set up or fails, the
//!   microphone is used as it is, and `failed` says why.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sonora::config::{AdaptiveDigital, EchoCanceller, GainController2, NoiseSuppression};
use sonora::{AudioProcessing, Config, StreamConfig};

use super::RATE;

/// The frames sonora takes: 10 ms.
const FRAME: usize = (RATE / 100) as usize;
/// What was played and not taken within this long is not an echo the microphone can still hear (nothing records, or
/// it came late): it is dropped, so that what is taken stays in step with what is heard.
const STALE: Duration = Duration::from_millis(500);
/// How long after the last sound played the gain is on again.
const PLAYING_FOR: Duration = Duration::from_millis(800);

static ENABLED: AtomicBool = AtomicBool::new(true);
/// quickai-voice says what it plays (it answered `monitor on`).
static MONITORED: AtomicBool = AtomicBool::new(false);
static FAILED: Mutex<Option<String>> = Mutex::new(None);
static PLAYED: Mutex<Played> = Mutex::new(Played::new());

/// The person's choice (Settings › Voice): recordings opened from now on are cleaned, or not.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::SeqCst);
    if !on {
        if let Ok(mut p) = PLAYED.lock() {
            p.chunks.clear();
        }
    }
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

/// Why the cleaning stopped working (the microphone is used as it is since), if it did.
pub fn failed() -> Option<String> {
    FAILED.lock().ok().and_then(|f| f.clone())
}

fn fail(why: String) {
    if let Ok(mut f) = FAILED.lock() {
        f.get_or_insert(why);
    }
}

/// quickai-voice says what it plays, or stopped saying it.
pub fn set_monitored(on: bool) {
    MONITORED.store(on, Ordering::SeqCst);
}

/// The answer read aloud is taken out of what the microphone hears: the cleaning is on and works, and quickai-voice says
/// what it plays. (The wake word then needs no stricter hearing over an answer.)
pub fn cancels_echo() -> bool {
    enabled() && failed().is_none() && MONITORED.load(Ordering::SeqCst)
}

/// What was played, as it came: chunks with when they came, the first of them partly taken.
struct Played {
    chunks: VecDeque<(Instant, Vec<f32>)>,
    /// How much of the first chunk was taken.
    taken: usize,
    /// When the last chunk that was not silence came.
    last_sound: Option<Instant>,
}

impl Played {
    const fn new() -> Played {
        Played {
            chunks: VecDeque::new(),
            taken: 0,
            last_sound: None,
        }
    }

    fn drop_stale(&mut self, now: Instant) {
        while self
            .chunks
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > STALE)
        {
            self.chunks.pop_front();
            self.taken = 0;
        }
    }

    fn push(&mut self, samples: Vec<f32>, now: Instant) {
        self.drop_stale(now);
        if samples.iter().any(|s| s.abs() > 1e-4) {
            self.last_sound = Some(now);
        }
        self.chunks.push_back((now, samples));
    }

    /// The next `n` samples of what was played, silence where nothing was.
    fn take(&mut self, n: usize, now: Instant) -> Vec<f32> {
        self.drop_stale(now);
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let Some((_, chunk)) = self.chunks.front() else {
                break;
            };
            let k = (n - out.len()).min(chunk.len() - self.taken);
            out.extend_from_slice(&chunk[self.taken..self.taken + k]);
            self.taken += k;
            if self.taken >= chunk.len() {
                self.chunks.pop_front();
                self.taken = 0;
            }
        }
        out.resize(n, 0.0);
        out
    }

    fn playing(&self, now: Instant) -> bool {
        self.last_sound
            .is_some_and(|at| now.duration_since(at) < PLAYING_FOR)
    }
}

/// What quickai-voice played (16 kHz, mono, -1 to 1), as it plays it.
pub fn played(samples: Vec<f32>) {
    if !enabled() || samples.is_empty() {
        return;
    }
    if let Ok(mut p) = PLAYED.lock() {
        p.push(samples, Instant::now());
    }
}

/// `played`, from quickai-voice's line: 16-bit little-endian samples, as base64.
pub fn played_base64(text: &str) {
    use base64::Engine as _;
    if !enabled() {
        return;
    }
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(text) {
        played(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
                .collect(),
        );
    }
}

fn config(gain: bool) -> Config {
    Config {
        echo_canceller: Some(EchoCanceller::default()),
        noise_suppression: Some(NoiseSuppression::default()),
        gain_controller2: gain.then(|| GainController2 {
            adaptive_digital: Some(AdaptiveDigital::default()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Cleans one recording's samples as they come.
pub struct Cleaner {
    apm: AudioProcessing,
    /// Samples not yet a whole frame.
    pending: Vec<f32>,
    gain: bool,
}

impl Cleaner {
    /// A cleaner, or `None` (and `failed` says why) when sonora could not be set up.
    pub fn new() -> Option<Cleaner> {
        let built = catch_unwind(|| {
            AudioProcessing::builder()
                .config(config(true))
                .capture_config(StreamConfig::new(RATE, 1))
                .render_config(StreamConfig::new(RATE, 1))
                .build()
        });
        match built {
            Ok(apm) => Some(Cleaner {
                apm,
                pending: Vec::with_capacity(FRAME * 4),
                gain: true,
            }),
            Err(_) => {
                fail("the audio processing could not be set up".into());
                None
            }
        }
    }

    /// `samples` of the microphone, cleaned against what was played meanwhile; a whole number of frames comes out (the
    /// rest waits for the next samples). `None` when the cleaning failed: the microphone is to be used as it is.
    pub fn clean(&mut self, samples: &[f32]) -> Option<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let frames = self.pending.len() / FRAME;
        if frames == 0 {
            return Some(Vec::new());
        }
        let now = Instant::now();
        let (played, playing) = match PLAYED.lock() {
            Ok(mut p) => (p.take(frames * FRAME, now), p.playing(now)),
            Err(_) => (vec![0.0; frames * FRAME], false),
        };
        let out = self.process(frames, &played, !playing);
        self.pending.drain(..frames * FRAME);
        out
    }

    /// Cleans the first `frames` frames of `pending` against `played` (as long), with the gain on or off.
    fn process(&mut self, frames: usize, played: &[f32], gain: bool) -> Option<Vec<f32>> {
        let result = catch_unwind(AssertUnwindSafe(|| -> Result<Vec<f32>, String> {
            if gain != self.gain {
                self.apm.apply_config(config(gain));
                self.gain = gain;
            }
            let mut out = vec![0.0f32; frames * FRAME];
            let mut sink = [0.0f32; FRAME];
            for k in 0..frames {
                let span = k * FRAME..(k + 1) * FRAME;
                self.apm
                    .process_render_f32(&[&played[span.clone()]], &mut [&mut sink])
                    .map_err(|e| format!("{e:?}"))?;
                self.apm
                    .process_capture_f32(&[&self.pending[span.clone()]], &mut [&mut out[span]])
                    .map_err(|e| format!("{e:?}"))?;
            }
            Ok(out)
        }));
        match result {
            Ok(Ok(out)) => Some(out),
            Ok(Err(why)) => {
                fail(format!("the audio processing failed: {why}"));
                None
            }
            Err(_) => {
                fail("the audio processing failed".into());
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|x| x * x).sum::<f32>() / v.len().max(1) as f32).sqrt()
    }

    /// Noise shaped a little like a voice (louder low down), `secs` long.
    fn sound(secs: f32, seed: u32, amplitude: f32) -> Vec<f32> {
        let mut s = seed;
        let mut y = 0.0f32;
        (0..(secs * RATE as f32) as usize)
            .map(|i| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let white = (s >> 9) as f32 / (1u32 << 23) as f32 - 0.5;
                y = 0.7 * y + 0.3 * white;
                // syllables: four a second
                let syllable = ((i as f32 / RATE as f32 * 4.0 * std::f32::consts::PI).sin()).abs();
                y * amplitude * syllable
            })
            .collect()
    }

    /// What a room does to what is played: 60 ms later, with a reflection, a little quieter.
    fn room(played: &[f32]) -> Vec<f32> {
        let d = RATE as usize * 60 / 1000;
        let r = RATE as usize * 23 / 1000;
        (0..played.len())
            .map(|i| {
                let direct = if i >= d { played[i - d] * 0.6 } else { 0.0 };
                let reflected = if i >= d + r {
                    played[i - d - r] * -0.25
                } else {
                    0.0
                };
                direct + reflected
            })
            .collect()
    }

    /// C232: the answer played, heard back by the microphone, is taken out of it once the canceller has settled; what
    /// the microphone hears is kept as long as it is given (whole frames of it).
    #[test]
    fn p3_i84_what_was_played_is_taken_out_of_what_the_microphone_hears() {
        let played = sound(6.0, 1, 0.5);
        let mic = room(&played);
        let mut c = Cleaner::new().expect("sonora is set up");
        let mut out = Vec::new();
        for (m, p) in mic.chunks(FRAME * 2).zip(played.chunks(FRAME * 2)) {
            c.pending.extend_from_slice(m);
            let frames = c.pending.len() / FRAME;
            // the gain off, as while something plays
            out.extend(c.process(frames, &p[..frames * FRAME], false).unwrap());
            c.pending.drain(..frames * FRAME);
        }
        assert_eq!(out.len(), mic.len());
        let settled = 3 * RATE as usize..6 * RATE as usize;
        let removed = 20.0 * (rms(&mic[settled.clone()]) / rms(&out[settled]).max(1e-9)).log10();
        assert!(
            removed > 10.0,
            "only {removed:.1} dB of the echo was taken out"
        );
    }

    /// What was played is taken in order, as much as is asked, silence where nothing was; what came too long ago (no
    /// recording took it) is dropped; and it plays for a moment after the last sound.
    #[test]
    fn what_was_played_is_taken_in_step() {
        let t0 = Instant::now();
        let mut p = Played::new();
        assert_eq!(p.take(3, t0), vec![0.0; 3]);
        assert!(!p.playing(t0));
        p.push(vec![0.5, 0.25], t0);
        p.push(vec![0.125], t0);
        assert_eq!(p.take(2, t0), vec![0.5, 0.25]);
        assert_eq!(p.take(3, t0), vec![0.125, 0.0, 0.0]);
        assert!(p.playing(t0 + Duration::from_millis(500)));
        assert!(!p.playing(t0 + PLAYING_FOR));
        p.push(vec![0.75; 4], t0);
        assert_eq!(
            p.take(2, t0 + STALE + Duration::from_millis(1)),
            vec![0.0; 2]
        );
        // silence played does not make it play
        let mut q = Played::new();
        q.push(vec![0.0; 10], t0);
        assert!(!q.playing(t0));
    }

    /// What quickai-voice says it played (base64 of 16-bit samples) comes through as samples.
    #[test]
    fn the_voice_programs_line_is_read_as_samples() {
        use base64::Engine as _;
        let bytes: Vec<u8> = [16384i16, -16384, 0]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let line = base64::engine::general_purpose::STANDARD.encode(bytes);
        let mut p = Played::new();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&line)
            .unwrap();
        p.push(
            decoded
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
                .collect(),
            Instant::now(),
        );
        assert_eq!(p.take(3, Instant::now()), vec![0.5, -0.5, 0.0]);
    }

    /// A quiet voice comes out louder (the gain), and a cleaner works on any length of samples, a whole number of
    /// frames coming out.
    #[test]
    fn a_quiet_microphone_is_brought_up_and_any_length_is_taken() {
        let quiet = sound(4.0, 9, 0.02);
        let mut c = Cleaner::new().unwrap();
        let mut out = Vec::new();
        for piece in quiet.chunks(237) {
            out.extend(c.clean(piece).unwrap());
        }
        assert!(out.len() % FRAME == 0 && quiet.len() - out.len() < FRAME);
        let late = 2 * RATE as usize..out.len();
        assert!(
            rms(&out[late.clone()]) > rms(&quiet[late]),
            "the quiet voice was not brought up"
        );
    }
}
