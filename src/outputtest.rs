//! The output test, for before a rehearsal or show: a voice says "Lantern Output 1 Left" on the
//! left and "Lantern Output 2 Right" on the right, then one subwoofer test on both together. The
//! same sound as in Show Master's Checks tab. Made on a thread of its own: speaking takes a moment the first time.

use crate::audio::{Mixer, Voice};
use crate::speech;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

/// Loudest sample of the speech (-9 dBFS).
const SPEECH_PEAK: f32 = 0.355;
/// Average level of the noise (-20 dBFS); its peaks stay below about -8 dBFS.
const NOISE_RMS: f32 = 0.1;
const NOISE_SECS: f64 = 5.0;
const HIGH_CUT: f64 = 100.0;
/// Spoken before the noise.
const SUB_TEXT: &str = "This is a subwoofer test";

/// What to test.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    /// Both sides one after the other, then the subwoofer on both.
    All,
    /// Only one side says its name, over and over: 0 left, 1 right.
    One(usize),
}

/// What is heard from frame `at` on.
#[derive(Clone, Debug, PartialEq)]
struct Step {
    at: u64,
    text: String,
}

/// The sound, ready to play (interleaved stereo).
struct Made {
    audio: Vec<f32>,
    steps: Vec<Step>,
    rate: u32,
    problem: Option<String>,
}

struct Running {
    made: Made,
    voice: Arc<Voice>,
}

#[derive(Default)]
pub struct OutputTest {
    what: Option<What>,
    job: Option<Receiver<Made>>,
    running: Option<Running>,
}

impl OutputTest {
    /// `dir`: where the speech is kept, for every show. `mono`: there is only one output.
    pub fn start(&mut self, what: What, mono: bool, dir: Option<PathBuf>, mixer: &Mixer) {
        self.stop();
        let rate = mixer.rate();
        let (tx, rx) = mpsc::channel();
        let made = std::thread::Builder::new()
            .name("lantern-output-test".into())
            .spawn(move || {
                let _ = tx.send(make(what, mono, dir.as_deref(), rate));
            });
        if made.is_ok() {
            self.job = Some(rx);
            self.what = Some(what);
        }
    }

    pub fn stop(&mut self) {
        self.job = None;
        self.what = None;
        if let Some(r) = self.running.take() {
            r.voice.stop(0.05, r.made.rate);
        }
    }

    /// Call often. Gives what to tell the user, if something went wrong.
    pub fn update(&mut self, mixer: &Mixer) -> Option<String> {
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(mut made) => {
                    self.job = None;
                    let problem = made.problem.take();
                    self.running = Some(play(made, mixer));
                    return problem.map(|e| format!("Beeps instead of the spoken names ({e})"));
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.stop(),
            }
        }
        if self.running.as_ref().is_some_and(|r| r.voice.is_gone()) {
            match (self.what, self.running.take()) {
                (Some(What::One(_)), Some(r)) => self.running = Some(play(r.made, mixer)),
                _ => self.stop(),
            }
        }
        None
    }

    pub fn what(&self) -> Option<What> {
        self.what
    }

    /// What is heard now.
    pub fn now(&self) -> Option<&str> {
        self.what?;
        let Some(r) = &self.running else {
            return Some("Preparing the voice …");
        };
        let at = r.voice.played();
        let step = r.made.steps.iter().rev().find(|s| s.at <= at);
        step.or(r.made.steps.first()).map(|s| s.text.as_str())
    }
}

fn play(made: Made, mixer: &Mixer) -> Running {
    let voice = Voice::new(1.0, made.rate);
    voice.push(&made.audio);
    voice.finish();
    mixer.add(voice.clone());
    Running { made, voice }
}

fn make(what: What, mono: bool, dir: Option<&Path>, rate: u32) -> Made {
    let mut problem = None;
    let mut say = |text: &str| -> Option<Arc<[f32]>> {
        if problem.is_some() {
            return None; // One failed: the others would as well.
        }
        let r = dir
            .ok_or_else(|| "no folder for the speech".to_string())
            .and_then(|d| speech::clip(d, text, rate))
            .and_then(|a| ready_speech(a).ok_or_else(|| "the speech is silent".into()));
        r.map_err(|e| problem = Some(e)).ok()
    };
    let names: &[&str] = if mono {
        &["Lantern Output 1 Mono"]
    } else {
        &["Lantern Output 1 Left", "Lantern Output 2 Right"]
    };
    let mut audio = Vec::new();
    let mut steps = Vec::new();
    let gap = |s: f64| (s * f64::from(rate)) as usize;
    // How loud on the left and on the right.
    let add = |audio: &mut Vec<f32>, [l, r]: [f32; 2], sound: &[f32], after: usize| {
        audio.extend(sound.iter().flat_map(|s| [s * l, s * r]));
        audio.resize(audio.len() + after * 2, 0.0);
    };
    audio.resize(gap(0.1) * 2, 0.0);
    for (side, name) in names.iter().enumerate() {
        if matches!(what, What::One(s) if s != side) {
            continue;
        }
        steps.push(Step {
            at: audio.len() as u64 / 2,
            text: (*name).to_string(),
        });
        let spoken = say(name).unwrap_or_else(|| beeps(rate, side + 1));
        let on = match (mono, side) {
            // Mono is the middle between left and right: the same on both.
            (true, _) => [1.0, 1.0],
            (_, 0) => [1.0, 0.0],
            _ => [0.0, 1.0],
        };
        let after = if what == What::All { 0.5 } else { 1.0 };
        add(&mut audio, on, &spoken, gap(after));
    }
    if what == What::All {
        steps.push(Step {
            at: audio.len() as u64 / 2,
            text: if mono {
                "Subwoofer test".into()
            } else {
                "Subwoofer test: left and right".into()
            },
        });
        // The same bass from both sides adds up: together as loud as one alone.
        let on = if mono { [1.0; 2] } else { [0.5; 2] };
        let sub = say(SUB_TEXT).unwrap_or_else(|| beeps(rate, 1));
        add(&mut audio, on, &sub, gap(0.4));
        add(&mut audio, on, &brown_noise(rate, NOISE_SECS), gap(0.5));
    }
    Made {
        audio,
        steps,
        rate,
        problem,
    }
}

/// Speech from a file, made ready: no silence around it, always the same level.
fn ready_speech(mut audio: Vec<f32>) -> Option<Arc<[f32]>> {
    let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if !peak.is_finite() || peak < 1e-4 {
        return None;
    }
    let loud = |s: &f32| s.abs() > peak * 0.01;
    let end = audio.iter().rposition(loud)? + 1;
    let start = audio.iter().position(loud)?;
    audio.truncate(end);
    audio.drain(..start);
    audio.iter_mut().for_each(|s| *s *= SPEECH_PEAK / peak);
    Some(audio.into())
}

/// Short beeps, `count` of them: for a computer that cannot speak.
fn beeps(sample_rate: u32, count: usize) -> Arc<[f32]> {
    let sr = sample_rate.max(1) as f32;
    let (on, off) = ((sr * 0.12) as usize, (sr * 0.12) as usize);
    let edge = sr * 0.005;
    let mut out = Vec::new();
    for _ in 0..count {
        out.extend((0..on).map(|i| {
            let fade = (i.min(on - i) as f32 / edge).min(1.0);
            (i as f32 * 1000.0 * std::f32::consts::TAU / sr).sin() * 0.2 * fade
        }));
        out.extend(std::iter::repeat_n(0.0, off));
    }
    out.into()
}

/// Brown noise (falling 6 dB per octave) with a high cut at 100 Hz (24 dB per octave) and
/// nothing below about 20 Hz, where it would only move the cones.
fn brown_noise(sample_rate: u32, seconds: f64) -> Vec<f32> {
    use std::f64::consts::TAU;
    let sr = f64::from(sample_rate.max(1));
    let n = (seconds * sr) as usize;
    // Butterworth, fourth order: two second-order low passes.
    let w = TAU * HIGH_CUT / sr;
    let mut lows = [0.541_196_1, 1.306_563].map(|q: f64| Biquad::low_pass(w, q));
    let pole = (-TAU * 20.0 / sr).exp();
    let (mut seed, mut brown) = (0x2545_F491_4F6C_DD1D_u64, 0.0f64);
    let (mut hp_in, mut hp_out) = (0.0f64, 0.0f64);
    let settle = (sr * 0.5) as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n + settle {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let white = (seed >> 11) as f64 / (1u64 << 52) as f64 - 1.0;
        brown = brown * pole + white;
        let high = pole * (hp_out + brown - hp_in);
        (hp_in, hp_out) = (brown, high);
        let s = lows.iter_mut().fold(high, |s, f| f.next(s));
        if i >= settle {
            out.push(s);
        }
    }
    let rms = (out.iter().map(|s| s * s).sum::<f64>() / n.max(1) as f64).sqrt();
    let gain = f64::from(NOISE_RMS) / rms.max(1e-12);
    let edge = sr * 0.05;
    out.iter()
        .enumerate()
        .map(|(i, s)| {
            let fade = (i.min(n - i) as f64 / edge).min(1.0);
            (s * gain * fade).clamp(-0.6, 0.6) as f32
        })
        .collect()
}

struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    fn low_pass(w: f64, q: f64) -> Self {
        let (cos, alpha) = (w.cos(), w.sin() / (2.0 * q));
        let a0 = 1.0 + alpha;
        let b1 = (1.0 - cos) / a0;
        Self {
            b: [b1 / 2.0, b1, b1 / 2.0],
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            z: [0.0; 2],
        }
    }

    fn next(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn power(audio: &[f32], hz: f64) -> f64 {
        let w = std::f64::consts::TAU * hz / 48_000.0;
        // Averaged over short blocks: a single line of noise says little.
        audio
            .chunks_exact(9_600)
            .map(|b| {
                let (mut re, mut im) = (0.0, 0.0);
                for (i, s) in b.iter().enumerate() {
                    let win = (std::f64::consts::PI * i as f64 / 9_600.0).sin();
                    re += f64::from(*s) * win * (w * i as f64).cos();
                    im += f64::from(*s) * win * (w * i as f64).sin();
                }
                re * re + im * im
            })
            .sum::<f64>()
    }

    #[test]
    fn the_noise_is_brown_and_ends_at_100_hz() {
        let n = brown_noise(48_000, 20.0);
        let band = |hz: &[f64]| hz.iter().map(|h| power(&n, *h)).sum::<f64>() / hz.len() as f64;
        let db = |a: f64, b: f64| 10.0 * (a / b).log10();
        let at40 = band(&[36.0, 40.0, 44.0]);
        let at80 = band(&[75.0, 80.0, 85.0]);
        let at400 = band(&[390.0, 400.0, 410.0]);
        assert!((3.0..11.0).contains(&db(at40, at80)), "{}", db(at40, at80));
        assert!(db(at40, at400) > 50.0, "{}", db(at40, at400));
        assert!(n.iter().all(|s| s.abs() <= 0.6));
        assert_eq!((n[0], n.len()), (0.0, 960_000));
    }

    #[test]
    fn each_side_alone_then_the_subwoofer_on_both() {
        // No voice here: beeps.
        let m = make(What::All, false, None, 48_000);
        assert!(m.problem.is_some());
        let texts: Vec<&str> = m.steps.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Lantern Output 1 Left",
                "Lantern Output 2 Right",
                "Subwoofer test: left and right"
            ]
        );
        let (right, sub) = (m.steps[1].at as usize, m.steps[2].at as usize);
        assert!(m.audio.len() / 2 - sub > 5 * 48_000);
        for (i, f) in m.audio.chunks_exact(2).enumerate() {
            if i < sub {
                assert!(f[0] == 0.0 || i < right);
                assert!(f[1] == 0.0 || i >= right);
            } else {
                assert_eq!(f[0], f[1]);
            }
        }
        assert!(m.audio[(sub + 48_000) * 2..].iter().any(|s| s.abs() > 0.02));
        let one = make(What::One(1), false, None, 48_000);
        assert_eq!(one.steps.len(), 1);
        assert!(one.audio.chunks_exact(2).all(|f| f[0] == 0.0));
        assert!(one.audio.iter().any(|s| *s != 0.0));
        let mono = make(What::All, true, None, 48_000);
        assert_eq!(mono.steps.len(), 2);
        assert!(mono.audio.chunks_exact(2).all(|f| f[0] == f[1]));
    }

    #[test]
    fn speech_is_trimmed_and_levelled() {
        let mut a = vec![0.0; 1_000];
        a.extend([0.1, -0.05, 0.1]);
        a.extend([0.0; 500]);
        let s = ready_speech(a).unwrap();
        assert_eq!(s.len(), 3);
        assert!((s[0] - SPEECH_PEAK).abs() < 1e-6);
        assert!(ready_speech(vec![0.0; 100]).is_none());
    }
}
