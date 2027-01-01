//! The show: which presentation, how each slide is triggered, outputs and
//! inputs. Saved as a `.lantern` file (JSON) next to the presentation.

use crate::pptx::{SlideInfo, Transition};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Trigger {
    /// With the GO button (or a clicker, OSC, Show Master).
    #[default]
    Go,
    /// When the incoming timecode reaches the slide's keyframe.
    Timecode,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum TransitionCfg {
    /// As in the presentation.
    #[default]
    FromFile,
    Cut,
    Fade(f32),
    Effect(crate::motion::Fx, f32),
}

/// When a slide goes on by itself.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum Auto {
    /// Only with GO or timecode.
    #[default]
    Off,
    /// After the time set in PowerPoint.
    FromFile,
    /// After this many seconds.
    After(f32),
}

/// When a slide's video starts.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VideoStart {
    /// As set in PowerPoint (automatically or on click).
    #[default]
    FromFile,
    /// As soon as the slide is on the output.
    Auto,
    /// With the next GO (the GO after that goes to the next slide).
    Go,
}

/// What happens when a slide's video has played to the end.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VideoEnd {
    /// As set in PowerPoint (loop or stop on the last frame).
    #[default]
    FromFile,
    /// Stay on the last frame.
    Hold,
    /// Start again.
    Loop,
    /// Go to the next slide.
    Next,
}

/// A video that reaches past the edge of its slide.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PastEdge {
    /// Cut off at the edge, as PowerPoint shows it.
    #[default]
    Crop,
    /// The whole video, smaller, inside the slide.
    Shrink,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct VideoCfg {
    pub start: VideoStart,
    pub end: VideoEnd,
    /// 0..1; `None` = as in the presentation.
    pub volume: Option<f32>,
    pub past_edge: PastEdge,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct SlideCfg {
    /// Which of the show's presentations it belongs to (0: the first).
    pub part: usize,
    /// GO and the arrow keys pass it by.
    pub skip: bool,
    /// It goes on by itself.
    pub auto: Auto,
    /// Title when it was set up (finds the slide again after edits).
    pub title: String,
    pub trigger: Trigger,
    /// Keyframe `HH:MM:SS:FF`.
    pub tc: String,
    pub transition: TransitionCfg,
    pub video: VideoCfg,
}

/// Sound out (the videos' sound).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AudioCfg {
    /// Off: no device is opened (NDI still gets the sound).
    pub enabled: bool,
    /// Output device name; empty = the system default.
    pub device: String,
    /// First output channel (from 0).
    pub first_channel: u16,
    /// Mono: left and right summed onto `first_channel` only.
    pub mono: bool,
    /// Hz; 0 = the device's own rate.
    pub sample_rate: u32,
    /// Seconds the sound fades on a slide change, blackout or clear.
    pub fade: f32,
}

impl Default for AudioCfg {
    fn default() -> Self {
        AudioCfg {
            enabled: true,
            device: String::new(),
            first_channel: 0,
            mono: false,
            sample_rate: 0,
            fade: 1.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Resolution {
    /// The display's own resolution (1920 x 1080 for NDI only).
    #[default]
    Auto,
    Hd720,
    Hd1080,
    Uhd2160,
}

impl Resolution {
    pub const ALL: [Resolution; 4] = [
        Resolution::Auto,
        Resolution::Hd720,
        Resolution::Hd1080,
        Resolution::Uhd2160,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Resolution::Auto => "Same as the display",
            Resolution::Hd720 => "1280 × 720",
            Resolution::Hd1080 => "1920 × 1080",
            Resolution::Uhd2160 => "3840 × 2160",
        }
    }
    pub fn size(self) -> Option<(u32, u32)> {
        match self {
            Resolution::Auto => None,
            Resolution::Hd720 => Some((1280, 720)),
            Resolution::Hd1080 => Some((1920, 1080)),
            Resolution::Uhd2160 => Some((3840, 2160)),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Output {
    /// Display number (from 0) for the full-screen output.
    pub display: Option<usize>,
    /// More displays showing the same picture (projector and LED wall,
    /// a second projector, a monitor in the foyer). Only with `display`.
    pub more: Vec<usize>,
    pub ndi: bool,
    pub ndi_name: String,
    pub resolution: Resolution,
    /// Frames per second when not automatic.
    pub fps: u32,
    /// Frame rate: the highest the display supports (NDI alone: 60).
    pub fps_auto: bool,
    /// Pictures fitted to their displays.
    pub adjust: Vec<Adjust>,
}

/// The picture fitted to one display.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct Adjust {
    pub display: usize,
    /// Left top, right top, right bottom, left bottom, in parts of the display.
    pub corners: [[f32; 2]; 4],
    /// Cut off the picture: left, top, right, bottom (parts of it).
    pub crop: [f32; 4],
    pub brightness: f32,
}

impl Adjust {
    pub const FULL: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

    pub fn changes(&self) -> bool {
        self.corners != Self::FULL || self.crop != [0.0; 4] || self.brightness < 1.0
    }
}

impl Default for Adjust {
    fn default() -> Self {
        Adjust {
            display: 0,
            corners: Self::FULL,
            crop: [0.0; 4],
            brightness: 1.0,
        }
    }
}

impl Output {
    pub fn adjust_of(&self, display: usize) -> Option<&Adjust> {
        self.adjust.iter().find(|a| a.display == display)
    }

    /// Every display the picture goes to: the main one first, then the
    /// others (each once).
    pub fn displays(&self) -> Vec<usize> {
        let Some(main) = self.display else {
            return Vec::new();
        };
        let mut v = vec![main];
        for d in &self.more {
            if !v.contains(d) {
                v.push(*d);
            }
        }
        v
    }
}

impl Default for Output {
    fn default() -> Self {
        Output {
            display: None,
            more: Vec::new(),
            ndi: false,
            ndi_name: "Lantern".into(),
            resolution: Resolution::Auto,
            fps: 60,
            fps_auto: true,
            adjust: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TcSource {
    #[default]
    Off,
    /// LTC on an audio input.
    Ltc,
    /// MIDI timecode over the network (RTP-MIDI / AppleMIDI).
    RtpMidi,
    /// MIDI timecode on a MIDI input of this computer (IAC bus, USB interface).
    Midi,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TcSettings {
    pub source: TcSource,
    /// Audio input device (empty = default).
    pub ltc_device: String,
    /// Channel of the device carrying LTC (from 0).
    pub ltc_channel: u16,
    /// Name of Lantern's RTP-MIDI session on the network.
    pub rtp_name: String,
    pub rtp_port: u16,
    /// MIDI input carrying MTC (empty = the first one).
    pub midi_port: String,
}

impl Default for TcSettings {
    fn default() -> Self {
        TcSettings {
            source: TcSource::Off,
            ltc_device: String::new(),
            ltc_channel: 0,
            rtp_name: "Lantern".into(),
            rtp_port: 5008,
            midi_port: String::new(),
        }
    }
}

/// How a presentation is played in the show.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct PartCfg {
    /// Pages in another order than in the file (for files Lantern can't write; from 0).
    pub order: Vec<usize>,
    /// After its last slide, timed slides go round to its first one.
    pub looped: bool,
}

/// A presentation after the first one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Part {
    pub file: PathBuf,
    pub play: PartCfg,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Show {
    /// The presentation (relative to the show file once saved).
    pub presentation: PathBuf,
    pub play: PartCfg,
    /// The presentations that follow it, in this order.
    pub more: Vec<Part>,
    pub slides: Vec<SlideCfg>,
    pub output: Output,
    pub audio: AudioCfg,
    pub timecode: TcSettings,
    /// UDP port for OSC remote control (Show Master, QLab, Companion…).
    pub osc_port: u16,
    pub stage: StageCfg,
    pub preview: PreviewCfg,
    pub web: WebCfg,
    pub graphics: GraphicsCfg,
}

/// Where a logo, a clock or a name goes.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Corner {
    TopLeft,
    #[default]
    TopRight,
    BottomLeft,
    BottomRight,
}

/// A name to show over the slides (lower third).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct TitleCfg {
    pub name: String,
    pub role: String,
}

/// How the names look.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TitleLook {
    pub color: [u8; 3],
    pub right: bool,
    /// 1: as designed for a large screen.
    pub size: f32,
    /// Goes by itself after this many seconds (0: stays).
    pub secs: f32,
}

impl Default for TitleLook {
    fn default() -> Self {
        TitleLook {
            color: [245, 184, 65],
            right: false,
            size: 1.0,
            secs: 0.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct LogoCfg {
    pub on: bool,
    pub file: PathBuf,
    pub corner: Corner,
    /// Its height, in parts of the picture's.
    pub size: f32,
    pub opacity: f32,
}

impl Default for LogoCfg {
    fn default() -> Self {
        LogoCfg {
            on: false,
            file: PathBuf::new(),
            corner: Corner::TopRight,
            size: 0.1,
            opacity: 1.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ClockCfg {
    pub on: bool,
    /// The stage countdown (else the time of day).
    pub countdown: bool,
    pub corner: Corner,
    pub size: f32,
}

impl Default for ClockCfg {
    fn default() -> Self {
        ClockCfg {
            on: false,
            countdown: false,
            corner: Corner::TopLeft,
            size: 1.0,
        }
    }
}

/// Pictures over the slides.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct GraphicsCfg {
    /// The pause picture (empty: none).
    pub pause: PathBuf,
    pub titles: Vec<TitleCfg>,
    pub look: TitleLook,
    pub logo: LogoCfg,
    pub clock: ClockCfg,
    /// Names, logo and clock alone, see-through, as an NDI source.
    pub ndi: bool,
    pub ndi_name: String,
}

impl Default for GraphicsCfg {
    fn default() -> Self {
        GraphicsCfg {
            pause: PathBuf::new(),
            titles: Vec::new(),
            look: TitleLook::default(),
            logo: LogoCfg::default(),
            clock: ClockCfg::default(),
            ndi: false,
            ndi_name: "Lantern Graphics".into(),
        }
    }
}

/// The web remote for a phone or tablet.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct WebCfg {
    pub enabled: bool,
    pub port: u16,
    /// Empty: no PIN.
    pub pin: String,
}

impl Default for WebCfg {
    fn default() -> Self {
        WebCfg {
            enabled: false,
            port: 8090,
            pin: String::new(),
        }
    }
}

/// The preview output: the next slide as a plain picture, apart from the output.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct PreviewCfg {
    /// Display it is on (None: off).
    pub display: Option<usize>,
    pub ndi: bool,
    pub ndi_name: String,
}

impl Default for PreviewCfg {
    fn default() -> Self {
        PreviewCfg {
            display: None,
            ndi: false,
            ndi_name: "Lantern Preview".into(),
        }
    }
}

/// The stage display: a screen for the speaker or stage manager.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct StageCfg {
    /// Display it is on (None: off).
    pub display: Option<usize>,
    pub next: bool,
    pub notes: bool,
    /// Notes text size on a 1080-line screen (smaller when it does not fit).
    pub notes_size: f32,
    /// Countdown length.
    pub timer_minutes: u32,
    /// Countdown amber from this many minutes left.
    pub warn_minutes: u32,
    /// Also send the stage display as an NDI source (for a monitor or recorder anywhere in the
    /// network, without a cable from this computer).
    pub ndi: bool,
    pub ndi_name: String,
    /// Height of the NDI picture: 720 or 1080 (16:9).
    pub ndi_height: u32,
}

impl StageCfg {
    /// The NDI picture size (16:9).
    pub fn ndi_size(&self) -> (u32, u32) {
        let h = if self.ndi_height >= 1080 { 1080 } else { 720 };
        (h * 16 / 9, h)
    }
}

impl Default for StageCfg {
    fn default() -> Self {
        StageCfg {
            display: None,
            next: true,
            notes: true,
            notes_size: 44.0,
            timer_minutes: 30,
            warn_minutes: 5,
            ndi: false,
            ndi_name: "Lantern Stage".into(),
            ndi_height: 1080,
        }
    }
}

impl Default for Show {
    fn default() -> Self {
        Show {
            presentation: PathBuf::new(),
            play: PartCfg::default(),
            more: Vec::new(),
            slides: Vec::new(),
            output: Output::default(),
            audio: AudioCfg::default(),
            timecode: TcSettings::default(),
            osc_port: 53_100,
            stage: StageCfg::default(),
            preview: PreviewCfg::default(),
            web: WebCfg::default(),
            graphics: GraphicsCfg::default(),
        }
    }
}

impl Show {
    pub fn load(file: &Path) -> Result<Show, String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let mut s: Show =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        if let Some(dir) = file.parent() {
            for f in s.paths() {
                if f.is_relative() && !f.as_os_str().is_empty() {
                    *f = dir.join(&*f);
                }
            }
        }
        Ok(s)
    }

    pub fn save(&self, file: &Path) -> Result<(), String> {
        let text = self.text(file)?;
        write_atomic(file, text.as_bytes()).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// What goes into `file` (a presentation next to it is named without its folder).
    pub fn text(&self, file: &Path) -> Result<String, String> {
        let mut s = self.clone();
        if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
            for f in s.paths() {
                if let Ok(rel) = f.strip_prefix(dir) {
                    *f = rel.to_path_buf();
                }
            }
        }
        serde_json::to_string_pretty(&s).map_err(|e| e.to_string())
    }

    /// Every file the show names (written without the folder when they are next to it).
    fn paths(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        [
            &mut self.presentation,
            &mut self.graphics.pause,
            &mut self.graphics.logo.file,
        ]
        .into_iter()
        .chain(self.more.iter_mut().map(|p| &mut p.file))
    }

    /// The files of all presentations, in the order of the show.
    pub fn files(&self) -> Vec<PathBuf> {
        std::iter::once(&self.presentation)
            .chain(self.more.iter().map(|p| &p.file))
            .cloned()
            .collect()
    }

    /// Another file for a presentation.
    pub fn set_file(&mut self, i: usize, file: PathBuf) {
        match i {
            0 => self.presentation = file,
            i => {
                if let Some(p) = self.more.get_mut(i - 1) {
                    p.file = file;
                }
            }
        }
    }

    pub fn part(&self, i: usize) -> Option<&PartCfg> {
        match i {
            0 => Some(&self.play),
            i => self.more.get(i - 1).map(|p| &p.play),
        }
    }

    pub fn part_mut(&mut self, i: usize) -> Option<&mut PartCfg> {
        match i {
            0 => Some(&mut self.play),
            i => self.more.get_mut(i - 1).map(|p| &mut p.play),
        }
    }

    /// The presentations in another order (`order`: which one comes at each place; those left
    /// out are gone, with their slide settings).
    pub fn rearrange(&mut self, order: &[usize]) {
        let mut all = vec![Part {
            file: std::mem::take(&mut self.presentation),
            play: std::mem::take(&mut self.play),
        }];
        all.append(&mut self.more);
        let slides = std::mem::take(&mut self.slides);
        let mut new = Vec::new();
        for (to, from) in order.iter().enumerate() {
            let Some(p) = all.get(*from) else { continue };
            new.push(p.clone());
            self.slides
                .extend(slides.iter().filter(|s| s.part == *from).map(|s| SlideCfg {
                    part: to,
                    ..s.clone()
                }));
        }
        let mut new = new.into_iter();
        if let Some(first) = new.next() {
            self.presentation = first.file;
            self.play = first.play;
        }
        self.more = new.collect();
    }

    /// Line the slide settings up with the slides of the (possibly edited)
    /// presentations. Returns for each slide which one it was before.
    pub fn match_slides(&mut self, slides: &[SlideInfo]) -> Vec<Option<usize>> {
        let old = std::mem::take(&mut self.slides);
        let mut from = Vec::with_capacity(slides.len());
        let parts = slides.iter().map(|s| s.part).max().map_or(0, |m| m + 1);
        for part in 0..parts {
            let was: Vec<usize> = (0..old.len()).filter(|i| old[*i].part == part).collect();
            let titles: Vec<&str> = was.iter().map(|i| old[*i].title.as_str()).collect();
            let now: Vec<&str> = slides
                .iter()
                .filter(|s| s.part == part)
                .map(|s| s.title.as_str())
                .collect();
            let found = align(&titles, &now);
            from.extend(found.into_iter().map(|j| was.get(j?).copied()));
        }
        self.slides = slides
            .iter()
            .zip(&from)
            .map(|(s, j)| SlideCfg {
                title: s.title.clone(),
                part: s.part,
                ..j.and_then(|j| old.get(j)).cloned().unwrap_or_default()
            })
            .collect();
        from
    }
}

/// For each title in `now`, which one of `was` it is: the longest run of the same titles in
/// the same order; then moved slides (the same title elsewhere); then, where as many slides
/// lie between two known ones as before, slides that only got another title.
fn align(was: &[&str], now: &[&str]) -> Vec<Option<usize>> {
    let (n, m) = (was.len(), now.len());
    let mut from: Vec<Option<usize>> = vec![None; m];
    // Longest common subsequence; slides without a title count less than those with one.
    let mut best = vec![0u32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    let worth = |i: usize, j: usize| match (was[i] == now[j], was[i].is_empty()) {
        (false, _) => 0,
        (true, true) => 1,
        (true, false) => 4,
    };
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let w = worth(i, j);
            let both = if w > 0 { w + best[at(i + 1, j + 1)] } else { 0 };
            best[at(i, j)] = both.max(best[at(i + 1, j)]).max(best[at(i, j + 1)]);
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        let w = worth(i, j);
        if w > 0 && best[at(i, j)] == w + best[at(i + 1, j + 1)] {
            from[j] = Some(i);
            i += 1;
            j += 1;
        } else if best[at(i + 1, j)] >= best[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    let mut used = vec![false; n];
    for i in from.iter().flatten() {
        used[*i] = true;
    }
    // Moved.
    for j in 0..m {
        if from[j].is_none() && !now[j].is_empty() {
            if let Some(i) = (0..n).find(|i| !used[*i] && was[*i] == now[j]) {
                used[i] = true;
                from[j] = Some(i);
            }
        }
    }
    // Another title: gaps with as many slides as before, or that had no titles yet.
    let mut j = 0;
    while j < m {
        if from[j].is_some() {
            j += 1;
            continue;
        }
        let end = (j..m).find(|k| from[*k].is_some()).unwrap_or(m);
        let first = if j == 0 {
            0
        } else {
            from[j - 1].map_or(0, |i| i + 1)
        };
        let gap: Vec<usize> = (first..n).take_while(|i| !used[*i]).collect();
        if gap.len() == end - j || gap.iter().all(|i| was[*i].is_empty()) {
            for (k, i) in (j..end).zip(gap) {
                used[i] = true;
                from[k] = Some(i);
            }
        }
        j = end;
    }
    from
}

/// Write `data` to `path` so that a crash or power cut leaves either the old
/// file or the new one, never a cut-off one: a temporary file next to it,
/// flushed to disk, then renamed over it.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(data)?;
        f.sync_all()
    });
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// `HH:MM:SS:FF` (also `HH:MM:SS.FF`, `MM:SS:FF`) to seconds.
pub fn parse_tc(s: &str, fps: f64) -> Option<f64> {
    let parts: Vec<f64> = s
        .trim()
        .split([':', '.', ';'])
        .map(|p| p.trim().parse::<u16>().ok().map(f64::from))
        .collect::<Option<_>>()?;
    let (h, m, sec, f) = match parts.as_slice() {
        [h, m, s, f] => (*h, *m, *s, *f),
        [m, s, f] => (0.0, *m, *s, *f),
        _ => return None,
    };
    if m >= 60.0 || sec >= 60.0 || f >= fps.ceil() {
        return None;
    }
    Some(h * 3600.0 + m * 60.0 + sec + f / fps)
}

pub fn format_tc(secs: f64, fps: f64) -> String {
    let fps_n = fps.round().max(1.0);
    let total = (secs.max(0.0) * fps + 1e-6).floor() as u64;
    let f = total % fps_n as u64;
    let s = total / fps_n as u64;
    format!(
        "{:02}:{:02}:{:02}:{:02}",
        s / 3600,
        (s / 60) % 60,
        s % 60,
        f
    )
}

/// Smaller steps back than this are no jump: the reading runs on by itself between two
/// frames and is put right by the next one, and falls back a little when the timecode stops.
const JITTER: f64 = 0.5;

/// Follows the timecode: which slide its keyframes call for.
#[derive(Default, Debug)]
pub struct Chase {
    last: Option<f64>,
}

impl Chase {
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// `keys`: (slide, seconds), any order. Returns the slide to show: the
    /// latest keyframe passed since the last call, or after a jump back (and
    /// on the first reading) the latest keyframe before the timecode.
    /// Slides shown with GO in between stay until the next keyframe.
    pub fn update(&mut self, now: f64, keys: &[(usize, f64)]) -> Option<usize> {
        if self.last.is_some_and(|p| now < p && p - now < JITTER) {
            return None;
        }
        let prev = self.last.replace(now);
        let latest_before = |t: f64| {
            keys.iter()
                .filter(|(_, k)| *k <= t + 1e-6)
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(s, _)| *s)
        };
        match prev {
            // Running (or jumping ahead): the latest keyframe passed.
            Some(p) if now >= p => keys
                .iter()
                .filter(|(_, k)| *k > p + 1e-6 && *k <= now + 1e-6)
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(s, _)| *s),
            // First reading or a jump back: where the timecode is now.
            _ => latest_before(now),
        }
    }
}

/// Something that is on or off and fades between.
#[derive(Clone, Copy, Debug)]
pub struct Fader {
    pub on: bool,
    since: Instant,
    from: f32,
    secs: f32,
}

impl Fader {
    pub fn new(secs: f32) -> Self {
        Fader {
            on: false,
            since: Instant::now(),
            from: 0.0,
            secs,
        }
    }

    pub fn set(&mut self, on: bool) {
        if on != self.on {
            self.from = self.level();
            self.on = on;
            self.since = Instant::now();
        }
    }

    /// 0 = off, 1 = on.
    pub fn level(&self) -> f32 {
        let t = (self.since.elapsed().as_secs_f32() / self.secs.max(0.001)).clamp(0.0, 1.0);
        let target = if self.on { 1.0 } else { 0.0 };
        self.from + (target - self.from) * t
    }

    pub fn moving(&self) -> bool {
        self.since.elapsed().as_secs_f32() < self.secs
    }
}

/// What is on the output: the slide, the one before during a transition,
/// and the blackout.
#[derive(Debug)]
pub struct Player {
    pub current: Option<usize>,
    /// Build step of the current slide (0: none yet).
    pub step: usize,
    pub previous: Option<usize>,
    pub prev_step: usize,
    /// The picture changed (transition).
    pub since: Instant,
    /// The slide came (builds don't count).
    pub on_slide: Instant,
    pub fade: f32,
    /// How the slide comes (none: a fade).
    pub fx: Option<crate::motion::Fx>,
    pub blackout: bool,
    black_since: Instant,
    black_from: f32,
}

/// Seconds a blackout takes to fade.
pub const BLACKOUT_FADE: f32 = 0.4;

impl Default for Player {
    fn default() -> Self {
        Player {
            current: None,
            step: 0,
            previous: None,
            prev_step: 0,
            since: Instant::now(),
            on_slide: Instant::now(),
            fade: 0.0,
            fx: None,
            blackout: false,
            black_since: Instant::now(),
            black_from: 0.0,
        }
    }
}

impl Player {
    pub fn show(&mut self, slide: Option<usize>, t: Transition) {
        self.show_at(slide, 0, t);
    }

    /// A slide at a build step (the same slide: the next or another step).
    pub fn show_at(&mut self, slide: Option<usize>, step: usize, t: Transition) {
        let step = if slide.is_some() { step } else { 0 };
        if slide == self.current && step == self.step {
            return;
        }
        if slide != self.current {
            self.on_slide = Instant::now();
        }
        self.previous = self.current;
        self.prev_step = self.step;
        self.current = slide;
        self.step = step;
        self.since = Instant::now();
        self.fade = t.secs();
        self.fx = match t {
            Transition::Effect(fx, _) => Some(fx),
            _ => None,
        };
    }

    pub fn set_blackout(&mut self, on: bool) {
        if on != self.blackout {
            self.black_from = self.black_level();
            self.blackout = on;
            self.black_since = Instant::now();
        }
    }

    /// 0 = transition starts, 1 = done.
    pub fn mix(&self) -> f32 {
        if self.fade <= 0.0 {
            1.0
        } else {
            (self.since.elapsed().as_secs_f32() / self.fade).clamp(0.0, 1.0)
        }
    }

    /// 0 = picture, 1 = black.
    pub fn black_level(&self) -> f32 {
        let t = (self.black_since.elapsed().as_secs_f32() / BLACKOUT_FADE).clamp(0.0, 1.0);
        let target = if self.blackout { 1.0 } else { 0.0 };
        self.black_from + (target - self.black_from) * t
    }

    pub fn animating(&self) -> bool {
        self.mix() < 1.0 || {
            let l = self.black_level();
            l > 0.0 && l < 1.0
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn an_atomic_write_replaces_the_file_and_leaves_no_temp_behind() {
        let d = std::env::temp_dir().join(format!("lantern-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("show.lantern");
        write_atomic(&f, b"old").unwrap();
        write_atomic(&f, b"new").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().collect();
        assert_eq!(names.len(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn more_displays_follow_the_main_one() {
        let mut o = Output {
            more: vec![2, 0, 2],
            ..Output::default()
        };
        assert!(o.displays().is_empty(), "no main display: none");
        o.display = Some(0);
        assert_eq!(o.displays(), [0, 2]);
        // Older show files have no list.
        let old: Output = serde_json::from_str(r#"{"display": 1, "ndi": false}"#).unwrap();
        assert_eq!((old.display, old.more.len()), (Some(1), 0));
    }

    #[test]
    fn timecode_text() {
        assert_eq!(parse_tc("01:00:05:12", 25.0), Some(3605.0 + 12.0 / 25.0));
        assert_eq!(parse_tc("00:01:00:00", 30.0), Some(60.0));
        assert_eq!(parse_tc("1:2:3", 25.0), Some(62.0 + 3.0 / 25.0));
        assert_eq!(parse_tc("00:61:00:00", 25.0), None);
        assert_eq!(parse_tc("00:00:00:25", 25.0), None);
        assert_eq!(parse_tc("x", 25.0), None);
        assert_eq!(format_tc(3605.48, 25.0), "01:00:05:12");
        assert_eq!(
            parse_tc(&format_tc(12.0 + 7.0 / 30.0, 30.0), 30.0),
            Some(12.0 + 7.0 / 30.0)
        );
    }

    #[test]
    fn chase_fires_keyframes_and_locates_after_jumps() {
        let keys = [(0, 10.0), (2, 20.0), (5, 30.0)];
        let mut c = Chase::default();
        // First timecode: the latest keyframe before it.
        assert_eq!(c.update(15.0, &keys), Some(0));
        assert_eq!(c.update(15.5, &keys), None);
        assert_eq!(c.update(19.98, &keys), None);
        assert_eq!(c.update(20.02, &keys), Some(2));
        assert_eq!(c.update(20.06, &keys), None);
        // Jump back: locate.
        assert_eq!(c.update(12.0, &keys), Some(0));
        // Jump forward past two keyframes.
        assert_eq!(c.update(40.0, &keys), Some(5));
        // Before the first keyframe: nothing.
        c.reset();
        assert_eq!(c.update(5.0, &keys), None);
    }

    #[test]
    fn slide_settings_follow_edited_presentations() {
        let info = |t: &str| SlideInfo {
            title: t.into(),
            ..SlideInfo::default()
        };
        let mut show = Show::default();
        show.match_slides(&[info("A"), info("B")]);
        show.slides[1].trigger = Trigger::Timecode;
        show.slides[1].tc = "00:00:10:00".into();
        // A slide was inserted in front of B.
        show.match_slides(&[info("A"), info("New"), info("B")]);
        assert_eq!(show.slides[2].trigger, Trigger::Timecode);
        assert_eq!(show.slides[1].trigger, Trigger::Go);
    }

    #[test]
    fn chase_does_not_take_jitter_for_a_jump_back() {
        let keys = [(0, 10.0), (2, 20.0)];
        let mut c = Chase::default();
        assert_eq!(c.update(20.5, &keys), Some(2));
        // The reading runs on between two frames and is put right by the next one, and falls
        // back a little when the timecode stops: a slide sent with GO meanwhile stays.
        assert_eq!(c.update(20.497, &keys), None);
        assert_eq!(c.update(20.3, &keys), None);
        assert_eq!(c.update(20.52, &keys), None);
        // Over a keyframe: it does not come twice.
        let mut c = Chase::default();
        c.update(19.9, &keys);
        assert_eq!(c.update(20.01, &keys), Some(2));
        assert_eq!(c.update(19.99, &keys), None);
        assert_eq!(c.update(20.02, &keys), None);
        // A real jump back still locates.
        assert_eq!(c.update(15.0, &keys), Some(0));
    }

    fn titled(t: &str) -> SlideInfo {
        SlideInfo {
            title: t.into(),
            ..SlideInfo::default()
        }
    }

    /// Slides with these titles, each with its own timecode; then the presentation is edited.
    /// Says which old slide's settings each slide has now.
    fn follow(before: &[&str], after: &[&str]) -> Vec<Option<usize>> {
        let list = |t: &[&str]| t.iter().map(|t| titled(t)).collect::<Vec<_>>();
        let mut show = Show::default();
        show.match_slides(&list(before));
        for (i, s) in show.slides.iter_mut().enumerate() {
            s.tc = i.to_string();
        }
        show.match_slides(&list(after));
        show.slides.iter().map(|s| s.tc.parse().ok()).collect()
    }

    #[test]
    fn slide_settings_follow_slides_with_the_same_title() {
        // One of three "Agenda" slides deleted: the settings after it do not slip.
        assert_eq!(
            follow(
                &["A", "Agenda", "B", "Agenda", "C"],
                &["A", "B", "Agenda", "C"]
            ),
            [Some(0), Some(2), Some(3), Some(4)]
        );
        // A slide put in front of slides without a title.
        assert_eq!(
            follow(&["A", "", "B", ""], &["New", "A", "", "B", ""]),
            [None, Some(0), Some(1), Some(2), Some(3)]
        );
        // Another title: still the same slide.
        assert_eq!(
            follow(&["A", "B", "C"], &["A", "B2", "C"]),
            [Some(0), Some(1), Some(2)]
        );
        // Moved.
        assert_eq!(
            follow(&["A", "B", "C"], &["C", "A", "B"]),
            [Some(2), Some(0), Some(1)]
        );
    }

    #[test]
    fn nonsense_in_a_timecode_field_is_no_timecode() {
        for t in [
            "-1:00:00:00",
            "nan:0:0:0",
            "1:5:00.x",
            "inf:0:0:0",
            "0:0:0:-3",
            "0:1:2e1:0",
        ] {
            assert_eq!(parse_tc(t, 25.0), None, "{t}");
        }
    }

    #[test]
    fn show_file_keeps_the_presentation_relative() {
        let dir = std::env::temp_dir().join(format!("lantern-show-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Show {
            presentation: dir.join("talk.pptx"),
            ..Default::default()
        };
        s.output.ndi = true;
        let f = dir.join("talk.lantern");
        s.save(&f).unwrap();
        assert!(std::fs::read_to_string(&f)
            .unwrap()
            .contains("\"talk.pptx\""));
        assert_eq!(Show::load(&f).unwrap(), s);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn older_files_get_the_automatic_frame_rate() {
        let o: Output = serde_json::from_str(r#"{"display":1,"ndi":false,"fps":30}"#).unwrap();
        assert!(o.fps_auto, "files from before 0.3.4 follow the display");
        assert_eq!(o.display, Some(1));
        let o: Output = serde_json::from_str(r#"{"fps":25,"fps_auto":false}"#).unwrap();
        assert!(!o.fps_auto && o.fps == 25);
    }
}
