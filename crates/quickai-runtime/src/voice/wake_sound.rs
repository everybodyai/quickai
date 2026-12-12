//! Recognising the wake word by its sound, from the person's own recordings of it. The wake word's model spells what it
//! hears in English, so it cannot learn a voice whose spellings it scatters (48 recordings of one person's "Sebastian":
//! 3 woke it, 5 with the spellings learnt by `wake_learn`). Comparing the sound itself does not depend on spelling.
//!
//! 12 mel-frequency cepstral coefficients and their slopes every 10 ms, and dynamic time warping of each recording
//! against any part of what is heard. It needs no model, knows no language, and works for this speaker only. The
//! check of what was written down after a wake (`wake_word::after_wake_word`) stays behind it.

use std::f32::consts::PI;

use super::RATE;

const WINDOW: usize = 400;
const HOP: usize = 160;
const FFT: usize = 512;
const MELS: usize = 32;
const CEPS: usize = 12;
const DIM: usize = 2 * CEPS;

/// One 10 ms step.
type Frame = [f32; DIM];

struct Tables {
    window: [f32; WINDOW],
    /// For each mel band: the first bin and the weights from there.
    bands: Vec<(usize, Vec<f32>)>,
    dct: [[f32; MELS]; CEPS],
}

fn tables() -> &'static Tables {
    static T: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mel = |f: f32| 2595.0 * (1.0 + f / 700.0).log10();
        let hz = |m: f32| 700.0 * (10f32.powf(m / 2595.0) - 1.0);
        let (lo, hi) = (mel(80.0), mel(7600.0));
        let point = |i: usize| {
            let m = lo + (hi - lo) * i as f32 / (MELS + 1) as f32;
            ((FFT + 1) as f32 * hz(m) / RATE as f32).floor() as usize
        };
        let bands = (0..MELS)
            .map(|i| {
                let (a, b, c) = (point(i), point(i + 1), point(i + 2));
                let weights = (a..c.max(a + 1))
                    .map(|k| {
                        if k < b {
                            (k - a) as f32 / (b - a).max(1) as f32
                        } else {
                            (c.max(k) - k) as f32 / (c.max(b + 1) - b) as f32
                        }
                    })
                    .collect();
                (a, weights)
            })
            .collect();
        let mut window = [0.0; WINDOW];
        for (n, w) in window.iter_mut().enumerate() {
            *w = 0.54 - 0.46 * (2.0 * PI * n as f32 / (WINDOW - 1) as f32).cos();
        }
        let mut dct = [[0.0; MELS]; CEPS];
        for (q, row) in dct.iter_mut().enumerate() {
            for (n, v) in row.iter_mut().enumerate() {
                *v = (PI * (q + 1) as f32 * (2 * n + 1) as f32 / (2 * MELS) as f32).cos();
            }
        }
        Tables { window, bands, dct }
    })
}

/// In-place radix-2 FFT of `FFT` points.
fn fft(re: &mut [f32; FFT], im: &mut [f32; FFT]) {
    let bits = FFT.trailing_zeros();
    for i in 0..FFT {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= FFT {
        let angle = -2.0 * PI / len as f32;
        for start in (0..FFT).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (angle * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                re[a] += tr;
                im[a] += ti;
            }
        }
        len *= 2;
    }
}

/// Sound into frames, as it comes. A frame needs the two after it.
#[derive(Default)]
struct Features {
    samples: Vec<f32>,
    last: f32,
    ceps: Vec<[f32; CEPS]>,
}

impl Features {
    fn push(&mut self, new: &[f32]) -> Vec<Frame> {
        for &s in new {
            self.samples.push(s - 0.97 * self.last);
            self.last = s;
        }
        let mut out = Vec::new();
        while self.samples.len() >= WINDOW {
            let c = cepstrum(&self.samples[..WINDOW]);
            self.samples.drain(..HOP);
            if self.ceps.is_empty() {
                self.ceps.extend([c; 2]);
            }
            self.ceps.push(c);
            out.extend(self.frame());
        }
        out
    }

    /// The last two frames, with nothing after them.
    fn finish(mut self) -> Vec<Frame> {
        let Some(&c) = self.ceps.last() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for _ in 0..2 {
            self.ceps.push(c);
            out.extend(self.frame());
        }
        out
    }

    fn frame(&mut self) -> Option<Frame> {
        if self.ceps.len() < 5 {
            return None;
        }
        let c = &self.ceps;
        let mut f = [0.0; DIM];
        for k in 0..CEPS {
            f[k] = c[2][k];
            f[CEPS + k] = 3.0 * ((c[3][k] - c[1][k]) / 10.0 + (c[4][k] - c[0][k]) / 5.0);
        }
        self.ceps.remove(0);
        Some(f)
    }
}

fn cepstrum(samples: &[f32]) -> [f32; CEPS] {
    let t = tables();
    let (mut re, mut im) = ([0.0; FFT], [0.0; FFT]);
    for (k, (s, w)) in samples.iter().zip(&t.window).enumerate() {
        re[k] = s * w;
    }
    fft(&mut re, &mut im);
    let mut mel = [0.0; MELS];
    for (m, (first, weights)) in mel.iter_mut().zip(&t.bands) {
        let energy: f32 = weights
            .iter()
            .enumerate()
            .map(|(i, w)| w * (re[first + i].powi(2) + im[first + i].powi(2)))
            .sum();
        *m = (energy + 1e-8).ln();
    }
    let mut out = [0.0; CEPS];
    for (o, row) in out.iter_mut().zip(&t.dct) {
        *o = row.iter().zip(&mel).map(|(a, b)| a * b).sum();
    }
    out
}

fn features(samples: &[f32]) -> Vec<Frame> {
    let mut f = Features::default();
    let mut out = f.push(samples);
    out.extend(f.finish());
    out
}

/// The part of a recording that holds the word, with a little around it;
/// `None` when it holds no word (silence, a click, a whole sentence).
pub fn word_in(samples: &[f32]) -> Option<&[f32]> {
    let block = RATE as usize / 50;
    let levels: Vec<f32> = samples
        .chunks_exact(block)
        .map(|f| (f.iter().map(|x| x * x).sum::<f32>() / block as f32).sqrt())
        .collect();
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = *sorted.get(sorted.len() / 10)?;
    let peak = *sorted.last()?;
    if peak < 0.01 || peak < floor * 3.0 {
        return None;
    }
    let loud = floor + (peak - floor) * 0.12;
    let first = levels.iter().position(|l| *l > loud)?;
    let last = levels.iter().rposition(|l| *l > loud)?;
    let seconds = (last + 1 - first) as f32 / 50.0;
    if !(0.2..2.0).contains(&seconds) {
        return None;
    }
    let pad = block * 5 / 2;
    Some(
        &samples
            [(first * block).saturating_sub(pad)..((last + 1) * block + pad).min(samples.len())],
    )
}

/// A distance below this may be the word. Measured on 48 recordings of one person from three sittings (2026-12-12): the
/// word said in another sitting came to 0.34 to 0.47 (the medians), unlike speech to 0.57 and more. Words that sound
/// like it, in the same voice, come nearer (0.32 and more), so what is not `sure` must be checked by the speech model.
const THRESHOLD: f32 = 0.50;

/// How the person says the word.
#[derive(Clone)]
pub struct Voice {
    mean: Frame,
    scale: Frame,
    /// The recordings, each frame of length one.
    templates: Vec<Vec<Frame>>,
    /// A distance below this is the word.
    pub threshold: f32,
    /// A distance below this is it surely.
    pub sure: f32,
    /// How many of the recordings the others recognise.
    pub recognised: usize,
    /// For each recording given to `learn`, in its order, how near the nearest of the others came to it; `None` for
    /// one too short to be used. Far from all the others, a recording may be cut short or another word.
    pub nearest: Vec<Option<f32>>,
}

impl Voice {
    /// The least recordings it takes.
    pub const LEAST: usize = 4;

    /// Learn from recordings of the word, each trimmed by [`word_in`].
    pub fn learn(words: &[Vec<f32>]) -> Option<Voice> {
        let used: Vec<(usize, Vec<Frame>)> = words
            .iter()
            .enumerate()
            .map(|(i, w)| (i, features(w)))
            .filter(|(_, f)| f.len() >= 15)
            .collect();
        let raw: Vec<&Vec<Frame>> = used.iter().map(|(_, f)| f).collect();
        if raw.len() < Self::LEAST {
            return None;
        }
        let n = raw.iter().map(|f| f.len()).sum::<usize>() as f32;
        let (mut mean, mut scale) = ([0.0; DIM], [0.0; DIM]);
        for f in raw.iter().copied().flatten() {
            for k in 0..DIM {
                mean[k] += f[k] / n;
            }
        }
        for f in raw.iter().copied().flatten() {
            for k in 0..DIM {
                scale[k] += (f[k] - mean[k]).powi(2) / n;
            }
        }
        for s in &mut scale {
            *s = 1.0 / (s.sqrt() + 1e-6);
        }
        let mut v = Voice {
            mean,
            scale,
            templates: Vec::new(),
            threshold: 0.0,
            sure: 0.0,
            recognised: 0,
            nearest: vec![None; words.len()],
        };
        v.templates = raw
            .iter()
            .map(|f| f.iter().map(|x| v.normal(x)).collect())
            .collect();
        // how alike the recordings are, each compared with the others
        let mut alike: Vec<f32> = (0..v.templates.len())
            .map(|j| {
                (0..v.templates.len())
                    .filter(|i| *i != j)
                    .map(|i| distance(&v.templates[i], &v.templates[j]))
                    .fold(f32::INFINITY, f32::min)
            })
            .collect();
        for ((i, _), d) in used.iter().zip(&alike) {
            v.nearest[*i] = Some(*d);
        }
        alike.sort_by(f32::total_cmp);
        // Not learnt from `alike`: recordings made in one sitting are more alike than what is said another day, and a
        // threshold taken from them misses the word then (`THRESHOLD`). Only what counts as sure is.
        v.threshold = THRESHOLD;
        v.sure = alike[(alike.len() - 1) / 2].clamp(0.20, 0.30);
        v.recognised = alike.iter().filter(|d| **d < v.threshold).count();
        Some(v)
    }

    pub fn recordings(&self) -> usize {
        self.templates.len()
    }

    fn normal(&self, f: &Frame) -> Frame {
        let mut out = [0.0; DIM];
        for k in 0..DIM {
            out[k] = (f[k] - self.mean[k]) * self.scale[k];
        }
        let length = out.iter().map(|x| x * x).sum::<f32>().sqrt() + 1e-9;
        out.map(|x| x / length)
    }

    /// The threshold at `sensitivity`, 0 (seldom by mistake) to 1 (easily): 0.44 to 0.56.
    pub fn threshold_at(&self, sensitivity: f32) -> f32 {
        self.threshold + (sensitivity.clamp(0.0, 1.0) - 0.5) * 0.12
    }
}

fn apart(a: &Frame, b: &Frame) -> f32 {
    1.0 - a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>()
}

/// Saying it slower or faster than the recording costs a little.
const SLOWER: f32 = 0.12;
const FASTER: f32 = 0.06;

/// One recording being compared with the sound as it comes.
struct Warp {
    /// The cost of having come to each frame of the recording, now, one step
    /// ago and two.
    now: Vec<f32>,
    before: Vec<f32>,
    earlier: Vec<f32>,
}

impl Warp {
    fn new(n: usize) -> Warp {
        let none = vec![f32::INFINITY; n];
        Warp {
            now: none.clone(),
            before: none.clone(),
            earlier: none,
        }
    }

    /// The mean distance if the word ended here.
    fn push(&mut self, template: &[Frame], frame: &Frame) -> f32 {
        std::mem::swap(&mut self.earlier, &mut self.before);
        std::mem::swap(&mut self.before, &mut self.now);
        self.now[0] = apart(&template[0], frame);
        for i in 1..template.len() {
            let best = (self.now[i - 1] + SLOWER)
                .min(self.before[i - 1])
                .min(self.earlier[i - 1] + FASTER);
            self.now[i] = if best.is_finite() {
                best + apart(&template[i], frame)
            } else {
                best
            };
        }
        self.now[template.len() - 1] / template.len() as f32
    }
}

/// How unlike `template` the part of `sound` most like it is.
fn distance(template: &[Frame], sound: &[Frame]) -> f32 {
    let mut w = Warp::new(template.len());
    sound
        .iter()
        .map(|f| w.push(template, f))
        .fold(f32::INFINITY, f32::min)
}

/// Listens for the word in sound as it comes.
pub struct Matcher {
    voice: Voice,
    features: Features,
    warps: Vec<Warp>,
    frames: usize,
    /// The best match so far that is close enough: its distance and frame.
    found: Option<(f32, usize)>,
    /// The closest anything came since the last reset.
    pub closest: f32,
}

/// A match is given once nothing better came for this many frames.
const SETTLED: usize = 12;

impl Matcher {
    pub fn new(voice: Voice) -> Matcher {
        let mut m = Matcher {
            voice,
            features: Features::default(),
            warps: Vec::new(),
            frames: 0,
            found: None,
            closest: f32::INFINITY,
        };
        m.reset();
        m
    }

    pub fn voice(&self) -> &Voice {
        &self.voice
    }

    /// Begin a new stretch of sound.
    pub fn reset(&mut self) {
        self.features = Features::default();
        self.warps = self
            .voice
            .templates
            .iter()
            .map(|t| Warp::new(t.len()))
            .collect();
        self.frames = 0;
        self.found = None;
        self.closest = f32::INFINITY;
    }

    /// The word in `new`: its distance, and the second of the stretch at
    /// which it ended.
    pub fn push(&mut self, new: &[f32], threshold: f32) -> Option<(f32, f64)> {
        let mut woke = None;
        for f in self.features.push(new) {
            let f = self.voice.normal(&f);
            let d = self
                .warps
                .iter_mut()
                .zip(&self.voice.templates)
                .map(|(w, t)| w.push(t, &f))
                .fold(f32::INFINITY, f32::min);
            self.frames += 1;
            self.closest = self.closest.min(d);
            if d < threshold && self.found.is_none_or(|(best, _)| d < best) {
                self.found = Some((d, self.frames));
            }
            let settled = self.found.filter(|(_, at)| self.frames >= at + SETTLED);
            if let Some((best, at)) = settled {
                woke = woke.or(Some((best, at as f64 * HOP as f64 / f64::from(RATE))));
                self.found = None;
                // its end must not match again
                for (w, t) in self.warps.iter_mut().zip(&self.voice.templates) {
                    *w = Warp::new(t.len());
                }
            }
        }
        woke
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A made-up word: tones that glide, `pace` times as long.
    pub(crate) fn word(glides: &[(f32, f32)], pace: f32, loud: f32) -> Vec<f32> {
        let mut out = Vec::new();
        let mut phase = 0.0f32;
        for (from, to) in glides {
            let n = (RATE as f32 * 0.16 * pace) as usize;
            for i in 0..n {
                let f = from + (to - from) * i as f32 / n as f32;
                phase += 2.0 * PI * f / RATE as f32;
                // a few harmonics, so that there is something in every band
                let s: f32 = (1..6).map(|h| (phase * h as f32).sin() / h as f32).sum();
                out.push(loud * s);
            }
        }
        out
    }

    pub(crate) fn noise(n: usize, level: f32) -> Vec<f32> {
        let mut x = 12345u32;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                level * ((x >> 16) as f32 / 32768.0 - 1.0)
            })
            .collect()
    }

    pub(crate) const IT: [(f32, f32); 3] = [(300.0, 700.0), (700.0, 250.0), (250.0, 900.0)];
    pub(crate) const OTHER: [(f32, f32); 3] = [(900.0, 400.0), (400.0, 420.0), (420.0, 180.0)];

    #[test]
    fn the_word_is_found_where_it_is_and_other_sound_is_not_it() {
        let said: Vec<Vec<f32>> = [0.9, 0.95, 1.0, 1.05, 1.12]
            .iter()
            .map(|p| word(&IT, *p, 0.2))
            .collect();
        assert!(Voice::learn(&said[..3]).is_none(), "too few");
        let voice = Voice::learn(&said).unwrap();
        assert_eq!(voice.recognised, 5);
        assert!(voice.sure < voice.threshold);
        let t = voice.threshold;
        let mut m = Matcher::new(voice);
        // quieter, at another pace, after and before other sound
        let mut sound = noise(8000, 0.002);
        sound.extend(word(&OTHER, 1.0, 0.2));
        let at = sound.len() as f64 / 16000.0;
        sound.extend(word(&IT, 1.02, 0.1));
        let end = sound.len() as f64 / 16000.0;
        sound.extend(noise(8000, 0.002));
        let hits: Vec<(f32, f64)> = sound.chunks(700).filter_map(|c| m.push(c, t)).collect();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(
            hits[0].1 > at && (hits[0].1 - end).abs() < 0.15,
            "{hits:?} {end}"
        );
        m.reset();
        let other: Vec<f32> = [word(&OTHER, 1.0, 0.2), noise(8000, 0.002)].concat();
        assert!(other.chunks(700).all(|c| m.push(c, t).is_none()));
        assert!(m.closest > t);
    }

    #[test]
    fn a_word_is_cut_out_of_its_recording() {
        let mut r = noise(8000, 0.002);
        r.extend(word(&IT, 1.0, 0.2));
        r.extend(noise(8000, 0.002));
        let w = word_in(&r).unwrap();
        let seconds = w.len() as f32 / 16000.0;
        assert!((0.48..0.65).contains(&seconds), "{seconds}");
        assert!(word_in(&noise(16000, 0.002)).is_none());
        assert!(word_in(&[]).is_none());
        assert!(
            word_in(&word(&[(200.0, 300.0); 20], 1.0, 0.2)).is_none(),
            "too long"
        );
    }

    /// How near the nearest other came is told for each recording given, in its order; one too short is not used, and
    /// another word is far from all the others.
    #[test]
    fn each_recording_says_how_near_the_others_came() {
        let mut said: Vec<Vec<f32>> = [0.9, 0.95, 1.0, 1.05]
            .iter()
            .map(|p| word(&IT, *p, 0.2))
            .collect();
        said.insert(1, vec![0.1; 800]);
        said.push(word(&OTHER, 1.0, 0.2));
        let voice = Voice::learn(&said).unwrap();
        assert_eq!(voice.recordings(), 5);
        assert_eq!(voice.nearest.len(), 6);
        assert_eq!(voice.nearest[1], None, "too short to be used");
        let near = |i: usize| voice.nearest[i].unwrap();
        for i in [0, 2, 3, 4] {
            assert!(near(i) < voice.threshold, "{i}: {}", near(i));
        }
        assert!(near(5) > voice.threshold, "{}", near(5));
        assert_eq!(voice.recognised, 4);
    }
}
