//! Sound out: one mixer plays the videos' sound (and a test tone) on the
//! chosen device and channels, fades voices in and out, measures the level
//! and hands a copy of the mix to NDI.
//!
//! The mixer works in stereo at the output's sample rate. While no device asks
//! for sound (switched off, failed, still opening, stalled) a clock thread
//! keeps it running, so videos still play in sync and NDI still gets the sound.
//!
//! Everything that asks the sound system runs on one thread of its own, which
//! also owns the stream: when the system stalls (an interface unplugged and
//! plugged in again), the window and the show go on. The window leaves what it
//! wants on a desk (the latest wins) and reads there how it went.

use crate::show::AudioCfg;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Sample rates offered in the settings (those the device supports).
pub const RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];
const FALLBACK_RATE: u32 = 48_000;
/// The device asked for no sound for this long: the clock thread takes over until it does.
const TAKE_OVER: Duration = Duration::from_millis(400);
/// No sound asked for this long (after `SETTLE`): the device is gone.
const GONE: Duration = Duration::from_millis(1500);
const SETTLE: Duration = Duration::from_secs(2);
/// Opening may take this long before it counts as a problem.
const PATIENCE: Duration = Duration::from_secs(5);

/// One sound playing: interleaved stereo samples written by a producer
/// (the video's decoder), a gain that ramps, and how much has been played.
pub struct Voice {
    /// Its samples are at this rate (the device may open at another one meanwhile).
    rate: u32,
    buf: Mutex<VecDeque<f32>>,
    ramp: Mutex<Ramp>,
    played: AtomicU64,
    /// The producer has written everything.
    pub eof: AtomicBool,
    /// Fades to silence, then leaves the mixer.
    stopping: AtomicBool,
    gone: AtomicBool,
    /// Paused: fades out quickly, then takes nothing and the clock stands.
    paused: AtomicBool,
}

#[derive(Clone, Copy)]
struct Ramp {
    gain: f32,
    target: f32,
    /// Change per frame.
    step: f32,
    /// Pause fader (1 = playing, 0 = paused), multiplied with the gain.
    hold: f32,
    /// Between the first two frames waiting (only when the rates differ).
    at: f64,
}

/// Pause and resume fade within this, so there is no click.
const HOLD_SECS: f32 = 0.03;

impl Voice {
    pub fn new(gain: f32, rate: u32) -> Arc<Voice> {
        Arc::new(Voice {
            rate: rate.max(1),
            buf: Mutex::new(VecDeque::new()),
            ramp: Mutex::new(Ramp {
                gain,
                target: gain,
                step: 1.0,
                hold: 1.0,
                at: 0.0,
            }),
            played: AtomicU64::new(0),
            eof: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            gone: AtomicBool::new(false),
            paused: AtomicBool::new(false),
        })
    }

    /// Pause (fades out within a few milliseconds) or play on. `now`: no
    /// fade (for a voice that has not played yet).
    pub fn set_paused(&self, paused: bool, now: bool) {
        self.paused.store(paused, Ordering::Relaxed);
        if now {
            if let Ok(mut r) = self.ramp.lock() {
                r.hold = if paused { 0.0 } else { 1.0 };
            }
        }
    }

    /// Add interleaved stereo samples.
    pub fn push(&self, samples: &[f32]) {
        if let Ok(mut b) = self.buf.lock() {
            b.extend(samples.iter().copied());
        }
    }

    /// All of it was pushed: leaves the mixer once played.
    pub fn finish(&self) {
        self.eof.store(true, Ordering::Relaxed);
    }

    /// Samples waiting to be played.
    pub fn queued(&self) -> usize {
        self.buf.lock().map(|b| b.len()).unwrap_or(0)
    }

    /// Frames played so far (the playback clock).
    pub fn played(&self) -> u64 {
        self.played.load(Ordering::Relaxed)
    }

    /// Ramp the gain to `target` within `secs` (at `rate` frames per second).
    pub fn set_gain(&self, target: f32, secs: f32, rate: u32) {
        if let Ok(mut r) = self.ramp.lock() {
            r.target = target.clamp(0.0, 2.0);
            let frames = (secs.max(0.0) * rate as f32).max(1.0);
            r.step = ((r.target - r.gain).abs() / frames).max(1e-7);
        }
    }

    /// Fade out within `secs`, then leave the mixer.
    pub fn stop(&self, secs: f32, rate: u32) {
        self.set_gain(0.0, secs, rate);
        self.stopping.store(true, Ordering::Relaxed);
    }

    /// Out of the mixer (faded out, or played to the end).
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }
}

/// The stereo mix of all voices.
pub struct Mixer {
    rate: AtomicU32,
    voices: Mutex<Vec<Arc<Voice>>>,
    /// Copy of the mix for NDI (interleaved stereo), when wanted.
    tap: Mutex<Option<VecDeque<f32>>>,
    /// Peak since the last look, per side (f32 bits).
    peak: [AtomicU32; 2],
    /// From handing samples to the device to hearing them (µs, as the
    /// device says), and the last mix: when and how many frames. Together
    /// they say how far the sound heard is behind the sound played.
    latency_us: AtomicU32,
    last_frames: AtomicU32,
    last_at: Mutex<Option<Instant>>,
    /// The device stream that may mix (0: none), and when it last did.
    live: AtomicU64,
    device_at: Mutex<Option<Instant>>,
}

impl Mixer {
    fn new(rate: u32) -> Self {
        Mixer {
            rate: AtomicU32::new(rate),
            voices: Mutex::new(Vec::new()),
            tap: Mutex::new(None),
            peak: [AtomicU32::new(0), AtomicU32::new(0)],
            latency_us: AtomicU32::new(0),
            last_frames: AtomicU32::new(0),
            last_at: Mutex::new(None),
            live: AtomicU64::new(0),
            device_at: Mutex::new(None),
        }
    }

    /// From now on only the device stream `id` mixes (0: only the clock thread).
    fn go_live(&self, id: u64) {
        let mut at = lock(&self.device_at);
        *at = None;
        self.live.store(id, Ordering::Relaxed);
    }

    /// The device asks for sound. A stream that is not the one wanted any more gets silence.
    fn mix_for_device(&self, id: u64, frames: usize, out: &mut Vec<f32>) {
        // Held while mixing: the clock thread does not mix the same moment.
        let mut at = lock(&self.device_at);
        if self.live.load(Ordering::Relaxed) == id {
            *at = Some(Instant::now());
            self.mix(frames, out);
        } else {
            out.clear();
            out.resize(frames * 2, 0.0);
        }
    }

    /// The clock thread: mixes when no device does.
    fn mix_for_clock(&self, frames: usize, out: &mut Vec<f32>) -> bool {
        let at = lock(&self.device_at);
        let device =
            self.live.load(Ordering::Relaxed) != 0 && at.is_some_and(|t| t.elapsed() < TAKE_OVER);
        if !device && frames > 0 {
            self.mix(frames, out);
        }
        !device
    }

    /// How long the device has not asked for sound (`None`: never did).
    fn device_quiet(&self) -> Option<Duration> {
        lock(&self.device_at).map(|t| t.elapsed())
    }

    fn set_latency(&self, d: Duration) {
        let to = d.as_micros().min(2_000_000) as i64;
        let now = i64::from(self.latency_us.load(Ordering::Relaxed));
        // While something plays the clock may not jump: a millisecond at a time.
        let idle = self.voices.lock().map_or(true, |v| v.is_empty());
        let step = if idle { i64::MAX } else { 1000 };
        let us = now + (to - now).clamp(-step.min(2_000_000), step.min(2_000_000));
        self.latency_us.store(us.max(0) as u32, Ordering::Relaxed);
    }

    /// Seconds the sound heard now is behind what the voices have played:
    /// the device's latency plus the part of the last buffer not heard yet.
    pub fn delay(&self) -> f64 {
        let latency = f64::from(self.latency_us.load(Ordering::Relaxed)) / 1e6;
        let buffer =
            f64::from(self.last_frames.load(Ordering::Relaxed)) / f64::from(self.rate().max(1));
        let since = self
            .last_at
            .lock()
            .ok()
            .and_then(|t| *t)
            .map_or(0.0, |t| t.elapsed().as_secs_f64());
        (latency + buffer - since).clamp(0.0, latency + buffer)
    }

    pub fn rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed)
    }

    pub fn add(&self, v: Arc<Voice>) {
        if let Ok(mut vs) = self.voices.lock() {
            vs.push(v);
        }
    }

    /// Keep a copy of the mix for NDI (on) or not (off).
    pub fn set_tap(&self, on: bool) {
        if let Ok(mut t) = self.tap.lock() {
            match (on, t.is_some()) {
                (true, false) => *t = Some(VecDeque::new()),
                (false, true) => *t = None,
                _ => {}
            }
        }
    }

    /// The mix since the last call (interleaved stereo).
    pub fn take_tap(&self) -> Vec<f32> {
        self.tap
            .lock()
            .ok()
            .and_then(|mut t| t.as_mut().map(|q| q.drain(..).collect()))
            .unwrap_or_default()
    }

    /// Peak level (0..1, left and right) since the last call.
    pub fn take_peak(&self) -> [f32; 2] {
        [0, 1].map(|i| f32::from_bits(self.peak[i].swap(0, Ordering::Relaxed)))
    }

    /// Mix `frames` stereo frames into `out` (resized to `frames * 2`).
    pub fn mix(&self, frames: usize, out: &mut Vec<f32>) {
        self.last_frames.store(frames as u32, Ordering::Relaxed);
        if let Ok(mut t) = self.last_at.lock() {
            *t = Some(Instant::now());
        }
        out.clear();
        out.resize(frames * 2, 0.0);
        if let Ok(mut vs) = self.voices.lock() {
            for v in vs.iter() {
                let (Ok(mut buf), Ok(mut ramp)) = (v.buf.lock(), v.ramp.lock()) else {
                    continue;
                };
                let paused = v.paused.load(Ordering::Relaxed);
                let hold_to = if paused { 0.0 } else { 1.0 };
                let hold_step = 1.0 / (HOLD_SECS * self.rate() as f32).max(1.0);
                // Voice frames per frame mixed: 1 unless the device opened at another rate.
                let step = f64::from(v.rate) / f64::from(self.rate().max(1));
                let same = v.rate == self.rate();
                let eof = v.eof.load(Ordering::Relaxed);
                let (mut n, mut taken) = (0, 0);
                while n < frames && !(paused && ramp.hold <= 0.0) {
                    let (l, r) = if same {
                        let (Some(l), Some(r)) = (buf.pop_front(), buf.pop_front()) else {
                            break;
                        };
                        taken += 1;
                        (l, r)
                    } else {
                        if buf.len() < 4 {
                            if eof {
                                taken += buf.len() / 2;
                                buf.clear();
                            }
                            break;
                        }
                        let k = ramp.at as f32;
                        let l = buf[0] + (buf[2] - buf[0]) * k;
                        let r = buf[1] + (buf[3] - buf[1]) * k;
                        ramp.at += step;
                        while ramp.at >= 1.0 && buf.len() >= 2 {
                            buf.drain(..2);
                            ramp.at -= 1.0;
                            taken += 1;
                        }
                        (l, r)
                    };
                    let g = ramp.gain * ramp.hold;
                    out[n * 2] += l * g;
                    out[n * 2 + 1] += r * g;
                    if ramp.gain < ramp.target {
                        ramp.gain = (ramp.gain + ramp.step).min(ramp.target);
                    } else if ramp.gain > ramp.target {
                        ramp.gain = (ramp.gain - ramp.step).max(ramp.target);
                    }
                    if ramp.hold < hold_to {
                        ramp.hold = (ramp.hold + hold_step).min(1.0);
                    } else if ramp.hold > hold_to {
                        ramp.hold = (ramp.hold - hold_step).max(0.0);
                    }
                    n += 1;
                }
                // The clock only moves on with sound actually played (or
                // after the producer is done, so a short track can't hold it).
                let moved = if n == 0 && !paused && eof {
                    (frames as f64 * step) as usize
                } else {
                    taken
                };
                v.played.fetch_add(moved as u64, Ordering::Relaxed);
                let silent =
                    (ramp.gain <= 0.0 && ramp.target <= 0.0) || (paused && ramp.hold <= 0.0);
                if (v.stopping.load(Ordering::Relaxed) && silent)
                    || (v.eof.load(Ordering::Relaxed) && buf.is_empty())
                {
                    v.gone.store(true, Ordering::Relaxed);
                }
            }
            vs.retain(|v| !v.is_gone());
        }
        for side in 0..2 {
            let p = out
                .iter()
                .skip(side)
                .step_by(2)
                .fold(0.0f32, |p, s| p.max(s.abs()));
            // Non-negative floats order like their bits.
            self.peak[side].fetch_max(p.to_bits(), Ordering::Relaxed);
        }
        if let Ok(mut t) = self.tap.lock() {
            if let Some(q) = t.as_mut() {
                q.extend(out.iter().copied());
                // NDI not reading: keep at most a second.
                let max = self.rate() as usize * 2;
                if q.len() > max {
                    let extra = q.len() - max;
                    q.drain(..extra);
                }
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Output devices by name.
fn devices() -> Vec<String> {
    crate::devprobe::outputs()
        .into_iter()
        .map(|(n, _, _)| n)
        .collect()
}

/// What a device offers: most channels, sample rates (of [`RATES`]), its own rate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Caps {
    pub channels: u16,
    pub rates: Vec<u32>,
    pub default_rate: u32,
}

fn find_device(name: &str) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if name.is_empty() {
        host.default_output_device()
    } else {
        crate::devprobe::outputs()
            .into_iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, d, _)| d)
    }
}

fn caps(name: &str) -> Option<Caps> {
    let wanted = if name.is_empty() {
        cpal::default_host().default_output_device()?.name().ok()?
    } else {
        name.to_string()
    };
    let (_, _, o) = crate::devprobe::outputs()
        .into_iter()
        .find(|(n, _, _)| *n == wanted)?;
    let rates = RATES
        .iter()
        .copied()
        .filter(|r| o.ranges.iter().any(|(lo, hi)| lo <= r && r <= hi))
        .collect();
    Some(Caps {
        channels: o.channels,
        rates,
        default_rate: o.default_rate,
    })
}

/// What the device names and offers, for the settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    pub outputs: Vec<String>,
    pub inputs: Vec<String>,
    /// Of the device asked about.
    pub device: String,
    pub caps: Option<Caps>,
}

/// A stream while it is open; dropping it closes the device.
type Stream = Box<dyn std::any::Any>;

/// The sound system. Its calls may take long or never return: only the audio thread makes them.
trait System: Send {
    /// Opens the device; its stream calls [`Mixer::mix_for_device`] with `id`. With what is open,
    /// in words.
    fn open(&self, cfg: &AudioCfg, id: u64, out: &Arc<Out>) -> Result<(Stream, String), String>;
    fn is_there(&self, device: &str) -> bool;
    fn lists(&self, device: &str) -> Lists;
}

/// What a stream needs: the mixer, and where to say that the device failed (its `id`).
struct Out {
    mixer: Arc<Mixer>,
    failed: AtomicU64,
}

/// What the window wants.
#[derive(Default)]
struct Wish {
    cfg: Option<AudioCfg>,
    /// Counts the wishes: the answer names the one it is for.
    n: u64,
    /// Lists for the settings, with what this device offers.
    lists: Option<String>,
    quit: bool,
}

/// How it went.
#[derive(Clone, Default, PartialEq)]
struct Answer {
    n: u64,
    status: String,
    ok: bool,
    disconnected: bool,
}

/// Between the window and the audio thread. No lock is held while the sound system is asked.
#[derive(Default)]
struct Desk {
    wish: Mutex<Wish>,
    bell: Condvar,
    answer: Mutex<Answer>,
    lists: Mutex<Option<Lists>>,
}

/// The sound output: the mixer, and the desk of the thread with the device.
pub struct Output {
    pub mixer: Arc<Mixer>,
    cfg: Option<AudioCfg>,
    desk: Arc<Desk>,
    /// Number of the last wish.
    n: u64,
    clock_stop: Arc<AtomicBool>,
    /// What is open, or what went wrong.
    pub status: String,
    pub ok: bool,
    /// The device went away while playing (unplugged, switched off); it is
    /// opened again by itself when it comes back.
    pub disconnected: bool,
    /// Opening since (the answer is not there yet).
    opening: Option<Instant>,
    /// The answer seen last, and since when.
    last: Answer,
    opened: Instant,
    /// A test tone was asked for while opening.
    tone: bool,
    lists: Lists,
}

impl Default for Output {
    fn default() -> Self {
        let system: fn() -> Box<dyn System> = || Box::new(Cpal);
        // Tests never touch the computer's sound.
        #[cfg(test)]
        let system = {
            let _ = system;
            || Box::new(tests::Pretend) as Box<dyn System>
        };
        Output::with(system())
    }
}

impl Drop for Output {
    /// Waits for nothing: the thread may be stuck in the sound system.
    fn drop(&mut self) {
        self.clock_stop.store(true, Ordering::Relaxed);
        self.mixer.go_live(0);
        lock(&self.desk.wish).quit = true;
        self.desk.bell.notify_all();
    }
}

impl Output {
    fn with(system: Box<dyn System>) -> Self {
        let mixer = Arc::new(Mixer::new(FALLBACK_RATE));
        let desk = Arc::new(Desk::default());
        let clock_stop = Arc::new(AtomicBool::new(false));
        run_clock(mixer.clone(), clock_stop.clone());
        let (desk2, mixer2) = (desk.clone(), mixer.clone());
        let started = std::thread::Builder::new()
            .name("lantern-audio".into())
            .spawn(move || Player::new(system, desk2, mixer2).run());
        if let Err(e) = started {
            eprintln!("audio: {e}");
        }
        Output {
            mixer,
            cfg: None,
            desk,
            n: 0,
            clock_stop,
            status: "Off".into(),
            ok: false,
            disconnected: false,
            opening: None,
            last: Answer::default(),
            opened: Instant::now(),
            tone: false,
            lists: Lists::default(),
        }
    }

    /// Ask for the device of the settings (again only when they changed).
    pub fn apply(&mut self, cfg: &AudioCfg) {
        // The fade is the videos' business: dragging it must not open the device again and again.
        let cfg = &AudioCfg {
            fade: 0.0,
            ..cfg.clone()
        };
        if self.cfg.as_ref() == Some(cfg) {
            return;
        }
        self.cfg = Some(cfg.clone());
        self.ok = false;
        self.disconnected = false;
        self.opening = Some(Instant::now());
        self.status = "Opening …".into();
        self.n += 1;
        {
            let mut w = lock(&self.desk.wish);
            w.cfg = Some(cfg.clone());
            w.n = self.n;
        }
        self.desk.bell.notify_all();
    }

    /// Call often: takes over how opening went, and notices a device that no longer asks for
    /// sound (the audio thread opens it again when it is back).
    pub fn watch(&mut self) {
        let a = lock(&self.desk.answer).clone();
        if a.n == self.n && self.n > 0 {
            self.opening = None;
            if self.last != a {
                self.last = a.clone();
                self.opened = Instant::now();
            }
            (self.status, self.ok, self.disconnected) = (a.status, a.ok, a.disconnected);
            if std::mem::take(&mut self.tone) {
                self.add_tone();
            }
            // Gone, and the audio thread has not said so: it may be stuck itself.
            if self.ok
                && self.opened.elapsed() > SETTLE
                && self.mixer.device_quiet().is_none_or(|q| q > GONE)
            {
                (self.ok, self.disconnected) = (false, true);
                self.status = gone(self.cfg.as_ref());
            }
        } else if self.opening.is_some_and(|t| t.elapsed() > PATIENCE) {
            self.status = "Opening … – the sound system does not answer. Videos play on without \
                           sound here"
                .into();
        }
        if let Some(l) = lock(&self.desk.lists).take() {
            self.lists = l;
        }
    }

    /// Still opening, and not for too long: nothing to worry about yet.
    pub fn is_opening(&self) -> bool {
        self.opening.is_some_and(|t| t.elapsed() <= PATIENCE)
    }

    /// Open again (e.g. after a device came back).
    pub fn reopen(&mut self) {
        if let Some(c) = self.cfg.take() {
            self.apply(&c);
        }
    }

    /// Ask for fresh lists, with what `device` offers; they come to [`Output::lists`].
    pub fn look(&self, device: &str) {
        lock(&self.desk.wish).lists = Some(device.to_string());
        self.desk.bell.notify_all();
    }

    pub fn lists(&self) -> &Lists {
        &self.lists
    }

    /// Two seconds of pink noise on the chosen channels (the same on both).
    pub fn test_tone(&mut self) {
        if self.opening.is_some() {
            self.tone = true;
        } else {
            self.add_tone();
        }
    }

    fn add_tone(&self) {
        let rate = self.mixer.rate();
        let v = Voice::new(1.0, rate);
        v.push(&pink_noise(rate, 2.0));
        v.eof.store(true, Ordering::Relaxed);
        self.mixer.add(v);
    }
}

fn gone(cfg: Option<&AudioCfg>) -> String {
    let name = match cfg {
        Some(c) if !c.device.is_empty() => format!("\"{}\"", c.device),
        _ => "The audio device".to_string(),
    };
    format!("{name} is gone – videos play on without sound here")
}

/// The clock thread: mixes by the wall clock into nothing while no device asks for sound.
fn run_clock(mixer: Arc<Mixer>, stop: Arc<AtomicBool>) {
    let started = std::thread::Builder::new()
        .name("lantern-audio-clock".into())
        .spawn(move || {
            let mut last = Instant::now();
            let mut rest = 0.0;
            let mut buf = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
                let due = last.elapsed().as_secs_f64() * f64::from(mixer.rate()) + rest;
                last = Instant::now();
                rest = due.fract();
                if !mixer.mix_for_clock(due as usize, &mut buf) {
                    rest = 0.0;
                }
            }
        });
    if let Err(e) = started {
        eprintln!("audio clock: {e}");
    }
}

/// The audio thread: owns the stream, does what the desk asks.
struct Player {
    system: Box<dyn System>,
    desk: Arc<Desk>,
    out: Arc<Out>,
    stream: Option<Stream>,
    cfg: Option<AudioCfg>,
    answer: Answer,
    /// Number of the stream (each gets a new one).
    id: u64,
    tried: Instant,
}

impl Player {
    fn new(system: Box<dyn System>, desk: Arc<Desk>, mixer: Arc<Mixer>) -> Self {
        Player {
            system,
            desk,
            out: Arc::new(Out {
                mixer,
                failed: AtomicU64::new(0),
            }),
            stream: None,
            cfg: None,
            answer: Answer::default(),
            id: 0,
            tried: Instant::now(),
        }
    }

    fn run(mut self) {
        loop {
            let (new, lists) = {
                let w = lock(&self.desk.wish);
                let nothing = |w: &mut Wish| !w.quit && w.n == self.answer.n && w.lists.is_none();
                let wait = Duration::from_millis(500);
                let (mut w, _) = self
                    .desk
                    .bell
                    .wait_timeout_while(w, wait, nothing)
                    .unwrap_or_else(|e| e.into_inner());
                if w.quit {
                    return;
                }
                let new = (w.n != self.answer.n).then(|| (w.n, w.cfg.clone()));
                (new, w.lists.take())
            };
            if let Some((n, cfg)) = new {
                self.answer.n = n;
                self.answer.disconnected = false;
                self.cfg = cfg;
                self.open();
            } else {
                self.watch();
            }
            if let Some(device) = lists {
                let l = self.system.lists(&device);
                *lock(&self.desk.lists) = Some(l);
            }
        }
    }

    fn say(&mut self, status: String, ok: bool, disconnected: bool) {
        self.answer.status = status;
        self.answer.ok = ok;
        self.answer.disconnected = disconnected;
        *lock(&self.desk.answer) = self.answer.clone();
    }

    /// Close what is open and open what the settings say.
    fn open(&mut self) {
        let Some(cfg) = self.cfg.clone() else { return };
        // The clock thread takes over first: closing may take long too.
        self.out.mixer.go_live(0);
        self.stream = None;
        self.tried = Instant::now();
        let r = if cfg.enabled {
            self.id += 1;
            self.out.mixer.go_live(self.id);
            self.system.open(&cfg, self.id, &self.out)
        } else {
            Err("Off – videos play without sound here (NDI still gets it)".into())
        };
        self.tried = Instant::now();
        match r {
            Ok((stream, status)) => {
                self.stream = Some(stream);
                self.say(status, true, false);
            }
            Err(e) => {
                self.out.mixer.go_live(0);
                let rate = if cfg.sample_rate > 0 {
                    cfg.sample_rate
                } else {
                    FALLBACK_RATE
                };
                self.out.mixer.rate.store(rate, Ordering::Relaxed);
                // Lost before and not back yet: keep trying.
                let lost = self.answer.disconnected;
                self.say(e, false, lost);
            }
        }
    }

    /// Notices a device that went away (its error callback, or no more calls for sound), and
    /// opens it again when it is back.
    fn watch(&mut self) {
        let Some(cfg) = self.cfg.clone() else { return };
        if self.stream.is_some() {
            let quiet = self.tried.elapsed() > SETTLE
                && self.out.mixer.device_quiet().is_none_or(|q| q > GONE);
            if quiet || self.out.failed.load(Ordering::Relaxed) == self.id {
                self.out.mixer.go_live(0);
                self.say(gone(Some(&cfg)), false, true);
                self.stream = None;
                self.tried = Instant::now();
            }
        } else if self.answer.disconnected
            && self.tried.elapsed() > SETTLE
            && self.system.is_there(&cfg.device)
        {
            self.open();
        }
    }
}

/// The computer's sound system.
struct Cpal;

impl System for Cpal {
    fn is_there(&self, device: &str) -> bool {
        find_device(device).is_some()
    }

    fn lists(&self, device: &str) -> Lists {
        Lists {
            outputs: devices(),
            inputs: crate::timecode::audio_inputs(),
            device: device.to_string(),
            caps: caps(device),
        }
    }

    fn open(&self, cfg: &AudioCfg, id: u64, out: &Arc<Out>) -> Result<(Stream, String), String> {
        let dev = find_device(&cfg.device).ok_or_else(|| {
            if cfg.device.is_empty() {
                "No audio output found".to_string()
            } else {
                format!("\"{}\" not found", cfg.device)
            }
        })?;
        let name = dev.name().unwrap_or_default();
        let def = dev
            .default_output_config()
            .map_err(|e| format!("{name}: {e}"))?;
        let rate = if cfg.sample_rate > 0 {
            cfg.sample_rate
        } else {
            def.sample_rate().0
        };
        // The config with the most channels at that rate (so channels 3/4
        // and up can be reached), preferring float samples.
        let range = dev
            .supported_output_configs()
            .map_err(|e| format!("{name}: {e}"))?
            .filter(|c| c.min_sample_rate().0 <= rate && rate <= c.max_sample_rate().0)
            .max_by_key(|c| (c.channels(), c.sample_format() == cpal::SampleFormat::F32))
            .ok_or_else(|| format!("{name} does not play {rate} Hz"))?;
        let config = range.with_sample_rate(cpal::SampleRate(rate));
        let channels = config.channels();
        let first = cfg.first_channel.min(channels.saturating_sub(1));
        let wanted = if cfg.mono { 1 } else { 2 };
        if first + wanted > channels {
            return Err(format!(
                "{name} has {channels} channels – channel {} is not there",
                cfg.first_channel + wanted
            ));
        }
        out.mixer.rate.store(rate, Ordering::Relaxed);
        let route = Route {
            channels: usize::from(channels),
            first: usize::from(first),
            mono: cfg.mono,
        };
        let sc: cpal::StreamConfig = config.clone().into();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&dev, &sc, out.clone(), id, route),
            cpal::SampleFormat::I16 => build::<i16>(&dev, &sc, out.clone(), id, route),
            cpal::SampleFormat::I32 => build::<i32>(&dev, &sc, out.clone(), id, route),
            cpal::SampleFormat::U16 => build::<u16>(&dev, &sc, out.clone(), id, route),
            f => return Err(format!("{name}: sample format {f} is not supported")),
        }
        .map_err(|e| format!("{name}: {e}"))?;
        stream.play().map_err(|e| format!("{name}: {e}"))?;
        let chans = if cfg.mono {
            format!("channel {}", first + 1)
        } else {
            format!("channels {}–{}", first + 1, first + 2)
        };
        Ok((Box::new(stream), format!("{name} · {chans} · {rate} Hz")))
    }
}

/// Pink noise (equal energy per octave), about -18 dBFS RMS, interleaved
/// stereo with the same signal on both sides; short fades at the ends.
pub fn pink_noise(rate: u32, secs: f32) -> Vec<f32> {
    let n = (rate as f32 * secs) as usize;
    let mut seed: u32 = 0x1234_5678;
    let mut white = move || {
        // xorshift: fast, the same every time.
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    // Paul Kellet's filter: white noise to pink within ±0.05 dB.
    let mut b = [0.0f32; 7];
    let mut out = Vec::with_capacity(n * 2);
    let fade = (rate as f32 * 0.02).max(1.0);
    for i in 0..n {
        let w = white();
        b[0] = 0.99886 * b[0] + w * 0.0555179;
        b[1] = 0.99332 * b[1] + w * 0.0750759;
        b[2] = 0.96900 * b[2] + w * 0.153_852;
        b[3] = 0.86650 * b[3] + w * 0.3104856;
        b[4] = 0.55000 * b[4] + w * 0.5329522;
        b[5] = -0.7616 * b[5] - w * 0.0168980;
        let pink = b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + w * 0.5362;
        b[6] = w * 0.115926;
        let env = (i as f32 / fade).min((n - i) as f32 / fade).min(1.0);
        // The filter's sum runs at about 1.8 RMS; 0.07 makes about -18 dBFS.
        let x = pink * 0.07 * env;
        out.push(x);
        out.push(x);
    }
    out
}

#[derive(Clone, Copy)]
struct Route {
    channels: usize,
    first: usize,
    mono: bool,
}

fn build<T>(
    dev: &cpal::Device,
    sc: &cpal::StreamConfig,
    to: Arc<Out>,
    id: u64,
    route: Route,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let mut mix = Vec::new();
    let (mixer, to) = (to.mixer.clone(), to);
    dev.build_output_stream(
        sc,
        move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
            let ts = info.timestamp();
            if let Some(d) = ts.playback.duration_since(&ts.callback) {
                mixer.set_latency(d);
            }
            let frames = out.len() / route.channels.max(1);
            mixer.mix_for_device(id, frames, &mut mix);
            for (f, frame) in out.chunks_mut(route.channels).enumerate() {
                for s in frame.iter_mut() {
                    *s = T::from_sample(0.0);
                }
                let (l, r) = (mix[f * 2], mix[f * 2 + 1]);
                if route.mono {
                    frame[route.first] = T::from_sample(((l + r) * 0.5).clamp(-1.0, 1.0));
                } else {
                    frame[route.first] = T::from_sample(l.clamp(-1.0, 1.0));
                    frame[route.first + 1] = T::from_sample(r.clamp(-1.0, 1.0));
                }
            }
        },
        move |e| {
            eprintln!("audio out: {e}");
            if matches!(e, cpal::StreamError::DeviceNotAvailable) {
                to.failed.store(id, Ordering::Relaxed);
            }
        },
        None,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use super::*;
    use crate::show::AudioCfg;

    /// A device that is not there: asks for sound like a real one, into nothing.
    pub struct Pretend;

    struct Pull(Arc<AtomicBool>);

    impl Drop for Pull {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    impl System for Pretend {
        fn open(&self, _: &AudioCfg, id: u64, to: &Arc<Out>) -> Result<(Stream, String), String> {
            let stop = Arc::new(AtomicBool::new(false));
            let (stop2, to) = (stop.clone(), to.clone());
            to.mixer.rate.store(44_100, Ordering::Relaxed);
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let (t0, mut done) = (Instant::now(), 0);
                while !stop2.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                    let due = (t0.elapsed().as_secs_f64() * 44_100.0) as usize;
                    to.mixer.mix_for_device(id, due - done, &mut buf);
                    done = due;
                }
            });
            Ok((Box::new(Pull(stop)), "Test device".into()))
        }
        fn is_there(&self, _: &str) -> bool {
            true
        }
        fn lists(&self, device: &str) -> Lists {
            Lists {
                outputs: vec!["Test device".into()],
                device: device.into(),
                ..Lists::default()
            }
        }
    }

    /// A sound system that answers after a while, or (`None`) never.
    pub struct Slow(pub Option<Duration>);

    impl Slow {
        fn wait(&self) {
            match self.0 {
                Some(d) => std::thread::sleep(d),
                None => loop {
                    std::thread::park();
                },
            }
        }
        pub fn output(self) -> Output {
            Output::with(Box::new(self))
        }
    }

    impl System for Slow {
        fn open(&self, c: &AudioCfg, id: u64, to: &Arc<Out>) -> Result<(Stream, String), String> {
            self.wait();
            Pretend.open(c, id, to)
        }
        fn is_there(&self, _: &str) -> bool {
            self.wait();
            true
        }
        fn lists(&self, device: &str) -> Lists {
            self.wait();
            Pretend.lists(device)
        }
    }

    fn on() -> AudioCfg {
        AudioCfg {
            enabled: true,
            ..AudioCfg::default()
        }
    }

    /// The videos' clock over `secs`: samples of a long voice played against the wall clock, and
    /// the largest step between two looks 10 ms apart.
    fn run(o: &mut Output, v: &Voice, secs: f64) -> (f64, f64) {
        let (t0, from) = (Instant::now(), v.played());
        let (mut last, mut worst) = (from, 0.0f64);
        while t0.elapsed().as_secs_f64() < secs {
            o.watch();
            std::thread::sleep(Duration::from_millis(10));
            let now = v.played();
            worst = worst.max((now - last) as f64 / f64::from(v.rate));
            last = now;
        }
        let went = (v.played() - from) as f64 / f64::from(v.rate);
        (went / t0.elapsed().as_secs_f64(), worst)
    }

    /// The sound system never answered: the window stood still with it, for good.
    #[test]
    fn a_stuck_sound_system_holds_up_nothing() {
        let mut o = Slow(None).output();
        let t = Instant::now();
        o.apply(&on());
        o.look("Interface");
        o.reopen();
        o.test_tone();
        assert!(t.elapsed() < Duration::from_millis(200));
        let v = Voice::new(1.0, 48_000);
        v.push(&vec![0.1; 48_000 * 2 * 3]);
        o.mixer.add(v.clone());
        let (speed, _) = run(&mut o, &v, 1.0);
        assert!((0.9..1.1).contains(&speed), "the clock went on: {speed}");
        assert!(o.is_opening() && !o.ok && o.status.starts_with("Opening"));
        let t = Instant::now();
        drop(o);
        assert!(
            t.elapsed() < Duration::from_millis(200),
            "closing waits for nothing"
        );
    }

    /// The device opens in the middle of a video, at another rate: the sound goes over to it
    /// without a jump and is not played twice.
    #[test]
    fn a_slow_device_takes_over_without_a_jump() {
        let mut o = Slow(Some(Duration::from_millis(600))).output();
        o.apply(&on());
        let v = Voice::new(1.0, 48_000);
        v.push(&vec![0.1; 48_000 * 2 * 4]);
        o.mixer.add(v.clone());
        let (speed, worst) = run(&mut o, &v, 1.8);
        assert!(o.ok && o.status == "Test device", "{}", o.status);
        assert_eq!(o.mixer.rate(), 44_100);
        assert!(
            (0.93..1.07).contains(&speed),
            "once, at its own speed: {speed}"
        );
        assert!(worst < 0.25, "no jump: {worst} s at once");
        // Switched off: the clock thread again.
        o.apply(&AudioCfg {
            enabled: false,
            ..on()
        });
        let (speed, _) = run(&mut o, &v, 1.0);
        assert!((0.9..1.1).contains(&speed), "{speed}");
    }

    /// The last settings count, however many came while one was being opened.
    #[test]
    fn the_latest_settings_win() {
        let mut o = Slow(Some(Duration::from_millis(100))).output();
        for i in 0..20 {
            o.apply(&AudioCfg {
                device: format!("Device {i}"),
                ..on()
            });
        }
        o.apply(&AudioCfg {
            enabled: false,
            ..on()
        });
        let t = Instant::now();
        while o.opening.is_some() {
            assert!(
                t.elapsed() < Duration::from_secs(5),
                "not one after the other"
            );
            o.watch();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!o.ok && o.status.starts_with("Off"), "{}", o.status);
    }

    #[test]
    fn another_rate_keeps_speed_and_ends() {
        let m = Mixer::new(200);
        let v = Voice::new(1.0, 100);
        v.push(&(0..20).flat_map(|i| [i as f32; 2]).collect::<Vec<_>>());
        v.eof.store(true, Ordering::Relaxed);
        m.add(v.clone());
        let mut out = Vec::new();
        m.mix(20, &mut out);
        assert_eq!(v.played(), 10, "half as many as mixed");
        assert_eq!(&out[..8], &[0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.5, 1.5]);
        m.mix(40, &mut out);
        assert_eq!(v.played(), 20);
        assert!(v.is_gone());
    }

    #[test]
    fn mixes_ramps_and_counts_played_frames() {
        let m = Mixer::new(100);
        let v = Voice::new(1.0, 100);
        v.push(&[0.5; 40]); // 20 frames
        m.add(v.clone());
        m.set_tap(true);
        let mut out = Vec::new();
        m.mix(10, &mut out);
        assert_eq!(out.len(), 20);
        assert!((out[0] - 0.5).abs() < 1e-6);
        assert_eq!(v.played(), 10);
        assert!((m.take_peak()[0] - 0.5).abs() < 1e-6);
        assert_eq!(m.take_tap().len(), 20);
        // Fade out over 0.1 s = 10 frames: silent at the end, then gone.
        v.stop(0.1, 100);
        m.mix(10, &mut out);
        assert!(out[0] > 0.4 && out[18].abs() < 0.06, "{out:?}");
        m.mix(1, &mut out);
        assert!(v.is_gone());
        assert!(m.voices.lock().unwrap().is_empty());
    }

    #[test]
    fn pink_noise_is_pink_and_not_too_loud() {
        let rate = 48_000;
        let s = pink_noise(rate, 2.0);
        assert_eq!(s.len(), 2 * 96_000);
        let left: Vec<f32> = s.iter().step_by(2).copied().collect();
        let rms = (left.iter().map(|x| x * x).sum::<f32>() / left.len() as f32).sqrt();
        let db = 20.0 * rms.log10();
        assert!((-22.0..-14.0).contains(&db), "{db} dBFS");
        assert!(left.iter().all(|x| x.abs() < 1.0), "no clipping");
        assert!(left[0].abs() < 1e-3, "fades in");
        // Pink: a lot more energy low than high. Energy of the signal vs.
        // its first difference (a high-pass) – white noise gives ~2x, pink far less.
        let e = left.iter().map(|x| x * x).sum::<f32>();
        let d = left.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>();
        assert!(d / e < 0.5, "high share {}", d / e);
    }

    #[test]
    fn delay_counts_down_within_a_buffer() {
        let m = Mixer::new(1000);
        m.set_latency(Duration::from_millis(20));
        let mut out = Vec::new();
        m.mix(10, &mut out); // 10 ms buffer
        let d = m.delay();
        assert!((0.025..=0.030).contains(&d), "{d}");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(m.delay(), 0.0, "all heard by now");
    }

    #[test]
    fn clock_runs_on_after_the_sound_ended() {
        let m = Mixer::new(100);
        let v = Voice::new(1.0, 100);
        v.push(&[0.1; 4]);
        v.eof.store(true, Ordering::Relaxed);
        m.add(v.clone());
        let mut out = Vec::new();
        m.mix(10, &mut out);
        assert_eq!(v.played(), 2);
        assert!(v.is_gone());
    }
}
