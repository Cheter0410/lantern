//! Timecode in: LTC from an audio input, MIDI timecode over the network
//! (RTP-MIDI, advertised with Bonjour so Show Master and Macs find it), or
//! MIDI timecode on a MIDI input of this computer (IAC bus, USB interface).
//! Gives the current position in seconds while the timecode runs.

use crate::show::{TcSettings, TcSource};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use sm_timecode::{LtcDecoder, MtcEvent, MtcReceiver, Timecode};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The latest timecode received.
#[derive(Clone, Copy, Debug, Default)]
struct Latest {
    /// Position (seconds) at `at`.
    secs: f64,
    at: Option<Instant>,
    fps: f64,
    /// Frames keep coming (else: stopped / located).
    running: bool,
    /// Highest frame number seen (finds the frame rate of LTC).
    max_ff: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub secs: f64,
    pub fps: f64,
    pub running: bool,
}

fn tc_secs(tc: Timecode, fps: f64) -> f64 {
    f64::from(tc.hours) * 3600.0
        + f64::from(tc.minutes) * 60.0
        + f64::from(tc.seconds)
        + f64::from(tc.frames) / fps
}

/// A frame stops counting as "running" this long after the last one.
const HOLD: Duration = Duration::from_millis(250);

/// An audio input gives sound many times a second, also silence; nothing for this long: gone.
const SILENT: Duration = Duration::from_secs(3);
/// How often the MIDI input is looked for in the list.
const LOOK: Duration = Duration::from_secs(2);

/// An audio input while it is wanted. Opening, holding and closing it is the business of a thread
/// of its own: the sound system may take long or never answer.
struct Ltc {
    /// Dropped: the thread closes the input and ends.
    _keep: std::sync::mpsc::Sender<()>,
    /// How opening went, once it is known.
    opened: std::sync::mpsc::Receiver<Result<String, String>>,
    is_open: bool,
}

type OpenInput = Box<dyn FnOnce() -> Result<(Box<dyn std::any::Any>, String), String> + Send>;

fn open_on_a_thread(open: OpenInput) -> Result<Ltc, String> {
    use std::sync::mpsc::channel;
    let (keep, kept) = channel::<()>();
    let (tell, opened) = channel();
    std::thread::Builder::new()
        .name("lantern-ltc".into())
        .spawn(move || match open() {
            Ok((stream, text)) => {
                let _ = tell.send(Ok(text));
                // Until nobody wants it any more.
                let _ = kept.recv();
                drop(stream);
            }
            Err(e) => {
                let _ = tell.send(Err(e));
            }
        })
        .map_err(|e| format!("Audio input: {e}"))?;
    Ok(Ltc {
        _keep: keep,
        opened,
        is_open: false,
    })
}

pub struct Input {
    cfg: TcSettings,
    latest: Arc<Mutex<Latest>>,
    status: Arc<Mutex<String>>,
    ltc: Option<Ltc>,
    rtp: Option<sm_rtpmidi::Session>,
    midi: Option<midir::MidiInputConnection<()>>,
    level: Arc<Mutex<f32>>,
    /// The audio input still gives sound (when it last did), and whether it said it failed.
    heard: Arc<Mutex<Instant>>,
    broken: Arc<AtomicBool>,
    /// The MIDI input connected to, and when it was last looked for.
    midi_name: String,
    looked: Instant,
    missed: u8,
    /// The input could not start: try again from then on (a port may appear).
    retry_at: Option<Instant>,
}

impl Default for Input {
    fn default() -> Self {
        Input {
            cfg: TcSettings::default(),
            latest: Arc::default(),
            status: Arc::new(Mutex::new("Off".into())),
            ltc: None,
            rtp: None,
            midi: None,
            level: Arc::default(),
            heard: Arc::new(Mutex::new(Instant::now())),
            broken: Arc::default(),
            midi_name: String::new(),
            looked: Instant::now(),
            missed: 0,
            retry_at: None,
        }
    }
}

/// Audio inputs by name.
pub fn audio_inputs() -> Vec<String> {
    crate::devprobe::inputs()
        .into_iter()
        .map(|(n, _)| n)
        .collect()
}

/// MIDI inputs of this computer by name (IAC buses, interfaces, virtual ports).
pub fn midi_inputs() -> Vec<String> {
    let Ok(m) = midir::MidiInput::new("Lantern ports") else {
        return Vec::new();
    };
    m.ports()
        .iter()
        .filter_map(|p| m.port_name(p).ok())
        .collect()
}

/// Whether a listed MIDI input is the one chosen in the settings. On Linux
/// (ALSA) a name ends in the client and port number (`… 128:0`), and the
/// client number changes when a device is plugged in again: compare without it.
fn same_port(listed: &str, want: &str) -> bool {
    fn base(n: &str) -> &str {
        match n.rsplit_once(' ') {
            Some((b, nums))
                if nums.split_once(':').is_some_and(|(a, c)| {
                    !a.is_empty()
                        && !c.is_empty()
                        && a.bytes().all(|x| x.is_ascii_digit())
                        && c.bytes().all(|x| x.is_ascii_digit())
                }) =>
            {
                b
            }
            _ => n,
        }
    }
    listed == want || base(listed) == base(want)
}

/// Feeds MIDI messages into the latest reading: quarter frames and full frames.
fn mtc_sink(latest: Arc<Mutex<Latest>>) -> impl FnMut(&[u8]) + Send + 'static {
    let start = Instant::now();
    let mut rx = MtcReceiver::new();
    move |bytes| {
        let now = start.elapsed().as_micros() as u64;
        let Some(ev) = rx.push(bytes, now) else {
            return;
        };
        let (tc, code, at, running) = match ev {
            MtcEvent::Frame {
                timecode,
                rate_code,
                at,
            } => (timecode, rate_code, at, true),
            MtcEvent::FullFrame {
                timecode,
                rate_code,
                at,
            } => (timecode, rate_code, at, false),
        };
        let fps: f64 = match code & 3 {
            0 => 24.0,
            1 => 25.0,
            2 => 29.97,
            _ => 30.0,
        };
        let when = start + Duration::from_micros(at);
        if let Ok(mut l) = latest.lock() {
            l.secs = tc_secs(tc, fps.round());
            l.at = Some(when);
            l.fps = fps;
            l.running = running;
        }
    }
}

impl Input {
    /// The device was unplugged or switched off: let go of it, so it is opened again when it
    /// is back.
    fn watch(&mut self) {
        let quiet = self.heard.lock().map(|t| t.elapsed()).unwrap_or_default();
        if let Some(l) = self.ltc.as_mut() {
            match l.opened.try_recv() {
                Ok(Ok(text)) => {
                    l.is_open = true;
                    if let Ok(mut h) = self.heard.lock() {
                        *h = Instant::now();
                    }
                    self.set_status(text);
                }
                Ok(Err(e)) => {
                    self.ltc = None;
                    self.retry_at = Some(Instant::now() + Duration::from_secs(2));
                    self.set_status(e);
                }
                Err(_) if l.is_open && (self.broken.load(Ordering::Relaxed) || quiet > SILENT) => {
                    self.ltc = None;
                    self.lost("The audio input");
                }
                Err(_) => {}
            }
        }
        if self.midi.is_some() && self.looked.elapsed() > LOOK {
            self.looked = Instant::now();
            if midi_inputs().contains(&self.midi_name) {
                self.missed = 0;
            } else {
                self.missed += 1;
            }
            // Twice in a row: a list that failed once must not cut a working input.
            if self.missed >= 2 {
                self.missed = 0;
                if let Some(c) = self.midi.take() {
                    c.close();
                }
                let name = self.midi_name.clone();
                self.lost(&format!("MIDI input \"{name}\""));
            }
        }
    }

    fn lost(&mut self, what: &str) {
        self.retry_at = Some(Instant::now() + Duration::from_secs(1));
        self.set_status(format!(
            "{what} is gone – it is opened again when it is back"
        ));
    }

    /// Follow the settings (restarts the input when they changed).
    pub fn apply(&mut self, cfg: &TcSettings) {
        self.watch();
        let running = self.ltc.is_some()
            || self.rtp.is_some()
            || self.midi.is_some()
            || cfg.source == TcSource::Off;
        let waiting = self.retry_at.is_some_and(|t| Instant::now() < t);
        if *cfg == self.cfg && (running || waiting) {
            return;
        }
        if let Some(s) = self.rtp.take() {
            s.close();
        }
        if let Some(c) = self.midi.take() {
            c.close();
        }
        self.ltc = None;
        // The same input again after a drop-out: where the timecode stood stays to be seen.
        if *cfg != self.cfg {
            if let Ok(mut l) = self.latest.lock() {
                *l = Latest::default();
            }
        }
        self.cfg = cfg.clone();
        let r = match cfg.source {
            TcSource::Off => Ok("Off".to_string()),
            TcSource::Ltc => self.start_ltc(),
            TcSource::RtpMidi => self.start_rtp(),
            TcSource::Midi => self.start_midi(),
        };
        self.retry_at = r.is_err().then(|| Instant::now() + Duration::from_secs(2));
        self.set_status(r.unwrap_or_else(|e| e));
    }

    fn set_status(&self, s: String) {
        if let Ok(mut g) = self.status.lock() {
            *g = s;
        }
    }

    pub fn status(&self) -> String {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Input level of the LTC channel (0..1), for the meter.
    pub fn level(&self) -> f32 {
        self.level.lock().map(|l| *l).unwrap_or(0.0)
    }

    pub fn reading(&self) -> Option<Reading> {
        let l = *self.latest.lock().ok()?;
        let at = l.at?;
        let running = l.running && at.elapsed() < HOLD;
        let secs = if running {
            l.secs + at.elapsed().as_secs_f64()
        } else {
            l.secs
        };
        Some(Reading {
            secs,
            fps: l.fps,
            running,
        })
    }

    /// The local port of the RTP-MIDI session while it runs (to advertise it).
    pub fn rtp_port(&self) -> Option<u16> {
        self.rtp.as_ref().map(|s| s.local_addr().port())
    }

    pub fn connected(&self) -> Vec<String> {
        self.rtp
            .as_ref()
            .map(|s| {
                s.peers()
                    .into_iter()
                    .filter(|p| p.state == sm_rtpmidi::PeerState::Connected)
                    .map(|p| p.name)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn connect(&self, addr: &str) -> Result<(), String> {
        let a: std::net::SocketAddr = addr
            .parse()
            .map_err(|_| format!("Address {addr} is not valid"))?;
        self.rtp
            .as_ref()
            .ok_or("RTP-MIDI is off")?
            .connect(a)
            .map_err(|e| e.to_string())
    }

    fn start_rtp(&mut self) -> Result<String, String> {
        let mut sc = sm_rtpmidi::SessionConfig::new(self.cfg.rtp_name.clone());
        sc.port = self.cfg.rtp_port;
        let session = sm_rtpmidi::Session::start(sc).map_err(|e| format!("RTP-MIDI: {e}"))?;
        let mut sink = mtc_sink(self.latest.clone());
        session.set_receiver(Box::new(move |bytes| sink(bytes)));
        let port = session.local_addr().port();
        self.rtp = Some(session);
        Ok(format!(
            "RTP-MIDI session \"{}\" (port {port}) is waiting for MIDI timecode",
            self.cfg.rtp_name
        ))
    }

    fn start_midi(&mut self) -> Result<String, String> {
        let mut m = midir::MidiInput::new("Lantern").map_err(|e| format!("MIDI: {e}"))?;
        // Quarter frames and full frames (SysEx) must come through.
        m.ignore(midir::Ignore::ActiveSense);
        let ports = m.ports();
        let want = &self.cfg.midi_port;
        let port = ports
            .iter()
            .find(|p| want.is_empty() || m.port_name(p).is_ok_and(|n| same_port(&n, want)))
            .ok_or_else(|| {
                if want.is_empty() {
                    "No MIDI input found (on a Mac: Audio MIDI Setup › MIDI Studio › IAC Driver › \"Device is online\")".to_string()
                } else {
                    format!("MIDI input \"{want}\" not found")
                }
            })?
            .clone();
        let name = m.port_name(&port).unwrap_or_default();
        let mut sink = mtc_sink(self.latest.clone());
        let conn = m
            .connect(&port, "Lantern MTC", move |_, bytes, _| sink(bytes), ())
            .map_err(|e| format!("{name}: {e}"))?;
        self.midi = Some(conn);
        self.midi_name = name.clone();
        self.looked = Instant::now();
        Ok(format!("Waiting for MIDI timecode on \"{name}\""))
    }

    fn start_ltc(&mut self) -> Result<String, String> {
        // Tests never listen to the microphone.
        if cfg!(test) {
            return Err("No audio input in tests".into());
        }
        // Fresh ones: an input still closing must not write into the new one's.
        self.latest = Arc::new(Mutex::new(
            self.latest.lock().map(|l| *l).unwrap_or_default(),
        ));
        self.level = Arc::default();
        self.broken = Arc::default();
        self.heard = Arc::new(Mutex::new(Instant::now()));
        let to = LtcTo {
            latest: self.latest.clone(),
            level: self.level.clone(),
            heard: self.heard.clone(),
            broken: self.broken.clone(),
        };
        let (device, channel) = (self.cfg.ltc_device.clone(), self.cfg.ltc_channel);
        self.ltc = Some(open_on_a_thread(Box::new(move || {
            let (stream, text) = open_ltc(&device, channel, to)?;
            Ok((Box::new(stream), text))
        }))?);
        Ok("Opening the audio input …".into())
    }
}

/// Where an LTC input writes to.
struct LtcTo {
    latest: Arc<Mutex<Latest>>,
    level: Arc<Mutex<f32>>,
    heard: Arc<Mutex<Instant>>,
    broken: Arc<AtomicBool>,
}

/// Opens an audio input and decodes the LTC on one of its channels.
fn open_ltc(device: &str, channel: u16, to: LtcTo) -> Result<(cpal::Stream, String), String> {
    let host = cpal::default_host();
    let dev = if device.is_empty() {
        host.default_input_device()
    } else {
        crate::devprobe::inputs()
            .into_iter()
            .find(|(n, _)| n == device)
            .map(|(_, d)| d)
    }
    .ok_or("Audio input not found")?;
    let name = dev.name().unwrap_or_default();
    let config = dev
        .default_input_config()
        .map_err(|e| format!("{name}: {e}"))?;
    let channels = usize::from(config.channels());
    let ch = usize::from(channel).min(channels.saturating_sub(1));
    let rate = config.sample_rate().0;
    let LtcTo {
        latest,
        level,
        heard,
        broken,
    } = to;
    let mut decoder = LtcDecoder::new(rate);
    let mut mono: Vec<f32> = Vec::new();
    let mut frames = Vec::new();
    let mut peak_at = Instant::now();
    let mut peak = 0.0f32;
    let mut feed = move |samples: &mut dyn Iterator<Item = f32>| {
        if let Ok(mut h) = heard.lock() {
            *h = Instant::now();
        }
        mono.clear();
        mono.extend(samples.skip(ch).step_by(channels.max(1)));
        peak = mono.iter().fold(peak, |p, s| p.max(s.abs()));
        if peak_at.elapsed() > Duration::from_millis(100) {
            if let Ok(mut l) = level.lock() {
                *l = peak;
            }
            peak = 0.0;
            peak_at = Instant::now();
        }
        frames.clear();
        decoder.push(&mono, &mut frames);
        if let Some(f) = frames.last() {
            if let Ok(mut l) = latest.lock() {
                l.max_ff = l.max_ff.max(f.timecode.frames);
                let fps: f64 = match l.max_ff {
                    0..=23 => 24.0,
                    24 => 25.0,
                    _ if f.drop_frame => 29.97,
                    _ => 30.0,
                };
                // The frame just decoded ended now: the next one begins.
                l.secs = tc_secs(f.timecode, fps.round()) + 1.0 / fps;
                l.at = Some(Instant::now());
                l.fps = fps;
                l.running = !f.reverse;
            }
        }
    };
    let err = move |e: cpal::StreamError| {
        eprintln!("LTC input: {e}");
        broken.store(true, Ordering::Relaxed);
    };
    let cfg: cpal::StreamConfig = config.clone().into();
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => dev.build_input_stream(
            &cfg,
            move |d: &[f32], _| feed(&mut d.iter().copied()),
            err,
            None,
        ),
        cpal::SampleFormat::I16 => dev.build_input_stream(
            &cfg,
            move |d: &[i16], _| feed(&mut d.iter().map(|s| f32::from(*s) / 32768.0)),
            err,
            None,
        ),
        cpal::SampleFormat::I32 => dev.build_input_stream(
            &cfg,
            move |d: &[i32], _| feed(&mut d.iter().map(|s| *s as f32 / 2_147_483_648.0)),
            err,
            None,
        ),
        cpal::SampleFormat::U16 => dev.build_input_stream(
            &cfg,
            move |d: &[u16], _| feed(&mut d.iter().map(|s| (f32::from(*s) - 32768.0) / 32768.0)),
            err,
            None,
        ),
        f => return Err(format!("{name}: sample format {f} is not supported")),
    }
    .map_err(|e| format!("{name}: {e}"))?;
    stream.play().map_err(|e| format!("{name}: {e}"))?;
    Ok((stream, format!("LTC on \"{name}\", channel {}", ch + 1)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// An audio input that never opens: the window (which calls `apply`) went on standing still.
    #[test]
    fn a_stuck_audio_input_holds_up_nothing() {
        let t = Instant::now();
        let stuck = open_on_a_thread(Box::new(|| loop {
            std::thread::park();
        }));
        let cfg = TcSettings {
            source: TcSource::Ltc,
            ..Default::default()
        };
        let mut input = Input {
            cfg: cfg.clone(),
            ltc: Some(stuck.unwrap()),
            ..Input::default()
        };
        for _ in 0..50 {
            input.apply(&cfg);
        }
        assert!(input.ltc.is_some() && input.reading().is_none());
        input.apply(&TcSettings::default());
        assert!(input.ltc.is_none());
        assert!(t.elapsed() < Duration::from_millis(200));
    }

    #[test]
    fn mtc_over_rtp_midi_moves_the_reading() {
        let mut input = Input::default();
        let cfg = TcSettings {
            source: TcSource::RtpMidi,
            rtp_name: "Lantern Test".into(),
            rtp_port: 0,
            ..Default::default()
        };
        // Without a network (sandbox) the session may not start: nothing to test.
        input.apply(&cfg);
        let Some(session) = &input.rtp else { return };
        let port = session.local_addr().port();
        let mut sc = sm_rtpmidi::SessionConfig::new("Sender");
        sc.port = 0;
        let sender = sm_rtpmidi::Session::start(sc).unwrap();
        sender
            .connect(format!("127.0.0.1:{port}").parse().unwrap())
            .unwrap();
        let t0 = Instant::now();
        while sender
            .peers()
            .iter()
            .all(|p| p.state != sm_rtpmidi::PeerState::Connected)
        {
            assert!(t0.elapsed() < Duration::from_secs(5), "no connection");
            std::thread::sleep(Duration::from_millis(20));
        }
        // 01:00:05:10 at 25 fps, quarter frames 0..7 (rate code 1).
        let (h, m, s, f) = (1u8, 0u8, 5u8, 10u8);
        let pieces = [
            f & 0xF,
            f >> 4,
            s & 0xF,
            s >> 4,
            m & 0xF,
            m >> 4,
            h & 0xF,
            (h >> 4) | (1 << 1),
        ];
        for (n, v) in pieces.iter().enumerate() {
            sender.send(&[0xF1, ((n as u8) << 4) | v]).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        let t0 = Instant::now();
        let r = loop {
            if let Some(r) = input.reading() {
                break r;
            }
            assert!(t0.elapsed() < Duration::from_secs(3), "no timecode");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(r.fps, 25.0);
        assert!((r.secs - (3605.0 + 10.0 / 25.0)).abs() < 0.5, "{r:?}");
    }

    #[test]
    fn midi_port_names_without_the_alsa_numbers() {
        assert!(same_port("IAC Driver Bus 1", "IAC Driver Bus 1"));
        assert!(same_port(
            "MIDI4x4:MIDI4x4 MIDI 1 24:0",
            "MIDI4x4:MIDI4x4 MIDI 1 28:0"
        ));
        assert!(!same_port(
            "MIDI4x4:MIDI4x4 MIDI 1 24:0",
            "MIDI4x4:MIDI4x4 MIDI 2 24:1"
        ));
        assert!(!same_port("IAC Driver Bus 1", "IAC Driver Bus 2"));
        assert!(!same_port("Bus 10:30", "Bus 1"));
    }

    /// A MIDI interface unplugged and plugged in again: timecode comes on by itself.
    #[cfg(unix)]
    #[test]
    fn a_midi_input_comes_back() {
        use midir::os::unix::VirtualOutput;
        let name = format!("Lantern replug test {}", std::process::id());
        let plug = || {
            midir::MidiOutput::new("Lantern test")
                .ok()
                .and_then(|o| o.create_virtual(&name).ok())
        };
        let listed = || midi_inputs().into_iter().find(|n| n.contains(&name));
        let until = |what: &str, done: &mut dyn FnMut() -> bool| {
            let t0 = Instant::now();
            while !done() {
                assert!(t0.elapsed() < Duration::from_secs(12), "waited for {what}");
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        let Some(port) = plug() else { return };
        until("the port", &mut || listed().is_some());
        let cfg = TcSettings {
            source: TcSource::Midi,
            midi_port: listed().unwrap(),
            ..Default::default()
        };
        let mut input = Input::default();
        input.apply(&cfg);
        assert!(input.midi.is_some(), "{}", input.status());
        port.close();
        until("the port to go", &mut || {
            input.apply(&cfg);
            input.midi.is_none()
        });
        assert!(
            input.status().contains("gone") || input.status().contains("not found"),
            "{}",
            input.status()
        );
        let Some(mut port) = plug() else { return };
        until("the connection", &mut || {
            input.apply(&cfg);
            input.midi.is_some()
        });
        port.send(&[
            0xF0,
            0x7F,
            0x7F,
            0x01,
            0x01,
            (1 << 5) | 10,
            20,
            30,
            12,
            0xF7,
        ])
        .unwrap();
        until("timecode", &mut || input.reading().is_some());
    }

    /// A virtual MIDI source (like an IAC bus) carrying MTC moves the reading.
    #[cfg(unix)]
    #[test]
    fn mtc_on_a_midi_input_moves_the_reading() {
        use midir::os::unix::VirtualOutput;
        let name = format!("Lantern MTC test {}", std::process::id());
        let Ok(out) = midir::MidiOutput::new("Lantern test") else {
            return; // no MIDI system (e.g. Linux without ALSA sequencer)
        };
        let Ok(mut src) = out.create_virtual(&name) else {
            return;
        };
        // macOS lists the name as it is; Linux (ALSA) as
        // "Lantern test:Lantern MTC test 123 128:0".
        let t0 = Instant::now();
        let listed = loop {
            if let Some(n) = midi_inputs().into_iter().find(|n| n.contains(&name)) {
                break n;
            }
            assert!(t0.elapsed() < Duration::from_secs(3), "port not listed");
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut input = Input::default();
        input.apply(&TcSettings {
            source: TcSource::Midi,
            midi_port: listed.clone(),
            ..Default::default()
        });
        assert!(input.midi.is_some(), "{}", input.status());
        assert!(input.status().contains(&name), "{}", input.status());

        // Full frame 10:20:30:12 at 25 fps: located, not running.
        src.send(&[
            0xF0,
            0x7F,
            0x7F,
            0x01,
            0x01,
            (1 << 5) | 10,
            20,
            30,
            12,
            0xF7,
        ])
        .unwrap();
        let t0 = Instant::now();
        let r = loop {
            if let Some(r) = input.reading() {
                break r;
            }
            assert!(t0.elapsed() < Duration::from_secs(3), "no timecode");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(!r.running);
        assert!((r.secs - (37230.0 + 12.0 / 25.0)).abs() < 0.05, "{r:?}");

        // Running quarter frames from 01:00:05:10.
        let (h, m, s, f) = (1u8, 0u8, 5u8, 10u8);
        let pieces = [
            f & 0xF,
            f >> 4,
            s & 0xF,
            s >> 4,
            m & 0xF,
            m >> 4,
            h & 0xF,
            (h >> 4) | (1 << 1),
        ];
        for _ in 0..2 {
            for (n, v) in pieces.iter().enumerate() {
                src.send(&[0xF1, ((n as u8) << 4) | v]).unwrap();
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        std::thread::sleep(Duration::from_millis(30));
        let r = input.reading().unwrap();
        assert!(r.running, "{r:?}");
        assert_eq!(r.fps, 25.0);
        assert!((r.secs - (3605.0 + 10.0 / 25.0)).abs() < 0.5, "{r:?}");

        // A missing port: a clear message, and no busy retrying.
        input.apply(&TcSettings {
            source: TcSource::Midi,
            midi_port: "No such port".into(),
            ..Default::default()
        });
        assert!(input.midi.is_none());
        assert!(input.status().contains("not found"), "{}", input.status());
    }
}
