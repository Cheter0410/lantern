//! The Lantern window: slide list, live / next, GO, notes, slide settings,
//! and the outputs (full-screen display, NDI).

use crate::deck::{self, Deck, Image, Kind};
use crate::motion::{Dir, Fx};
use crate::office::{self, InstallState};
use crate::osc::{self, Command};
use crate::pptx::{self, SlideInfo, Transition};
use crate::show::{self, Chase, Player, Resolution, Show, TcSource, TransitionCfg, Trigger};
use crate::ui_buttons::{self, button, icon_only, Icon};
use crate::ui_kit::{self, mix, Status};
use crate::{audio, builds, media, ndi, net, timecode};
use egui::{
    pos2, Align, Color32, CornerRadius, Frame, Key, Layout, Margin, Rect, RichText, Sense, Stroke,
    TextureHandle, Vec2,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub(crate) use crate::theme::*;
use displays::Disp;
use motionui::{paint_on_air, Moving, Shape};
use onair::Full;
#[cfg(test)]
pub(crate) use tests::pdf as test_pdf;

/// App settings kept between starts.
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct Settings {
    last: Option<PathBuf>,
    /// Shows opened lately, newest first (start screen).
    recent: Vec<PathBuf>,
    /// Live mode: the show runs, nothing about it can be changed by accident.
    live: bool,
}

#[cfg(test)]
thread_local! {
    /// Each test (on its own thread) keeps its settings in its own folder,
    /// away from the real ones and from the other tests.
    static TEST_CONFIG: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn set_test_config(dir: PathBuf) {
    TEST_CONFIG.with(|c| *c.borrow_mut() = Some(dir));
}

pub(crate) fn settings_file() -> Option<PathBuf> {
    #[cfg(test)]
    {
        let d = TEST_CONFIG.with(|c| c.borrow().clone()).unwrap_or_else(|| {
            std::env::temp_dir().join(format!("lantern-test-config-{}", std::process::id()))
        });
        return Some(d.join("settings.json"));
    }
    #[allow(unreachable_code)]
    if let Some(d) = std::env::var_os("LANTERN_CONFIG_DIR") {
        return Some(PathBuf::from(d).join("settings.json"));
    }
    Some(dirs::config_dir()?.join("lantern").join("settings.json"))
}

impl Settings {
    fn load() -> Self {
        settings_file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    fn save(&self) {
        let Some(f) = settings_file() else { return };
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(t) = serde_json::to_string_pretty(self) {
            let _ = crate::show::write_atomic(&f, t.as_bytes());
        }
    }
}

/// Changes are written this long after they began.
const SAVE_AFTER: Duration = Duration::from_millis(400);

/// A port that was taken is tried again this often (the other program may be gone).
const RETRY: Duration = Duration::from_secs(5);

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Rename a damaged file: `talk.lantern` -> `talk.damaged.lantern` (or `talk.damaged 2.lantern`).
fn put_aside(f: &Path) -> std::io::Result<PathBuf> {
    let stem = f
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut to = f.with_file_name(format!("{stem}.damaged.lantern"));
    let mut n = 2;
    while to.exists() {
        to = f.with_file_name(format!("{stem}.damaged {n}.lantern"));
        n += 1;
    }
    std::fs::rename(f, &to)?;
    Ok(to)
}

/// The show file belonging to a presentation: `talk.pptx` -> `talk.lantern`.
pub fn show_file_for(p: &Path) -> PathBuf {
    p.with_extension("lantern")
}

type Clips = Vec<(usize, Result<media::Clip, String>)>;
type Loaded = Result<(PathBuf, Option<pptx::Info>, Deck, Clips), String>;

struct Loading {
    rx: Receiver<Loaded>,
    status: Arc<Mutex<String>>,
    started: Instant,
}

pub struct App {
    settings: Settings,
    show: Show,
    show_file: Option<PathBuf>,
    /// The show as it was last handed over to be written.
    saved: Option<Show>,
    saver: crate::saver::Saver,
    /// A change not written yet: since when.
    unsaved: Option<Instant>,
    /// Writing failed: try again from then on.
    save_again: Option<Instant>,
    /// Something about the show file the operator has to know (stays until dismissed).
    file_warning: Option<String>,
    slides: Vec<SlideInfo>,
    deck: Option<Deck>,
    loading: Option<Loading>,
    load_error: Option<String>,
    mtime: Option<SystemTime>,
    changed_on_disk: bool,
    last_mtime_check: Instant,
    /// The file's date, asked for on another thread (network drives can take long).
    mtime_rx: Option<Receiver<Option<SystemTime>>>,
    /// Pictures by page of the PDF (a slide has a page per build step).
    thumbs: HashMap<usize, TextureHandle>,
    fulls: HashMap<usize, Full>,
    /// Shapes cut out for the next motions, by page (none: it can't be drawn).
    shapes: HashMap<usize, Option<Shape>>,
    /// The first page after those of the slides.
    extra_from: usize,
    next_pic: u64,
    on_air: onair::OnAir,
    full_size: (u32, u32),
    /// First page of each slide in the PDF.
    first_page: Vec<usize>,
    player: Player,
    chase: Chase,
    tc: timecode::Input,
    osc: Option<osc::Listener>,
    osc_error: Option<(u16, String)>,
    osc_tried: Option<Instant>,
    osc_tx: Sender<Command>,
    osc_rx: Receiver<Command>,
    /// Commands from the web remote (apart, so the log can say so).
    web_tx: Sender<Command>,
    web_rx: Receiver<Command>,
    ndi: Option<ndi::Sender>,
    /// The NDI source before, on its way out.
    ndi_closing: Option<ndi::Closing>,
    ndi_error: Option<String>,
    /// The stage display as an NDI source.
    stage_out: stagewin::StageOut,
    /// The next slide on a display of its own or as an NDI source.
    preview: preview::PreviewOut,
    selected: Option<usize>,
    install: InstallState,
    office_found: Option<PathBuf>,
    office_checked: Instant,
    displays: Vec<Disp>,
    displays_at: Instant,
    settings_open: bool,
    /// Asked to close while Live: the question is on the screen.
    ask_close: bool,
    /// "Close" was the answer.
    close_ok: bool,
    settings_tab: SettingsTab,
    net: net::Net,
    /// When each output window was asked for (by display).
    output_started: HashMap<usize, Instant>,
    message: Option<(String, Instant)>,
    scroll_to_live: bool,
    audio: audio::Output,
    /// Prepared videos by slide.
    clips: HashMap<usize, Result<media::Clip, String>>,
    video: Option<video::VideoNow>,
    /// Last frame of the slide before (for the picture transition).
    prev_video: Option<video::Overlay>,
    /// Videos whose sound is fading out.
    fading: Vec<media::Playing>,
    audio_devices_at: Instant,
    /// Another device was chosen: see whether it has the channels when its answer comes.
    audio_check: bool,
    /// MIDI inputs (for MTC), looked up every few seconds while shown.
    midi_ports: Vec<String>,
    midi_ports_at: Instant,
    /// The test picture on the outputs.
    test: testpic::TestPicture,
    output_test: crate::outputtest::OutputTest,
    /// Output level (decaying peak), left and right.
    meter: [f32; 2],
    /// Start screen, setup wizard or the main window.
    screen: start::Screen,
    start: start::StartState,
    /// Output health: problems with the outputs and inputs.
    health: health::HealthUi,
    /// The stage display's countdown and message.
    stage: stagewin::StageNow,
    /// The web remote's server.
    web: webui::WebUi,
    /// The show log.
    log: logui::LogUi,
}

impl App {
    pub fn new(ctx: &egui::Context, open: Option<PathBuf>) -> Self {
        style(ctx);
        let (osc_tx, osc_rx) = channel();
        let (web_tx, web_rx) = channel();
        let settings = Settings::load();
        let mut app = App {
            settings,
            show: Show::default(),
            show_file: None,
            saved: None,
            saver: crate::saver::Saver::default(),
            unsaved: None,
            save_again: None,
            file_warning: None,
            slides: Vec::new(),
            deck: None,
            loading: None,
            load_error: None,
            mtime: None,
            changed_on_disk: false,
            last_mtime_check: Instant::now(),
            mtime_rx: None,
            thumbs: HashMap::new(),
            fulls: HashMap::new(),
            shapes: HashMap::new(),
            extra_from: 0,
            next_pic: 1,
            on_air: onair::OnAir::default(),
            full_size: (0, 0),
            first_page: Vec::new(),
            player: Player::default(),
            chase: Chase::default(),
            tc: timecode::Input::default(),
            osc: None,
            osc_error: None,
            osc_tried: None,
            osc_tx,
            osc_rx,
            web_tx,
            web_rx,
            ndi: None,
            ndi_closing: None,
            ndi_error: None,
            stage_out: stagewin::StageOut::default(),
            preview: preview::PreviewOut::default(),
            selected: None,
            install: Arc::default(),
            office_found: office::find(),
            office_checked: Instant::now(),
            displays: Vec::new(),
            displays_at: Instant::now() - Duration::from_secs(10),
            settings_open: false,
            ask_close: false,
            close_ok: false,
            settings_tab: SettingsTab::default(),
            net: net::Net::default(),
            output_started: HashMap::new(),
            message: None,
            scroll_to_live: false,
            audio: audio::Output::default(),
            clips: HashMap::new(),
            video: None,
            prev_video: None,
            fading: Vec::new(),
            audio_devices_at: Instant::now() - Duration::from_secs(10),
            audio_check: false,
            midi_ports: Vec::new(),
            midi_ports_at: Instant::now() - Duration::from_secs(10),
            test: testpic::TestPicture::default(),
            output_test: Default::default(),
            meter: [0.0; 2],
            screen: start::Screen::Start,
            start: start::StartState::default(),
            health: health::HealthUi::default(),
            stage: stagewin::StageNow::default(),
            web: webui::WebUi::default(),
            log: logui::LogUi::default(),
        };
        // A file given to open: straight to it. Otherwise the start screen.
        if let Some(p) = open {
            app.open_main(&p, ctx);
        }
        app
    }

    fn note(&mut self, m: impl Into<String>) {
        self.message = Some((m.into(), Instant::now()));
    }

    fn live(&self) -> bool {
        self.settings.live
    }

    /// Edit or Live. Live closes the slide settings and keeps the show as it is.
    fn set_live(&mut self, on: bool) {
        if self.settings.live == on {
            return;
        }
        self.settings.live = on;
        self.settings.save();
        if on {
            self.selected = None;
            self.output_test.stop();
        }
    }

    fn locked(&mut self) {
        self.note("Locked in Live mode – switch to Edit to change it (Ctrl/Cmd+E)");
    }

    // ---------------------------------------------------------------- files

    /// Open a presentation or a show file.
    fn open(&mut self, path: &Path, ctx: &egui::Context) {
        self.save_now();
        let is_show = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lantern"));
        let mut warning = None;
        let (show, file) = if is_show {
            match Show::load(path) {
                Ok(s) => (s, path.to_path_buf()),
                Err(e) => {
                    self.load_error = Some(e);
                    return;
                }
            }
        } else {
            let f = show_file_for(path);
            let mut s = match Show::load(&f) {
                Ok(s) => s,
                Err(e) => {
                    // A show file that can't be read is put aside, never written over.
                    if f.exists() {
                        match put_aside(&f) {
                            Ok(kept) => {
                                warning = Some(format!(
                                    "The show file {} is damaged. It is kept as {}; the slides \
                                     start with fresh settings.",
                                    file_name(&f),
                                    file_name(&kept)
                                ));
                            }
                            Err(_) => {
                                self.load_error = Some(e);
                                return;
                            }
                        }
                    }
                    Show {
                        // Outputs and inputs carry over from the show before.
                        output: self.show.output.clone(),
                        audio: self.show.audio.clone(),
                        timecode: self.show.timecode.clone(),
                        osc_port: self.show.osc_port,
                        ..Show::default()
                    }
                }
            };
            s.presentation = path.to_path_buf();
            (s, f)
        };
        self.show = show;
        self.saved = Some(self.show.clone());
        self.show_file = Some(file.clone());
        self.remember(&file);
        self.file_warning = warning;
        self.forget_slides();
        self.chase.reset();
        self.selected = None;
        self.load(ctx);
    }

    /// Nothing of the show before stays: GO must not play it under the new name.
    fn forget_slides(&mut self) {
        self.player = Player::default();
        self.deck = None;
        self.slides.clear();
        self.first_page.clear();
        self.clips.clear();
        self.video = None;
        self.prev_video = None;
        self.thumbs.clear();
        self.fulls.clear();
        self.shapes.clear();
    }

    /// (Re)load the presentation of the show in the background.
    fn load(&mut self, ctx: &egui::Context) {
        let path = self.show.presentation.clone();
        self.mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        self.mtime_rx = None;
        self.changed_on_disk = false;
        self.load_error = None;
        let status = Arc::new(Mutex::new("Reading the presentation…".to_string()));
        let (tx, rx) = channel();
        let (st, c) = (status.clone(), ctx.clone());
        std::thread::spawn(move || {
            let read = || -> Loaded {
                let is_pdf = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
                let is_pptx = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("pptx"));
                let mut info = if is_pptx {
                    Some(pptx::read(&path)?)
                } else {
                    None
                };
                if crate::showfolder::is_picture(&path) {
                    let bytes =
                        std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                    let c2 = c.clone();
                    let deck = Deck::open_picture(&bytes, move || c2.request_repaint())?;
                    return Ok((path.clone(), None, deck, Vec::new()));
                }
                let say = |s| {
                    if let Ok(mut g) = st.lock() {
                        *g = s;
                    }
                    c.request_repaint();
                };
                let open = |pdf: &Path| {
                    let bytes =
                        std::fs::read(pdf).map_err(|e| format!("{}: {e}", pdf.display()))?;
                    let c2 = c.clone();
                    Deck::open(bytes, move || c2.request_repaint())
                };
                let mut made = None;
                if let Some(i) = info.as_mut() {
                    if i.slides.iter().any(builds::needs_copy) {
                        // Builds and motion: a copy with more slides goes to LibreOffice. If it
                        // can't do that one: without what moves.
                        let whole = expanded(&path, i, true, &say, &open);
                        made = match whole {
                            Some(Err(_)) if i.extra > 0 => expanded(&path, i, false, &say, &open),
                            r => r,
                        };
                        if made.is_none() {
                            i.planned(builds::Copy::default());
                            for s in &mut i.slides {
                                s.builds.clear();
                            }
                        }
                    }
                }
                let deck = match made {
                    Some(d) => d?,
                    None if is_pdf => open(&path)?,
                    None => open(&office::to_pdf(&path, &say)?)?,
                };
                let clips = match &info {
                    Some(i) => video::prepare_clips(&path, i, &|s| {
                        if let Ok(mut g) = st.lock() {
                            *g = s;
                        }
                        c.request_repaint();
                    }),
                    None => Vec::new(),
                };
                Ok((path.clone(), info, deck, clips))
            };
            let r = deck::guarded(|| Some(read()))
                .unwrap_or_else(|| Err("The presentation is damaged and can't be read.".into()));
            let _ = tx.send(r);
            c.request_repaint();
        });
        self.loading = Some(Loading {
            rx,
            status,
            started: Instant::now(),
        });
    }

    fn finish_load(&mut self, r: Loaded) {
        self.loading = None;
        let (path, info, deck, clips) = match r {
            Ok(v) => v,
            Err(e) => {
                self.load_error = Some(e);
                return;
            }
        };
        let visible = info.as_ref().map(|i| i.visible()).unwrap_or_default();
        let extra = info.as_ref().map_or(0, |i| i.extra);
        let pages_of =
            |v: &[SlideInfo]| v.iter().map(|s| s.builds.len() + 1).sum::<usize>() + extra;
        self.slides = if pages_of(&visible) == deck.pages || visible.len() == deck.pages {
            visible
        } else {
            (0..deck.pages)
                .map(|i| SlideInfo {
                    number: i + 1,
                    title: String::new(),
                    notes: String::new(),
                    hidden: false,
                    transition: Transition::Cut,
                    video: None,
                    builds: Vec::new(),
                    morph: None,
                })
                .collect()
        };
        self.clips = if self.slides.iter().any(|s| s.video.is_some()) {
            clips.into_iter().collect()
        } else {
            HashMap::new()
        };
        self.video = None;
        self.prev_video = None;
        let from = self.show.match_slides(&self.slides);
        if self.saved.as_ref().is_some_and(|s| s.slides.is_empty()) {
            self.saved = Some(self.show.clone());
        }
        self.set_pages(deck.pages, extra);
        let tw = 320u32;
        let th = (tw as f32 / deck.aspect).round() as u32;
        // The list shows each slide finished.
        for s in 0..self.slides.len() {
            deck.thumb(self.full_page(s), tw, th);
        }
        self.thumbs.clear();
        self.fulls.clear();
        self.shapes.clear();
        if let Some(c) = self.player.current {
            // The slide on the outputs stays the same one when others came or went before it.
            let now = from
                .iter()
                .position(|f| *f == Some(c))
                .unwrap_or(c)
                .min(self.slides.len().saturating_sub(1));
            self.player.current = (!self.slides.is_empty()).then_some(now);
            self.player.step = self.player.step.min(self.steps_of(now));
        }
        self.player.previous = None;
        self.deck = Some(deck);
        self.note(format!(
            "{} loaded – {} slides",
            path.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
            self.slides.len()
        ));
    }

    fn pick_file(&mut self, ctx: &egui::Context) {
        if let Some(p) = rfd::FileDialog::new()
            .add_filter("Presentations and pictures", &{
                let mut v = crate::showfolder::PRESENTATIONS.to_vec();
                v.push("lantern");
                v
            })
            .pick_file()
        {
            self.open(&p, ctx);
        }
    }

    /// Every frame: write changes, collected for a moment (a slider being dragged).
    fn autosave(&mut self) {
        for r in self.saver.results() {
            self.saved_as(r);
        }
        if self.saved.as_ref() == Some(&self.show) {
            self.unsaved = None;
            return;
        }
        let since = *self.unsaved.get_or_insert_with(Instant::now);
        if since.elapsed() >= SAVE_AFTER
            && !self.saver.busy()
            && self.save_again.is_none_or(|t| Instant::now() >= t)
        {
            self.hand_over();
        }
    }

    fn hand_over(&mut self) {
        let Some(f) = self.show_file.clone() else {
            return;
        };
        match self.show.text(&f) {
            Ok(t) => {
                self.saver.save(f, t);
                self.saved = Some(self.show.clone());
                self.unsaved = None;
            }
            Err(e) => self.saved_as(Err(e)),
        }
    }

    fn saved_as(&mut self, r: Result<(), String>) {
        match r {
            Ok(()) => self.save_again = None,
            Err(e) => {
                self.note(format!("Saving failed: {e}"));
                self.save_again = Some(Instant::now() + Duration::from_secs(3));
                // Not written: a change again.
                self.saved = None;
            }
        }
    }

    /// Write what is not written yet and wait for it (another show, closing).
    pub(crate) fn save_now(&mut self) {
        if self.saved.as_ref().is_some_and(|s| *s != self.show) || self.save_again.is_some() {
            self.hand_over();
        }
        let r = self.saver.finish(Duration::from_secs(5));
        self.saved_as(r);
    }

    // ---------------------------------------------------------------- playback

    fn output_size(&self) -> (u32, u32) {
        if let Some(s) = self.show.output.resolution.size() {
            return s;
        }
        // The main display sets the size; the others show it scaled.
        self.show
            .output
            .display
            .and_then(|d| self.display(d))
            .map(|d| (d.px[0].max(320), d.px[1].max(240)))
            .unwrap_or((1920, 1080))
    }

    /// The display's highest refresh rate, if one is chosen and known.
    fn display_hz(&self) -> Option<u32> {
        self.show
            .output
            .display
            .and_then(|d| self.display(d))
            .and_then(|d| d.hz)
    }

    /// Frames per second of the outputs (display, test picture, videos).
    fn output_fps(&self) -> u32 {
        let o = &self.show.output;
        if o.fps_auto {
            self.display_hz().unwrap_or(60).clamp(24, 240)
        } else {
            o.fps.clamp(1, 240)
        }
    }

    /// NDI's frame rate: automatic follows the display up to 60.
    fn ndi_fps(&self) -> u32 {
        if self.show.output.fps_auto {
            self.output_fps().min(60)
        } else {
            self.output_fps().min(ndi::MAX_FPS)
        }
    }

    fn transition_of(&self, i: usize) -> Transition {
        match self.show.slides.get(i).map(|s| s.transition) {
            Some(TransitionCfg::Cut) => Transition::Cut,
            Some(TransitionCfg::Fade(s)) => Transition::Fade(s),
            Some(TransitionCfg::Effect(fx, s)) => Transition::Effect(fx, s),
            _ => self
                .slides
                .get(i)
                .map(|s| s.transition)
                .unwrap_or(Transition::Cut),
        }
    }

    fn goto(&mut self, slide: Option<usize>) {
        let n = self.slides.len();
        let slide = slide.filter(|s| *s < n);
        let t = slide
            .map(|s| self.transition_of(s))
            .unwrap_or(Transition::Fade(0.5));
        self.player.show(slide, t);
        self.scroll_to_live = true;
    }

    fn next_index(&self) -> Option<usize> {
        let n = self.slides.len();
        match self.player.current {
            None => (n > 0).then_some(0),
            Some(c) => (c + 1 < n).then_some(c + 1),
        }
    }

    fn go(&mut self) {
        if self.go_starts_video() {
            self.start_video();
            return;
        }
        match self.next_cue() {
            Some((s, k)) if Some(s) == self.player.current => self.build_step(k, logui::Why::Go),
            Some((n, _)) => self.goto_by(Some(n), logui::Why::Go),
            None => {}
        }
    }

    fn back(&mut self) {
        if let Some(c) = self.player.current {
            if self.player.step > 0 {
                // A build back.
                self.build_step(self.player.step - 1, logui::Why::Back);
            } else if c > 0 {
                // The slide before, as it was left: finished.
                self.goto_step(c - 1, self.steps_of(c - 1), logui::Why::Back);
            }
        }
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::Go => self.go(),
            Command::Back => self.back(),
            Command::Slide(i) if i >= self.slides.len() => {
                self.note(format!("There is no slide {}", i.saturating_add(1)));
            }
            Command::Slide(i) => self.goto_by(Some(i), logui::Why::Jump),
            Command::First if self.slides.is_empty() => {}
            Command::First => self.goto_by(Some(0), logui::Why::First),
            Command::Reset => self.goto_by(None, logui::Why::Reset),
            Command::TestPicture(true) if self.live() => {
                self.note("Test picture asked for over the network: not in Live mode");
            }
            Command::TestPicture(on) => self.test.on = on,
            Command::Video(v) => self.video_command(v),
            Command::Stage(c) => self.stage_command(c),
            Command::Blackout(v) => {
                let on = v.unwrap_or(!self.player.blackout);
                self.player.set_blackout(on);
            }
        }
    }

    /// Ask for the pictures needed soon (live, previous, next) and forget others.
    fn want_pictures(&mut self) {
        let size = self.output_size();
        if size != self.full_size {
            self.fulls.clear();
            self.shapes.clear();
            self.full_size = size;
        }
        // What moves with the next GO and the one after it.
        let (moving, later) = self.motions_ahead();
        let now = self.motion_pending();
        let Some(deck) = &self.deck else { return };
        let mut want: Vec<usize> = Vec::new();
        want.extend(self.live_page());
        want.extend(self.prev_page());
        want.extend(self.cue_page(self.next_cue()));
        want.extend(moving.pages.iter().copied());
        // The shapes come after these.
        let urgent = want.len();
        want.extend(self.next_index().map(|n| self.page_at(n, 0)));
        if let Some(c) = self.player.current {
            // GO− and the one after next.
            if self.player.step > 0 {
                want.push(self.page_at(c, self.player.step - 1));
            } else if c > 0 {
                want.push(self.full_page(c - 1));
            }
            if c + 2 < self.slides.len() {
                want.push(self.page_at(c + 2, 0));
            }
        }
        want.extend(self.selected.map(|s| self.full_page(s)));
        want.extend(later.pages.iter().copied());
        // In this order: the slide jumped to first.
        let mut jobs: Vec<(usize, Kind)> = want.iter().map(|p| (*p, Kind::Full)).collect();
        let shapes = moving.shapes.iter().map(|p| (*p, Kind::Shape));
        jobs.splice(urgent..urgent, shapes);
        jobs.extend(later.shapes.iter().map(|p| (*p, Kind::Shape)));
        jobs.retain(|(p, kind)| {
            *p < deck.pages
                && match kind {
                    Kind::Shape => !self.shapes.contains_key(p),
                    _ => !self.fulls.contains_key(p),
                }
        });
        let jobs: Vec<_> = jobs
            .into_iter()
            .map(|(p, kind)| (p, size.0, size.1, kind))
            .collect();
        deck.want(&jobs);
        if self.fulls.len() > 8 {
            self.fulls
                .retain(|p, _| want.contains(p) || now.pages.contains(p));
        }
        let wanted = [&now, &moving, &later];
        self.shapes
            .retain(|p, _| wanted.iter().any(|a| a.shapes.contains(p)));
    }

    fn receive_pictures(&mut self, ctx: &egui::Context) {
        let Some(deck) = &self.deck else { return };
        let mut failed = None;
        for r in deck.poll() {
            let size = [r.image.w as usize, r.image.h as usize];
            let ci = match r.kind {
                Kind::Shape => egui::ColorImage::from_rgba_premultiplied(size, &r.image.rgba),
                _ => egui::ColorImage::from_rgba_unmultiplied(size, &r.image.rgba),
            };
            match r.kind {
                Kind::Shape => {
                    // One that can't be drawn is left out: its motion becomes a fade.
                    if r.of != self.full_size {
                        continue;
                    }
                    let shape = (!r.failed).then(|| Shape {
                        tex: ctx.load_texture(
                            format!("shape-{}", r.page),
                            ci,
                            egui::TextureOptions::LINEAR,
                        ),
                        image: r.image,
                        rect: r.rect,
                    });
                    self.shapes.insert(r.page, shape);
                }
                Kind::Thumb => {
                    let t = ctx.load_texture(
                        format!("thumb-{}", r.page),
                        ci,
                        egui::TextureOptions::LINEAR,
                    );
                    self.thumbs.insert(r.page, t);
                }
                Kind::Full => {
                    if (r.image.w, r.image.h) != self.full_size {
                        continue;
                    }
                    let tex = ctx.load_texture(
                        format!("full-{}", r.page),
                        ci,
                        egui::TextureOptions::LINEAR,
                    );
                    self.next_pic += 1;
                    self.fulls.insert(
                        r.page,
                        Full {
                            id: self.next_pic,
                            image: r.image,
                            tex,
                        },
                    );
                    if r.failed {
                        failed = Some(r.page);
                    }
                }
            }
        }
        if let Some(p) = failed {
            let slide = self.first_page.iter().rposition(|f| *f <= p).unwrap_or(p);
            self.note(format!(
                "Slide {} can't be drawn (damaged page) – it is shown black",
                slide + 1
            ));
        }
    }

    fn follow_timecode(&mut self) {
        let Some(r) = self.tc.reading() else { return };
        let keys: Vec<(usize, f64)> = self
            .show
            .slides
            .iter()
            .enumerate()
            .filter(|(_, s)| s.trigger == Trigger::Timecode)
            .filter_map(|(i, s)| Some((i, show::parse_tc(&s.tc, r.fps.round())?)))
            .collect();
        if let Some(i) = self.chase.update(r.secs, &keys) {
            if Some(i) != self.player.current {
                self.goto_by(Some(i), logui::Why::Timecode);
            }
        }
    }

    fn update_ndi(&mut self) {
        let o = &self.show.output;
        if !o.ndi {
            if let Some(s) = self.ndi.take() {
                self.ndi_closing = s.close();
            }
            self.ndi_error = None;
            return;
        }
        let size = self.output_size();
        let fps = self.ndi_fps();
        let o = &self.show.output;
        let name = if o.ndi_name.trim().is_empty() {
            "Lantern".to_string()
        } else {
            o.ndi_name.trim().to_string()
        };
        let fresh = self
            .ndi
            .as_ref()
            .is_some_and(|s| s.name == name && s.size == size && s.fps == fps);
        if !fresh {
            if let Some(s) = self.ndi.take() {
                self.ndi_closing = s.close();
            }
            let mixer = self.audio.mixer.clone();
            let before = self.ndi_closing.take();
            match ndi::Sender::start(&name, size.0, size.1, fps, mixer, before) {
                Ok(s) => {
                    self.ndi = Some(s);
                    self.ndi_error = None;
                }
                Err(e) => {
                    if self.ndi_error.is_none() {
                        self.ndi_error = Some(e);
                    }
                    return;
                }
            }
        }
        if self.ndi.as_ref().is_some_and(ndi::Sender::failed) {
            self.ndi_error = Some(format!(
                "NDI could not make the source \"{name}\". Choose another name or restart Lantern."
            ));
        }
        let p = &self.player;
        let a = &self.on_air;
        let over = |v: Option<&video::Overlay>| v.map(|v| v.for_size(size));
        let (prev_video, video) = self.overlays();
        let scene = ndi::Scene {
            previous: a.prev.as_ref().map(|f| f.image.clone()),
            current: a.cur.as_ref().map(|f| f.image.clone()),
            since: a.since.unwrap_or(p.since),
            fade: a.fade,
            motion: a.motion.as_ref().map(|m| m.motion.clone()),
            black_from: p.black_level(),
            black_to: p.black_level(),
            black_since: Instant::now(),
            black_fade: show::BLACKOUT_FADE,
            previous_video: over(prev_video),
            current_video: over(video),
            test: self.test_for_ndi(),
        };
        if let Some(s) = &self.ndi {
            s.set(scene);
        }
    }

    fn update_osc(&mut self, ctx: &egui::Context) {
        let port = self.show.osc_port;
        if self.osc.as_ref().map(|l| l.port) != Some(port)
            && (self.osc_error.as_ref().is_none_or(|(p, _)| *p != port)
                || self.osc_tried.is_none_or(|t| t.elapsed() > RETRY))
        {
            self.osc = None;
            self.osc_tried = Some(Instant::now());
            let c = ctx.clone();
            match osc::Listener::start(port, self.osc_tx.clone(), move || c.request_repaint()) {
                Ok(l) => {
                    self.osc = Some(l);
                    self.osc_error = None;
                }
                Err(e) => self.osc_error = Some((port, e)),
            }
        }
        while let Ok(c) = self.osc_rx.try_recv() {
            self.command_from(logui::Origin::Osc, c);
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.text_edit_focused() {
            return;
        }
        // Fresh presses only (a key held down must not run through the slides), and none that
        // belong to a shortcut (Cmd+P, Cmd+B).
        // One key does one thing: with a button or slider in focus (Tab), the keys that work it
        // are its own.
        let focused = ctx.memory(|m| m.focused().is_some());
        let taken = move |k: Key| {
            focused
                && matches!(
                    k,
                    Key::Space
                        | Key::Enter
                        | Key::ArrowLeft
                        | Key::ArrowRight
                        | Key::ArrowUp
                        | Key::ArrowDown
                )
        };
        let fresh = |i: &egui::InputState, k: Key| {
            !taken(k) && i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. }
                    if *key == k && !modifiers.command && !modifiers.ctrl && !modifiers.alt)
            })
        };
        let (go, back, black, first, open, settings, reload, escape, mode) = ctx.input(|i| {
            let any = |ks: &[Key]| ks.iter().any(|k| fresh(i, *k));
            (
                any(&[
                    Key::Space,
                    Key::ArrowRight,
                    Key::ArrowDown,
                    Key::PageDown,
                    Key::Enter,
                    Key::N,
                ]),
                any(&[
                    Key::ArrowLeft,
                    Key::ArrowUp,
                    Key::PageUp,
                    Key::Backspace,
                    Key::P,
                ]),
                any(&[Key::B, Key::Period]),
                any(&[Key::Home]),
                i.modifiers.command && i.key_pressed(Key::O),
                i.modifiers.command && i.key_pressed(Key::Comma),
                i.modifiers.command && i.key_pressed(Key::R),
                i.key_pressed(Key::Escape),
                i.modifiers.command && i.key_pressed(Key::E),
            )
        });
        if mode {
            self.set_live(!self.live());
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::L)) {
            self.log.open = !self.log.open;
        }
        // K: play / pause the live slide's video or sound.
        if ctx.input(|i| fresh(i, Key::K)) {
            self.video_command(osc::VideoCmd::Toggle);
        }
        if (open || reload) && self.live() {
            self.locked();
        } else if reload && self.deck.is_some() {
            self.load(ctx);
        }
        if escape {
            if self.ask_close {
                self.ask_close = false;
            } else if self.settings_open {
                self.settings_open = false;
            } else {
                self.selected = None;
            }
        }
        if go {
            self.go();
        }
        if back {
            self.back();
        }
        if black {
            let on = !self.player.blackout;
            self.player.set_blackout(on);
        }
        if first {
            self.goto_by(Some(0), logui::Why::First);
        }
        if open && !self.live() {
            self.pick_file(ctx);
        }
        if settings {
            self.settings_open = !self.settings_open;
        }
    }

    fn tex(&self, p: Option<usize>) -> Option<&TextureHandle> {
        p.and_then(|p| self.fulls.get(&p)).map(|f| &f.tex)
    }

    // ---------------------------------------------------------------- output window

    /// The output windows: the main display and the others with the same picture.
    fn output_window(&mut self, ctx: &egui::Context) {
        let outs = self.show.output.displays();
        self.output_started.retain(|d, _| outs.contains(d));
        if outs.is_empty() {
            return;
        }
        let (mut prev, mut cur) = (
            self.on_air.prev.as_ref().map(|f| f.tex.clone()),
            self.on_air.cur.as_ref().map(|f| f.tex.clone()),
        );
        let (mut mix, mut black) = (self.on_air.mix(), self.player.black_level());
        let motion = self
            .on_air
            .motion
            .clone()
            .filter(|_| self.test.tex.is_none());
        let (pv, cv) = self.overlays();
        let (mut pv, mut cv) = (pv.cloned(), cv.cloned());
        if let Some(t) = &self.test.tex {
            (prev, cur, mix, black, pv, cv) = (None, Some(t.clone()), 1.0, 0.0, None, None);
        }
        let zoom = ctx.zoom_factor().max(0.1);
        let borderless =
            cfg!(target_os = "macos") || std::env::var_os("LANTERN_BORDERLESS").is_some();
        for (n, m) in outs.into_iter().enumerate() {
            let Some(d) = self.display(m).cloned() else {
                // Back later: the same moment to start.
                self.output_started.remove(&m);
                continue;
            };
            // Give the display a moment after switching on (fullscreen on macOS).
            let since = *self.output_started.entry(m).or_insert_with(Instant::now);
            if since.elapsed() < Duration::from_millis(300) {
                ctx.request_repaint_after(Duration::from_millis(100));
                continue;
            }
            let title = output_title(n);
            let mut b = egui::ViewportBuilder::default().with_title(title.clone());
            if borderless {
                b = b
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_position([d.pos[0] / zoom, d.pos[1] / zoom])
                    .with_inner_size([d.size[0] / zoom, d.size[1] / zoom])
                    .with_window_level(egui::WindowLevel::AlwaysOnTop);
            } else {
                b = b.with_fullscreen(true).with_monitor(d.system.unwrap_or(m));
            }
            let mut closed = false;
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of(("lantern-output", m)),
                b,
                |ui, _| {
                    let rect = ui.ctx().content_rect();
                    let painter = ui.ctx().layer_painter(egui::LayerId::background());
                    paint_on_air(
                        &painter,
                        rect,
                        motion.as_ref(),
                        prev.as_ref(),
                        cur.as_ref(),
                        mix,
                        black,
                        pv.as_ref(),
                        cv.as_ref(),
                    );
                    ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                    if ui.ctx().input(|i| i.viewport().close_requested()) {
                        closed = true;
                    }
                },
            );
            if borderless {
                crate::platform::raise_output_windows(
                    &title,
                    [d.pos[0], d.pos[1], d.size[0], d.size[1]],
                );
            }
            if closed {
                let o = &mut self.show.output;
                if n == 0 {
                    o.display = None;
                } else {
                    o.more.retain(|x| *x != m);
                }
            }
        }
    }

    // ---------------------------------------------------------------- UI parts

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Narrow: the symbols alone (the word is their tooltip).
        let roomy = ui.available_width() > 1180.0;
        let tool = |icon, text: &str| {
            if roomy {
                button(icon, text).quiet()
            } else {
                icon_only(icon, text).quiet()
            }
        };
        // The right side first: a long file name then gives way, not the buttons.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(tool(Icon::Settings, "Settings").selected(self.settings_open))
                .on_hover_text("Outputs, timecode, network (Ctrl/Cmd+,)")
                .clicked()
            {
                self.settings_open = !self.settings_open;
            }
            if ui
                .add(tool(Icon::List, "Log").selected(self.log.open))
                .on_hover_text(
                    "Show log: every cue, blackout, video, problem and note (Ctrl/Cmd+L)",
                )
                .clicked()
            {
                self.log.open = !self.log.open;
            }
            if !self.live()
                && ui
                    .add(tool(Icon::Grid, "Shows"))
                    .on_hover_text("Back to the start screen: new, open, migrate")
                    .clicked()
            {
                self.back_to_start();
            }
            if !self.live()
                && ui
                    .add(tool(Icon::Folder, "Open"))
                    .on_hover_text(
                        "PowerPoint, Keynote, OpenDocument, PDF or a picture (Ctrl/Cmd+O)",
                    )
                    .clicked()
            {
                self.pick_file(&ctx);
            }
            ui.add_space(4.0);
            let mut live = self.live();
            mode_switch(ui, &mut live);
            self.set_live(live);
            ui.add_space(8.0);
            if !self.live() && roomy {
                ui.label(RichText::new(clock()).monospace().size(15.0).color(MUTED));
                ui.add_space(4.0);
            }
            // Outputs and timecode: a shape and a word each.
            if self.show.output.ndi {
                let ok = self.ndi.is_some();
                status(ui, "NDI", if ok { OK } else { DANGER }).on_hover_text(
                    self.ndi_error.clone().unwrap_or_else(|| {
                        let who = match self.ndi.as_ref().and_then(|n| n.receivers()) {
                            Some(1) => " · 1 receiver".to_string(),
                            Some(n) => format!(" · {n} receivers"),
                            None => String::new(),
                        };
                        format!("Sending as \"{}\"{who}", self.ndi_name())
                    }),
                );
            }
            let on: Vec<String> = self
                .show
                .output
                .displays()
                .into_iter()
                .filter(|d| self.display(*d).is_some())
                .map(|d| (d + 1).to_string())
                .collect();
            match on.len() {
                0 => {}
                1 => {
                    status(ui, &format!("Display {}", on[0]), OK);
                }
                _ => {
                    status(ui, &format!("Displays {}", on.join(", ")), OK)
                        .on_hover_text("The same picture on each");
                }
            }
            let tc = self.show.timecode.source != TcSource::Off && !self.live();
            // Problems (display gone, no NDI receiver, timecode stopped, sound device gone): a
            // badge with the list. It leaves room for what stands left of it.
            let keep = 90.0 + if tc { 110.0 } else { 0.0 } + if self.test.on { 300.0 } else { 0.0 };
            self.health_badge(ui, keep);
            if tc {
                let (text, color) = match self.tc.reading() {
                    None => ("--:--:--:--".to_string(), MUTED),
                    Some(r) => (
                        show::format_tc(r.secs, r.fps),
                        if r.running { TC } else { MUTED },
                    ),
                };
                ui.add_space(4.0);
                ui.label(RichText::new(text).monospace().size(15.0).color(color))
                    .on_hover_text(self.tc.status());
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new("Lantern").size(17.0).color(AMBER));
                ui.add_space(4.0);
                // Test picture on: said in the bar (nothing below moves).
                self.test_badge(ui);
                if (self.deck.is_some() || self.loading.is_some()) && ui.available_width() > 60.0 {
                    let name = self.show_name();
                    let count = match self.slides.len() {
                        0 => String::new(),
                        1 => "1 slide".to_string(),
                        n => format!("{n} slides"),
                    };
                    let room = ui.available_width();
                    let count_w = if count.is_empty() || room < 170.0 {
                        0.0
                    } else {
                        80.0
                    };
                    ui.scope(|ui| {
                        ui.set_max_width(room - count_w);
                        ui.add(
                            egui::Label::new(RichText::new(name).color(ui_kit::c::TEXT_STRONG))
                                .truncate(),
                        );
                    });
                    if count_w > 0.0 {
                        ui.label(RichText::new(count).color(MUTED));
                    }
                }
            });
        });
    }

    /// GO−, GO+ on the left; Blackout and Reset far away on the right,
    /// apart and in their own colours, so they are not hit by mistake. The
    /// sizes come from the width (see `TransportLayout`): nothing overlaps,
    /// and when it is too narrow Blackout and Reset go to a row of their own.
    fn transport(&mut self, ui: &mut egui::Ui, next: Option<(usize, usize)>) {
        let l = TransportLayout::for_width(ui.available_width());
        let h = l.height;
        let row = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    add(ui)
                },
            );
        };
        row(ui, &mut |ui| {
            if show_button(
                ui,
                Vec2::new(l.go_back, h),
                Icon::Previous,
                ("GO\u{2212}", None),
                Look::quiet(AMBER),
                true,
            )
            .on_hover_text("One slide back: left arrow, Page Up")
            .clicked()
            {
                self.back();
            }
            ui.add_space(l.gap);
            self.go_button(ui, next, l.go, h);
            if !l.two_rows {
                ui.add_space(ui.available_width() - l.right_width());
                self.blackout_reset(ui, &l);
            }
        });
        if l.two_rows {
            ui.add_space(10.0);
            row(ui, &mut |ui| {
                ui.add_space(ui.available_width() - l.right_width());
                self.blackout_reset(ui, &l);
            });
        }
    }

    fn go_button(&mut self, ui: &mut egui::Ui, next: Option<(usize, usize)>, w: f32, h: f32) {
        let starts_video = self.go_starts_video();
        let can_go = next.is_some() || starts_video;
        let what: String = match next {
            _ if starts_video => "Play video".into(),
            Some(n) => self.cue_label(n),
            None => "End".into(),
        };
        let look = Look {
            body: GO,
            block: mix(GO, ui_kit::c::INK, 0.86),
            mark: GO,
            word: ui_kit::c::INK,
        };
        if show_button(
            ui,
            Vec2::new(w, h),
            Icon::Next,
            ("GO+", Some(&what)),
            look,
            can_go,
        )
        .on_hover_text("Space, right arrow, Page Down or clicker")
        .clicked()
        {
            self.go();
        }
    }

    fn blackout_reset(&mut self, ui: &mut egui::Ui, l: &TransportLayout) {
        let h = l.height;
        let bo = self.player.blackout;
        let look = if bo {
            Look {
                body: MODE_LIVE,
                block: mix(MODE_LIVE, ui_kit::c::INK, 0.7),
                mark: Color32::WHITE,
                word: Color32::WHITE,
            }
        } else {
            Look {
                block: MODE_LIVE,
                mark: Color32::WHITE,
                ..Look::quiet(DANGER)
            }
        };
        if show_button(
            ui,
            Vec2::new(l.blackout, h),
            Icon::EyeOff,
            (if bo { "Blackout on" } else { "Blackout" }, None),
            look,
            true,
        )
        .on_hover_text("Black picture, the slide stays (key B)")
        .clicked()
        {
            self.player.set_blackout(!bo);
        }
        // A clear gap with a line between the two.
        ui.add_space(l.apart);
        let (line, _) = ui.allocate_exact_size(Vec2::new(1.0, h - 14.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, LINE);
        ui.add_space(l.apart);
        if show_button(
            ui,
            Vec2::new(l.reset, h),
            Icon::Stop,
            ("Reset", None),
            Look::quiet(MUTED),
            true,
        )
        .on_hover_text("Ends the show: back to black before the first slide")
        .clicked()
        {
            self.goto_by(None, logui::Why::Reset);
        }
    }

    fn ndi_name(&self) -> String {
        let n = self.show.output.ndi_name.trim();
        if n.is_empty() {
            "Lantern".into()
        } else {
            n.into()
        }
    }

    fn slide_list(&mut self, ui: &mut egui::Ui) {
        let next = self.next_index();
        let mut clicked: Option<usize> = None;
        let mut double: Option<usize> = None;
        let scroll = std::mem::take(&mut self.scroll_to_live);
        let aspect = self.deck.as_ref().map(|d| d.aspect).unwrap_or(16.0 / 9.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, s) in self.slides.iter().enumerate() {
                    let live = self.player.current == Some(i);
                    let is_next = next == Some(i);
                    let sel = self.selected == Some(i);
                    let tw = 96.0;
                    let th = tw / aspect;
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), th + 14.0),
                        Sense::click(),
                    );
                    let p = ui.painter();
                    let fill = if live {
                        CURRENT_BG
                    } else if is_next {
                        NEXT_BG
                    } else if sel {
                        CARD
                    } else if resp.hovered() {
                        HOVER
                    } else {
                        Color32::TRANSPARENT
                    };
                    p.rect_filled(rect, 2.0, fill);
                    let accent = if live {
                        Some(CURRENT)
                    } else if is_next {
                        Some(NEXT)
                    } else {
                        None
                    };
                    if let Some(c) = accent.or(sel.then_some(AMBER)) {
                        ui_kit::row_edge(p, rect, c);
                    }
                    if sel {
                        p.rect_stroke(rect, 2.0, Stroke::new(1.0, AMBER), egui::StrokeKind::Inside);
                    }
                    p.text(
                        rect.left_top() + Vec2::new(12.0, 8.0),
                        egui::Align2::LEFT_TOP,
                        format!("{}", i + 1),
                        egui::FontId::monospace(12.0),
                        if live {
                            CURRENT_TEXT
                        } else {
                            accent.unwrap_or(MUTED)
                        },
                    );
                    let thumb = Rect::from_min_size(
                        rect.left_top() + Vec2::new(36.0, 7.0),
                        Vec2::new(tw, th),
                    );
                    match self.thumbs.get(&self.full_page(i)) {
                        Some(t) => {
                            p.image(t.id(), thumb, full_uv(), Color32::WHITE);
                        }
                        None => {
                            p.rect_filled(thumb, 2.0, Color32::BLACK);
                        }
                    }
                    p.rect_stroke(
                        thumb,
                        2.0,
                        Stroke::new(1.0, LINE),
                        egui::StrokeKind::Outside,
                    );
                    // Title (two lines at most) and one quiet line about the trigger.
                    let tx = thumb.right() + 10.0;
                    let width = (rect.right() - tx - 8.0).max(20.0);
                    let title = if s.title.is_empty() {
                        format!("Slide {}", s.number)
                    } else {
                        s.title.clone()
                    };
                    let mut job = egui::text::LayoutJob::single_section(
                        title,
                        egui::TextFormat::simple(egui::FontId::proportional(14.0), TEXT),
                    );
                    job.wrap = egui::text::TextWrapping {
                        max_width: width,
                        max_rows: 2,
                        break_anywhere: false,
                        overflow_character: Some('…'),
                    };
                    let g = p.layout_job(job);
                    let gh = g.rect.height();
                    p.galley(pos2(tx, rect.top() + 7.0), g, TEXT);
                    let cfg = self.show.slides.get(i);
                    let (meta, mc) = match cfg.map(|c| c.trigger) {
                        Some(Trigger::Timecode) => {
                            let tc = cfg.map(|c| c.tc.as_str()).unwrap_or("");
                            (
                                format!("TC {}", if tc.is_empty() { "missing" } else { tc }),
                                TC,
                            )
                        }
                        _ => ("GO".to_string(), MUTED),
                    };
                    let mut x = tx;
                    let y = rect.top() + 11.0 + gh;
                    // On air and next also say so, not only by colour.
                    let state = if live {
                        Some(("On air", CURRENT_TEXT))
                    } else if is_next {
                        Some(("Next", NEXT))
                    } else {
                        None
                    };
                    if let Some((word, color)) = state {
                        let r = p.text(
                            pos2(x, y),
                            egui::Align2::LEFT_TOP,
                            word,
                            egui::FontId::proportional(12.0),
                            color,
                        );
                        x = r.right() + 8.0;
                    }
                    let r = p.text(
                        pos2(x, y),
                        egui::Align2::LEFT_TOP,
                        meta,
                        egui::FontId::proportional(12.0),
                        mc,
                    );
                    x = r.right() + 8.0;
                    if !s.builds.is_empty() {
                        let n = s.builds.len();
                        let r = p.text(
                            pos2(x, y),
                            egui::Align2::LEFT_TOP,
                            if n == 1 {
                                "1 build".to_string()
                            } else {
                                format!("{n} builds")
                            },
                            egui::FontId::proportional(12.0),
                            MUTED,
                        );
                        x = r.right() + 8.0;
                    }
                    if !s.notes.is_empty() {
                        p.text(
                            pos2(x, y),
                            egui::Align2::LEFT_TOP,
                            "Note",
                            egui::FontId::proportional(12.0),
                            MUTED,
                        );
                    }
                    let resp = if s.notes.is_empty() {
                        resp
                    } else {
                        resp.on_hover_text(&s.notes)
                    };
                    if scroll && live {
                        resp.scroll_to_me(Some(Align::Center));
                    }
                    if resp.double_clicked() {
                        double = Some(i);
                    } else if resp.clicked() {
                        clicked = Some(i);
                    }
                }
            });
        if let Some(i) = clicked.filter(|_| !self.live()) {
            // Clicking the selected slide again closes its settings.
            self.selected = if self.selected == Some(i) {
                None
            } else {
                Some(i)
            };
        }
        if let Some(i) = double {
            self.goto_by(Some(i), logui::Why::Clicked);
        }
    }

    fn center(&mut self, ui: &mut egui::Ui) {
        if self.live() {
            self.clock_strip(ui);
            ui.add_space(14.0);
        }
        let next = self.next_cue();
        let avail = ui.available_size();
        let aspect = {
            let (w, h) = self.output_size();
            w as f32 / h as f32
        };
        let gap = 16.0;
        // Live big, next smaller beside it; together at most about half the
        // height, and never so big that the rows below (video bar, GO, notes,
        // the stage row) are pushed out of the window.
        let below = 64.0 + 82.0 + 134.0 + if self.stage_shown() { 72.0 } else { 0.0 };
        let max_h = (avail.y * 0.5).min(avail.y - below - 30.0).max(120.0);
        let live_w = ((avail.x - gap) * 0.64).min(max_h * aspect).max(160.0);
        let next_w = ((avail.x - gap) * 0.36).min(live_w * 0.62).max(100.0);
        let total = self.slides.len();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(live_w);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("On air").color(CURRENT_TEXT));
                    let what = match self.player.current {
                        Some(c) if self.steps_of(c) > 0 => format!(
                            "Slide {} of {total} · build {}/{}",
                            c + 1,
                            self.player.step,
                            self.steps_of(c)
                        ),
                        Some(c) => format!("Slide {} of {total}", c + 1),
                        None => "Black".into(),
                    };
                    ui.label(RichText::new(what).small().color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some((left, playing)) = self.video_left() {
                            ui.label(
                                RichText::new(format!(
                                    "video {}{}",
                                    if playing { "-" } else { "" },
                                    media::fmt_time(left)
                                ))
                                .small()
                                .monospace()
                                .color(
                                    if playing && !self.video_paused() {
                                        CURRENT
                                    } else {
                                        MUTED
                                    },
                                ),
                            )
                            .on_hover_text(if playing {
                                "Video: time left"
                            } else {
                                "Video: length (not started)"
                            });
                        }
                        if self.player.current.is_some() {
                            let s = self.player.on_slide.elapsed().as_secs();
                            ui.label(
                                RichText::new(format!("{}:{:02}", s / 60, s % 60))
                                    .small()
                                    .monospace()
                                    .color(MUTED),
                            )
                            .on_hover_text("Time on this slide");
                        }
                    });
                });
                let (r, _) =
                    ui.allocate_exact_size(Vec2::new(live_w, live_w / aspect), Sense::hover());
                let (pv, cv) = self.overlays();
                match &self.test.tex {
                    Some(t) => {
                        paint_output(ui.painter(), r, None, Some(t), 1.0, 0.0, None, None);
                    }
                    None => paint_on_air(
                        ui.painter(),
                        r,
                        self.on_air.motion.as_ref(),
                        self.on_air.prev.as_ref().map(|f| &f.tex),
                        self.on_air.cur.as_ref().map(|f| &f.tex),
                        self.on_air.mix(),
                        self.player.black_level(),
                        pv,
                        cv,
                    ),
                }
                ui.painter().rect_stroke(
                    r,
                    2.0,
                    Stroke::new(
                        2.0,
                        if self.player.blackout {
                            DANGER
                        } else {
                            CURRENT
                        },
                    ),
                    egui::StrokeKind::Outside,
                );
                if self.player.blackout {
                    ui.painter().text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        "Blackout",
                        egui::FontId::proportional(24.0),
                        DANGER,
                    );
                }
            });
            ui.add_space(gap);
            ui.vertical(|ui| {
                ui.set_width(next_w);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Next").color(NEXT));
                    if let Some(n) = next {
                        ui.label(RichText::new(self.cue_label(n)).small().color(MUTED));
                    }
                });
                let (r, _) =
                    ui.allocate_exact_size(Vec2::new(next_w, next_w / aspect), Sense::hover());
                paint_output(
                    ui.painter(),
                    r,
                    None,
                    self.tex(self.cue_page(next)),
                    1.0,
                    0.0,
                    None,
                    None,
                );
                ui.painter()
                    .rect_stroke(r, 2.0, Stroke::new(1.0, NEXT), egui::StrokeKind::Outside);
                if next.is_none() {
                    ui.painter().text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        "End",
                        egui::FontId::proportional(18.0),
                        MUTED,
                    );
                }
                if let Some((n, k)) = next {
                    ui.add_space(4.0);
                    let title = self
                        .slides
                        .get(n)
                        .map(|s| s.title.clone())
                        .unwrap_or_default();
                    if !title.is_empty() {
                        ui.add(egui::Label::new(RichText::new(title)).truncate());
                    }
                    let cfg = self.show.slides.get(n);
                    let t = match cfg.map(|c| c.trigger).unwrap_or_default() {
                        _ if k > 0 => "build on this slide, comes with GO".to_string(),
                        Trigger::Go => "comes with GO".to_string(),
                        Trigger::Timecode => {
                            format!("comes at TC {}", cfg.map(|s| s.tc.as_str()).unwrap_or(""))
                        }
                    };
                    ui.label(RichText::new(t).small().color(MUTED));
                }
            });
        });
        // The live slide's video or sound: play, pause, timeline.
        self.video_transport(ui);
        ui.add_space(14.0);
        self.transport(ui, next);
        ui.add_space(14.0);
        // Speaker notes of the live slide.
        let stage_on = self.stage_shown();
        let notes = self
            .player
            .current
            .and_then(|c| self.slides.get(c))
            .map(|s| s.notes.as_str())
            .unwrap_or("");
        Frame::new()
            .fill(PANEL)
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let stage_row = if stage_on { 72.0 } else { 0.0 };
                ui.set_min_height((ui.available_height() - 28.0 - stage_row).max(40.0));
                heading(ui, "Notes");
                ui.add_space(2.0);
                // Leave room for the stage row below.
                let max = (ui.available_height() - stage_row - 14.0).max(24.0);
                egui::ScrollArea::vertical()
                    .max_height(max)
                    .min_scrolled_height(24.0)
                    .show(ui, |ui| {
                        if notes.is_empty() {
                            ui.label(RichText::new("No notes on this slide").color(MUTED));
                        } else {
                            ui.label(RichText::new(notes).size(19.0));
                        }
                    });
            });
        if stage_on {
            ui.add_space(8.0);
            self.stage_controls(ui);
        }
    }

    /// Live: big clocks across the top (time of day, timecode, time on the
    /// slide, slide count), drawn like Show Master's clock strip.
    fn clock_strip(&mut self, ui: &mut egui::Ui) {
        let h = (ui.available_height() * 0.13).clamp(78.0, 112.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
        let gap = 8.0;
        // Timecode needs the most room.
        let weights = [1.0, 1.4, 0.8, 0.7, 0.9];
        let total: f32 = weights.iter().sum();
        let avail = rect.width() - gap * (weights.len() as f32 - 1.0);
        let mut x = rect.left();
        let cells: Vec<Rect> = weights
            .iter()
            .map(|w| {
                let width = avail * w / total;
                let r = Rect::from_min_size(pos2(x, rect.top()), Vec2::new(width, h));
                x += width + gap;
                r
            })
            .collect();
        // One digit size for all of them (calmer than four sizes).
        let digits_h = (h - 30.0) * 0.95;
        let fit = |i: usize, chars: usize| fit_digits(chars, cells[i].width() - 24.0, digits_h);
        let size = fit(0, 8)
            .min(fit(1, 11))
            .min(fit(2, 5))
            .min(fit(3, 7))
            .min(fit(4, 6));

        clock_cell(ui, cells[0], "Time of day", &clock(), TEXT, None, size);

        let src = self.show.timecode.source;
        let reading = self.tc.reading();
        let (tc, tc_color, accent) = match (src, reading) {
            (TcSource::Off, _) => ("--:--:--:--".to_string(), MUTED, None),
            (_, None) => ("--:--:--:--".to_string(), MUTED, None),
            (_, Some(r)) => (
                show::format_tc(r.secs, r.fps),
                if r.running { TEXT } else { MUTED },
                r.running.then_some(CURRENT),
            ),
        };
        let free = clock_cell(ui, cells[1], "Timecode", &tc, tc_color, accent, size);
        let (badge_text, badge_color, on) = match (src, reading) {
            (TcSource::Off, _) => ("Off".to_string(), MUTED, false),
            (_, None) => ("No signal".to_string(), DANGER, true),
            (s, Some(r)) => (
                format!(
                    "{} {}{}",
                    match s {
                        TcSource::Ltc => "LTC",
                        TcSource::Midi => "MTC",
                        _ => "RTP-MIDI",
                    },
                    r.fps.round(),
                    if r.running { "" } else { " stopped" }
                ),
                if r.running { OK } else { WARN },
                r.running,
            ),
        };
        badge(
            ui,
            free.right(),
            free.center().y,
            &badge_text,
            on,
            badge_color,
        )
        .on_hover_text(self.tc.status());

        let on_slide = self.player.current.map(|_| {
            let s = self.player.on_slide.elapsed().as_secs();
            format!("{}:{:02}", s / 60, s % 60)
        });
        clock_cell(
            ui,
            cells[2],
            "On this slide",
            on_slide.as_deref().unwrap_or("-:--"),
            if on_slide.is_some() { TEXT } else { MUTED },
            None,
            size,
        );
        let count = match self.player.current {
            Some(c) => format!("{}/{}", c + 1, self.slides.len()),
            None => format!("-/{}", self.slides.len()),
        };
        clock_cell(
            ui,
            cells[3],
            "Slide",
            &count,
            if self.player.current.is_some() {
                TEXT
            } else {
                MUTED
            },
            self.player.current.map(|_| CURRENT),
            size,
        );
        // Video: time left, and the sound level along the bottom.
        let paused = self.video_paused();
        let (text, color, accent) = match self.video_left() {
            Some((left, true)) if paused => (format!("-{}", media::fmt_time(left)), MUTED, None),
            Some((left, true)) => (format!("-{}", media::fmt_time(left)), TEXT, Some(CURRENT)),
            Some((len, false)) => (media::fmt_time(len), MUTED, None),
            None => ("-:--".to_string(), MUTED, None),
        };
        let free = clock_cell(ui, cells[4], "Video", &text, color, accent, size);
        if self.go_starts_video() {
            badge(
                ui,
                free.right(),
                free.center().y,
                "Waits for GO",
                true,
                NEXT,
            );
        } else if paused {
            badge(ui, free.right(), free.center().y, "Paused", false, TEXT);
        }
        let m = Rect::from_min_max(
            pos2(cells[4].left() + 12.0, cells[4].bottom() - 12.0),
            pos2(cells[4].right() - 12.0, cells[4].bottom() - 5.0),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(m), |ui| {
            video::meter(ui, self.meter, m.size())
                .on_hover_text(format!("Sound out: {}", self.audio.status));
        });
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.selected.filter(|i| *i < self.show.slides.len()) else {
            return;
        };
        let reading = self.tc.reading();
        let file_t = self
            .slides
            .get(i)
            .map(|s| s.transition)
            .unwrap_or(Transition::Cut);
        let title = self
            .slides
            .get(i)
            .map(|s| s.title.clone())
            .unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Slide {}", i + 1))
                    .size(17.0)
                    .color(ui_kit::c::TEXT_STRONG),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(icon_only(Icon::Close, "Close (Esc)").quiet().small())
                    .clicked()
                {
                    self.selected = None;
                }
            });
        });
        if !title.is_empty() {
            ui.add(egui::Label::new(RichText::new(title).color(MUTED)).truncate());
        }
        ui.add_space(6.0);
        if let Some(t) = self.thumbs.get(&self.full_page(i)) {
            let w = ui.available_width();
            let aspect = self.deck.as_ref().map(|d| d.aspect).unwrap_or(16.0 / 9.0);
            ui.add(
                egui::Image::new(t)
                    .fit_to_exact_size(Vec2::new(w, w / aspect))
                    .corner_radius(2),
            );
        }
        ui.add_space(6.0);
        if ui
            .add(button(Icon::Play, "Show now"))
            .on_hover_text("Also: double-click in the list")
            .clicked()
        {
            self.goto_by(Some(i), logui::Why::Clicked);
        }
        let cfg = &mut self.show.slides[i];
        section(ui, "Trigger");
        segmented(
            ui,
            &mut cfg.trigger,
            &[
                (Trigger::Go, Icon::Next, "GO"),
                (Trigger::Timecode, Icon::Clock, "Timecode"),
            ],
        );
        match cfg.trigger {
            Trigger::Go => {
                ui.label(
                    RichText::new("With the GO button, a key, a clicker or OSC.")
                        .small()
                        .color(MUTED),
                );
            }
            Trigger::Timecode => {
                ui.horizontal(|ui| {
                    let fps = reading.map(|r| r.fps.round()).unwrap_or(30.0);
                    let ok = cfg.tc.is_empty() || show::parse_tc(&cfg.tc, fps).is_some();
                    ui.add(
                        egui::TextEdit::singleline(&mut cfg.tc)
                            .hint_text("HH:MM:SS:FF")
                            .font(egui::TextStyle::Monospace)
                            .desired_width(118.0)
                            .text_color(if ok { TEXT } else { DANGER }),
                    );
                    if let Some(r) = reading {
                        if ui
                            .add(button(Icon::Clock, "Current TC").quiet())
                            .on_hover_text("Take the timecode running right now")
                            .clicked()
                        {
                            cfg.tc = show::format_tc(r.secs, r.fps);
                        }
                    }
                });
                if self.show.timecode.source == TcSource::Off {
                    ui.label(
                        RichText::new("The timecode input is off (Settings › Timecode).")
                            .small()
                            .color(WARN),
                    );
                }
            }
        }
        section(ui, "Transition");
        let mut kind = match cfg.transition {
            TransitionCfg::FromFile => 0,
            TransitionCfg::Cut => 1,
            TransitionCfg::Fade(_) => 2,
            TransitionCfg::Effect(..) => 3,
        };
        segmented(
            ui,
            &mut kind,
            &[
                (0, Icon::File, "As in file"),
                (1, Icon::Right, "Cut"),
                (2, Icon::Light, "Fade"),
                (3, Icon::Next, "Effect"),
            ],
        );
        let mut secs = match cfg.transition {
            TransitionCfg::Fade(s) | TransitionCfg::Effect(_, s) => s,
            _ => 0.7,
        };
        let mut fx = match (cfg.transition, file_t) {
            (TransitionCfg::Effect(fx, _), _) => fx,
            // Changing the one of the file starts with it.
            (_, Transition::Effect(fx, _)) if fx != Fx::Morph => fx,
            _ => Fx::Push(Dir::Left),
        };
        match kind {
            0 => {
                ui.label(
                    RichText::new(match file_t {
                        Transition::Cut => "In the file: cut".to_string(),
                        Transition::Fade(s) => format!("In the file: fade {s:.1} s"),
                        Transition::Effect(fx, s) => {
                            let way = fx.variants().into_iter().find(|(f, _)| *f == fx);
                            let way = way
                                .map_or(String::new(), |(_, w)| format!(" ({})", w.to_lowercase()));
                            format!("In the file: {}{way} {s:.1} s", fx.name().to_lowercase())
                        }
                    })
                    .small()
                    .color(MUTED),
                );
            }
            2 | 3 => {
                if kind == 3 {
                    effect_choice(ui, &mut fx);
                }
                ui.add(
                    egui::Slider::new(&mut secs, 0.1..=5.0)
                        .suffix(" s")
                        .step_by(0.1),
                );
            }
            _ => {}
        }
        cfg.transition = match kind {
            1 => TransitionCfg::Cut,
            2 => TransitionCfg::Fade(secs),
            3 => TransitionCfg::Effect(fx, secs),
            _ => TransitionCfg::FromFile,
        };
        self.inspector_video(ui, i);
        let notes = self
            .slides
            .get(i)
            .map(|s| s.notes.clone())
            .unwrap_or_default();
        if !notes.is_empty() {
            section(ui, "Notes");
            ui.label(RichText::new(notes).color(MUTED));
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .fixed_size([
                700.0f32.min(ctx.content_rect().width() - 60.0),
                480.0f32.min(ctx.content_rect().height() - 100.0),
            ])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(
                Frame::window(&ctx.global_style())
                    .fill(PANEL)
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    // The pages, one under the other.
                    ui.vertical(|ui| {
                        ui.set_width(SETTINGS_TABS);
                        for (t, icon, label) in [
                            (SettingsTab::Output, Icon::Screen, "Output"),
                            (SettingsTab::Audio, Icon::Sound, "Audio"),
                            (SettingsTab::Timecode, Icon::Clock, "Timecode"),
                            (SettingsTab::Stage, Icon::User, "Stage"),
                            (SettingsTab::Network, Icon::Network, "Network"),
                            (SettingsTab::Program, Icon::Settings, "Program"),
                        ] {
                            let on = self.settings_tab == t;
                            if ui
                                .add(button(icon, label).selected(on).min_width(SETTINGS_TABS))
                                .clicked()
                            {
                                self.settings_tab = t;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.vertical(|ui| self.settings_page(ui));
                });
            });
        self.settings_open = open;
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        let live = self.live();
        if live {
            ui.label(
                RichText::new("Live: view only. Switch to Edit to change anything (Ctrl/Cmd+E).")
                    .color(DANGER),
            );
            ui.add_space(6.0);
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_enabled_ui(!live, |ui| match self.settings_tab {
                    SettingsTab::Output => self.settings_output(ui),
                    SettingsTab::Timecode => self.settings_timecode(ui),
                    SettingsTab::Network => self.settings_network(ui),
                    SettingsTab::Program => self.settings_program(ui),
                    SettingsTab::Audio => self.settings_audio(ui),
                    SettingsTab::Stage => self.settings_stage(ui),
                });
            });
    }

    fn settings_output(&mut self, ui: &mut egui::Ui) {
        let hz = self.display_hz();
        let o = &mut self.show.output;
        let label = |d: Option<usize>, ds: &[Disp]| match d {
            None => "Off".to_string(),
            Some(i) => match ds.get(i) {
                Some(x) if x.system.is_none() => {
                    format!("{} – {} (not connected)", i + 1, x.name)
                }
                Some(x) => format!(
                    "{} – {} ({}×{}){}",
                    i + 1,
                    x.name,
                    x.px[0],
                    x.px[1],
                    if x.here { " · Lantern is here" } else { "" }
                ),
                None => format!("{} (not connected)", i + 1),
            },
        };
        egui::Grid::new("out")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Display").color(MUTED));
                egui::ComboBox::from_id_salt("display")
                    .width(320.0)
                    .selected_text(label(o.display, &self.displays))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut o.display, None, "Off");
                        for i in 0..self.displays.len() {
                            ui.selectable_value(
                                &mut o.display,
                                Some(i),
                                label(Some(i), &self.displays),
                            );
                        }
                    });
                ui.end_row();
                // More displays with the same picture.
                if let Some(main) = o.display {
                    ui.label(RichText::new("Also on").color(MUTED));
                    ui.horizontal_wrapped(|ui| {
                        let mut list: Vec<usize> = (0..self.displays.len())
                            .chain(o.more.iter().copied())
                            .filter(|d| *d != main)
                            .collect();
                        list.sort_unstable();
                        list.dedup();
                        if list.is_empty() {
                            ui.label(
                                RichText::new("No other display connected")
                                    .small()
                                    .color(MUTED),
                            );
                        }
                        for i in list {
                            let mut on = o.more.contains(&i);
                            let text = if self.displays.get(i).is_some_and(|d| d.system.is_some()) {
                                format!("Display {}", i + 1)
                            } else {
                                format!("Display {} (not connected)", i + 1)
                            };
                            if ui
                                .checkbox(&mut on, text)
                                .on_hover_text(label(Some(i), &self.displays))
                                .changed()
                            {
                                if on {
                                    o.more.push(i);
                                    o.more.sort_unstable();
                                } else {
                                    o.more.retain(|d| *d != i);
                                }
                            }
                        }
                    });
                    ui.end_row();
                }
                ui.label(RichText::new("Resolution").color(MUTED));
                egui::ComboBox::from_id_salt("res")
                    .width(320.0)
                    .selected_text(o.resolution.label())
                    .show_ui(ui, |ui| {
                        for r in Resolution::ALL {
                            ui.selectable_value(&mut o.resolution, r, r.label());
                        }
                    });
                ui.end_row();
                ui.label(RichText::new("NDI").color(MUTED));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut o.ndi, "send as");
                    ui.add_enabled(
                        o.ndi,
                        egui::TextEdit::singleline(&mut o.ndi_name)
                            .hint_text("Lantern")
                            .desired_width(160.0),
                    );
                    ui.hyperlink_to(RichText::new("ndi.video").small(), ndi::SITE);
                });
                ui.end_row();
                ui.label(RichText::new("Frame rate").color(MUTED));
                let auto_label = match hz {
                    Some(hz) => format!("Highest of the display ({hz})"),
                    None => "Highest of the display (60)".to_string(),
                };
                let shown = if o.fps_auto {
                    auto_label.clone()
                } else {
                    format!("{} frames/s", o.fps)
                };
                egui::ComboBox::from_id_salt("fps")
                    .width(320.0)
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(o.fps_auto, auto_label).clicked() {
                            o.fps_auto = true;
                        }
                        let mut rates = vec![24, 25, 30, 50, 60, 100, 120, 144];
                        if let Some(hz) = hz {
                            if !rates.contains(&hz) {
                                rates.push(hz);
                                rates.sort_unstable();
                            }
                        }
                        for r in rates {
                            let too_fast = hz.is_some_and(|hz| r > hz);
                            let text = if too_fast {
                                format!("{r} frames/s (more than the display shows)")
                            } else {
                                format!("{r} frames/s")
                            };
                            if ui
                                .selectable_label(!o.fps_auto && o.fps == r, text)
                                .clicked()
                            {
                                o.fps_auto = false;
                                o.fps = r;
                            }
                        }
                    });
                ui.end_row();
            });
        ui.add_space(6.0);
        if self.show.output.ndi {
            if let Some(e) = &self.ndi_error {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(e).color(DANGER));
                    ui.hyperlink_to("Get NDI Tools", ndi::WEBSITE);
                });
            } else if self.ndi.is_some() {
                let (w, h) = self.output_size();
                ui.label(
                    RichText::new(format!(
                        "NDI source \"{}\" sending {w}×{h} at {} frames/s",
                        self.ndi_name(),
                        self.ndi_fps()
                    ))
                    .color(OK),
                );
            }
        }
        ui.label(RichText::new(ndi::TRADEMARK).small().color(MUTED));
        self.test_switch(ui);
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "The output shows only the slides – no symbols, no mouse pointer. Displays \
                 under \"Also on\" show the same picture, scaled to fit.",
            )
            .small()
            .color(MUTED),
        );
        self.settings_preview(ui);
    }

    fn settings_timecode(&mut self, ui: &mut egui::Ui) {
        let t = &mut self.show.timecode;
        segmented(
            ui,
            &mut t.source,
            &[
                (TcSource::Off, Icon::Power, "Off"),
                (TcSource::Ltc, Icon::Sound, "LTC (Audio)"),
                (TcSource::Midi, Icon::Music, "MTC (MIDI input)"),
                (TcSource::RtpMidi, Icon::Network, "MTC (network)"),
            ],
        );
        ui.add_space(8.0);
        match t.source {
            TcSource::Off => {
                ui.label(
                    RichText::new(
                        "Without timecode all slides run with GO. Slides triggered by timecode wait.",
                    )
                    .color(MUTED),
                );
            }
            TcSource::Ltc => {
                if self.audio_devices_at.elapsed() > Duration::from_secs(3) {
                    self.audio_devices_at = Instant::now();
                    self.audio.look(&self.show.audio.device);
                }
                egui::Grid::new("ltc")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Input").color(MUTED));
                        let shown = if t.ltc_device.is_empty() {
                            "Default".to_string()
                        } else {
                            t.ltc_device.clone()
                        };
                        egui::ComboBox::from_id_salt("ltcdev")
                            .width(300.0)
                            .selected_text(shown)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut t.ltc_device, String::new(), "Default");
                                for d in &self.audio.lists().inputs {
                                    ui.selectable_value(&mut t.ltc_device, d.clone(), d);
                                }
                            });
                        ui.end_row();
                        ui.label(RichText::new("Channel").color(MUTED));
                        let mut ch = t.ltc_channel + 1;
                        ui.add(egui::DragValue::new(&mut ch).range(1..=64));
                        t.ltc_channel = ch - 1;
                        ui.end_row();
                        ui.label(RichText::new("Level").color(MUTED));
                        let l = self.tc.level();
                        ui.add(egui::ProgressBar::new(l.min(1.0)).desired_width(220.0));
                        ui.end_row();
                    });
            }
            TcSource::Midi => {
                if self.midi_ports_at.elapsed() > Duration::from_secs(2) {
                    self.midi_ports_at = Instant::now();
                    self.midi_ports = timecode::midi_inputs();
                }
                egui::Grid::new("midi")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Input").color(MUTED));
                        let shown = if t.midi_port.is_empty() {
                            "First MIDI input".to_string()
                        } else {
                            t.midi_port.clone()
                        };
                        egui::ComboBox::from_id_salt("midiport")
                            .width(300.0)
                            .selected_text(shown)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut t.midi_port,
                                    String::new(),
                                    "First MIDI input",
                                );
                                for p in &self.midi_ports {
                                    ui.selectable_value(&mut t.midi_port, p.clone(), p);
                                }
                            });
                        ui.end_row();
                    });
                ui.add_space(6.0);
                if self.midi_ports.is_empty() {
                    ui.label(RichText::new("No MIDI input on this computer.").color(WARN));
                }
                ui.label(
                    RichText::new(
                        "From a program on this Mac (Show Master, a DAW): send MTC to an IAC bus – Audio MIDI Setup › MIDI Studio › IAC Driver › \"Device is online\" – and pick that bus here. On Windows use a loopback driver such as loopMIDI.",
                    )
                    .small()
                    .color(MUTED),
                );
            }
            TcSource::RtpMidi => {
                egui::Grid::new("rtp")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Session").color(MUTED));
                        ui.text_edit_singleline(&mut t.rtp_name);
                        ui.end_row();
                        ui.label(RichText::new("Port").color(MUTED));
                        ui.add(egui::DragValue::new(&mut t.rtp_port).range(1024..=65000));
                        ui.end_row();
                    });
                ui.add_space(6.0);
                let peers = self.tc.connected();
                if peers.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "Not connected yet. In Show Master, connect the session \"{}\" under MIDI – or pick one here:",
                            t.rtp_name
                        ))
                        .color(MUTED),
                    );
                } else {
                    ui.label(RichText::new(format!("Connected to {}", peers.join(", "))).color(OK));
                }
                let mut connect: Option<String> = None;
                for (name, addr) in self.net.rtp_sessions() {
                    if name == t.rtp_name {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.label(&name);
                        ui.label(RichText::new(&addr).small().color(MUTED));
                        if !peers.contains(&name)
                            && ui
                                .add(button(Icon::Link, "Connect").quiet().small())
                                .clicked()
                        {
                            connect = Some(addr.clone());
                        }
                    });
                }
                if let Some(a) = connect {
                    if let Err(e) = self.tc.connect(&a) {
                        self.note(e);
                    }
                }
            }
        }
        if self.show.timecode.source != TcSource::Off {
            ui.add_space(8.0);
            ui.label(RichText::new(self.tc.status()).small().color(MUTED));
        }
    }

    fn settings_network(&mut self, ui: &mut egui::Ui) {
        section(ui, "Show Master");
        ui.label(
            RichText::new(format!(
                "Show Master finds this computer on the network as \"{}\": Lantern cue › Network.",
                self.net.name()
            ))
            .color(MUTED),
        );
        if let Some(ip) = local_ip() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("IP address").color(MUTED));
                ui.label(RichText::new(ip).monospace());
            });
        }
        if let Some(p) = self.net.problem() {
            ui.label(
                RichText::new(format!(
                    "Network discovery disturbed: {p} – enter the IP address instead."
                ))
                .small()
                .color(WARN),
            );
        }
        self.settings_web(ui);
        section(ui, "Remote control (OSC)");
        ui.horizontal(|ui| {
            ui.label(RichText::new("UDP port").color(MUTED));
            ui.add(egui::DragValue::new(&mut self.show.osc_port).range(1024..=65000));
            match (&self.osc, &self.osc_error) {
                (Some(_), _) => {
                    ui.label(RichText::new("receiving").color(OK));
                }
                (None, Some((_, e))) => {
                    ui.label(RichText::new(e).color(DANGER));
                }
                _ => {}
            }
        });
        ui.add_space(4.0);
        egui::Grid::new("osc_cmds")
            .num_columns(2)
            .spacing([16.0, 4.0])
            .show(ui, |ui| {
                for (a, what) in [
                    ("/lantern/go", "next slide"),
                    ("/lantern/back", "previous slide"),
                    ("/lantern/slide <n>", "show slide n"),
                    ("/lantern/first", "first slide"),
                    ("/lantern/blackout [0|1]", "blackout (no value: toggle)"),
                    ("/lantern/testpicture [0|1]", "test picture (not in Live)"),
                    (
                        "/lantern/reset",
                        "black before the first slide (also /clear)",
                    ),
                ] {
                    ui.label(RichText::new(a).small().monospace());
                    ui.label(RichText::new(what).small().color(MUTED));
                    ui.end_row();
                }
            });
    }

    fn settings_program(&mut self, ui: &mut egui::Ui) {
        section(ui, "LibreOffice");
        match &self.office_found {
            Some(p) => {
                ui.label(
                    RichText::new("Installed – PowerPoint files are converted with it.")
                        .color(MUTED),
                );
                ui.label(RichText::new(p.display().to_string()).small().color(MUTED));
            }
            None => {
                ui.label(
                    RichText::new(
                        "Not installed – needed for PowerPoint files (PDFs work without it).",
                    )
                    .color(WARN),
                );
            }
        }
        section(ui, "FFmpeg");
        match media::ffmpeg() {
            Some(p) => {
                ui.label(RichText::new("Found – plays the videos in presentations.").color(MUTED));
                ui.label(RichText::new(p.display().to_string()).small().color(MUTED));
            }
            None => {
                ui.label(
                    RichText::new(
                        "Not found – slides with a video show its first frame. The Lantern packages ship FFmpeg; otherwise install it (e.g. brew install ffmpeg).",
                    )
                    .color(WARN),
                );
            }
        }
        section(ui, "Presentation");
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.deck.is_some(), button(Icon::Refresh, "Reload").quiet())
                .on_hover_text("Ctrl/Cmd+R")
                .clicked()
            {
                self.load(&ctx);
            }
            if let Some(f) = &self.show_file {
                ui.label(
                    RichText::new(format!(
                        "Settings saved in {}",
                        f.file_name()
                            .map(|n| n.to_string_lossy())
                            .unwrap_or_default()
                    ))
                    .small()
                    .color(MUTED),
                );
            }
        });
        section(ui, "Keys");
        egui::Grid::new("keys")
            .num_columns(2)
            .spacing([16.0, 4.0])
            .show(ui, |ui| {
                for (k, what) in [
                    (
                        "Space · Right arrow · Page Down · Enter",
                        "GO+ (next slide)",
                    ),
                    (
                        "Left arrow · Page Up · Backspace",
                        "GO\u{2212} (slide back)",
                    ),
                    ("B", "Blackout"),
                    ("K", "Play / pause the video or sound"),
                    ("Home", "First slide"),
                    ("Esc", "Close the slide settings"),
                    ("Ctrl/Cmd+E", "Switch between Edit and Live"),
                ] {
                    ui.label(RichText::new(k).small());
                    ui.label(RichText::new(what).small().color(MUTED));
                    ui.end_row();
                }
            });
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!("Lantern {}", env!("CARGO_PKG_VERSION")))
                .small()
                .color(MUTED),
        );
        section(ui, "NDI");
        ui.label(RichText::new(ndi::TRADEMARK).color(MUTED));
        ui.label(
            RichText::new(
                "Lantern uses the NDI runtime installed on this computer and does not include it. \
                 The NDI runtime is licensed under its own terms; Lantern is not a product of \
                 Vizrt NDI AB. The terms for the NDI parts are in the NOTICE file.",
            )
            .small()
            .color(MUTED),
        );
        ui.horizontal(|ui| {
            ui.hyperlink_to("ndi.video", ndi::SITE);
            ui.hyperlink_to("NDI Tools", ndi::WEBSITE);
            ui.hyperlink_to("NDI SDK licence", ndi::LICENSE);
        });
    }

    /// One line at the top of the centre: LibreOffice missing, file changed,
    /// errors, loading.
    fn banners(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.office_found.is_none() {
            let st = self.install.lock().map(|s| s.clone()).unwrap_or_default();
            banner(ui, WARN, |ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("LibreOffice is missing").color(WARN));
                    ui.label("It is needed to open PowerPoint files exactly as they look.");
                    ui.horizontal_wrapped(|ui| {
                        if st.running {
                            match st.progress {
                                Some(p) => {
                                    ui.add(
                                        egui::ProgressBar::new(p)
                                            .desired_width(140.0)
                                            .show_percentage(),
                                    );
                                }
                                None => {
                                    ui.spinner();
                                }
                            }
                            ui.label(RichText::new(&st.text).small());
                        } else {
                            if ui
                                .add(button(Icon::Import, "Install now").primary())
                                .clicked()
                            {
                                office::install(self.install.clone());
                            }
                            if ui.link("Download page").clicked() {
                                office::open_url(office::DOWNLOAD_PAGE);
                            }
                            if let Some(e) = &st.error {
                                ui.label(RichText::new(e).small().color(DANGER));
                            } else if !st.text.is_empty() {
                                ui.label(RichText::new(&st.text).small());
                            }
                        }
                    });
                });
            });
        }
        if let Some(w) = self.file_warning.clone() {
            banner(ui, WARN, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(button(Icon::Check, "OK").quiet().small()).clicked() {
                        self.file_warning = None;
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(w).wrap());
                    });
                });
            });
        }
        let video_errors = self.clips.values().filter(|c| c.is_err()).count();
        if video_errors > 0 && self.loading.is_none() {
            let first = self
                .clips
                .values()
                .find_map(|c| c.as_ref().err().cloned())
                .unwrap_or_default();
            banner(ui, WARN, |ui| {
                ui.label(
                    RichText::new(if video_errors == 1 {
                        "1 video can't play:".to_string()
                    } else {
                        format!("{video_errors} videos can't play:")
                    })
                    .color(WARN),
                );
                ui.add(egui::Label::new(first).wrap());
            });
        }
        if self.changed_on_disk && self.loading.is_none() {
            banner(ui, TC, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.live() {
                        ui.label(
                            RichText::new("Reload works in Edit mode")
                                .small()
                                .color(MUTED),
                        );
                    } else if ui.add(button(Icon::Refresh, "Reload").small()).clicked() {
                        self.load(&ctx);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new("The presentation has changed.").wrap());
                    });
                });
            });
        }
        if let Some(l) = &self.loading {
            if self.deck.is_some() {
                let s = l.status.lock().map(|s| s.clone()).unwrap_or_default();
                banner(ui, MUTED, |ui| {
                    ui.spinner();
                    ui.label(s);
                });
            }
        }
        if let (Some(e), true) = (&self.load_error, self.deck.is_some()) {
            let e = e.clone();
            banner(ui, DANGER, |ui| {
                ui.label(RichText::new(e).color(DANGER));
            });
        }
    }

    /// Short messages, bottom right, without moving anything.
    fn toast(&self, ctx: &egui::Context) {
        let Some((m, at)) = &self.message else { return };
        let age = at.elapsed().as_secs_f32();
        if age > 4.0 {
            return;
        }
        let alpha = ((4.0 - age) / 0.5).clamp(0.0, 1.0);
        egui::Area::new(egui::Id::unique("toast"))
            // Bottom centre: clear of the side panels (the log's note field).
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -24.0])
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_opacity(alpha);
                Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, LINE))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(m).wrap_mode(egui::TextWrapMode::Extend));
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.28);
            ui.label(RichText::new("Lantern").size(38.0).color(AMBER));
            ui.label(
                RichText::new("Presentations for the stage")
                    .size(15.0)
                    .color(MUTED),
            );
            ui.add_space(26.0);
            if let Some(l) = &self.loading {
                ui.spinner();
                let s = l.status.lock().map(|s| s.clone()).unwrap_or_default();
                ui.label(
                    RichText::new(format!("{s}  ({} s)", l.started.elapsed().as_secs()))
                        .color(MUTED),
                );
                return;
            }
            if let Some(e) = &self.load_error {
                ui.label(RichText::new(e).color(DANGER));
                ui.add_space(10.0);
            }
            if ui
                .add(button(Icon::Folder, "Open presentation").primary().large())
                .clicked()
            {
                self.pick_file(&ctx);
            }
            ui.add_space(10.0);
            ui.label(
                RichText::new("or drop a file here  ·  PowerPoint, Keynote, PDF, pictures")
                    .color(MUTED),
            );
        });
    }
}

/// Width of the page list in the settings.
const SETTINGS_TABS: f32 = 128.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum SettingsTab {
    #[default]
    Output,
    Audio,
    Timecode,
    Stage,
    Network,
    Program,
}

/// The address other computers reach this one at (no packet is sent).
fn local_ip() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

/// The window title of the n-th output (0: the main one).
fn output_title(n: usize) -> String {
    if n == 0 {
        "Lantern Output".to_string()
    } else {
        format!("Lantern Output {}", n + 1)
    }
}

fn full_uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

/// The deck of the copy with a slide for each build, and with `motion` pages for what moves.
/// None: no copy can be made.
fn expanded(
    path: &Path,
    info: &mut pptx::Info,
    motion: bool,
    say: &dyn Fn(String),
    open: &dyn Fn(&Path) -> Result<Deck, String>,
) -> Option<Result<Deck, String>> {
    let f = office::fingerprint(path).ok()?;
    let copy = office::cache_dir().join("builds").join(format!("{f}.pptx"));
    info.planned(builds::expand(path, &copy, motion).ok()?);
    let deck = office::to_pdf(&copy, say).and_then(|p| open(&p));
    let visible = info.slides.iter().filter(|s| !s.hidden);
    let pages = visible.map(|s| s.builds.len() + 1).sum::<usize>() + info.extra;
    Some(match deck {
        Ok(d) if motion && d.pages != pages => Err("pages are missing".into()),
        d => d,
    })
}

/// The effect of a transition and which way it runs.
fn effect_choice(ui: &mut egui::Ui, fx: &mut Fx) {
    let kind = |f: &Fx| std::mem::discriminant(f);
    egui::ComboBox::from_id_salt("transitionfx")
        .selected_text(fx.name())
        .width(180.0)
        .show_ui(ui, |ui| {
            for f in Fx::CHOICES {
                if ui
                    .selectable_label(kind(&f) == kind(fx), f.name())
                    .clicked()
                    && kind(&f) != kind(fx)
                {
                    *fx = f;
                }
            }
        });
    let ways = fx.variants();
    if ways.is_empty() {
        return;
    }
    let now = ways.iter().find(|(f, _)| f == fx).map(|(_, n)| *n);
    // A direction that only files have.
    let now = now.unwrap_or(match fx {
        Fx::Push(d) | Fx::Wipe(d) | Fx::Cover(d) | Fx::Uncover(d) => d.label(),
        _ => "As in file",
    });
    egui::ComboBox::from_id_salt("transitionway")
        .selected_text(now)
        .width(180.0)
        .show_ui(ui, |ui| {
            for (f, name) in ways {
                ui.selectable_value(fx, f, name);
            }
        });
}

/// Draw the output picture: previous slide, the current one faded over it, blackout on top.
#[allow(clippy::too_many_arguments)]
fn paint_output(
    p: &egui::Painter,
    rect: Rect,
    prev: Option<&TextureHandle>,
    cur: Option<&TextureHandle>,
    mix: f32,
    black: f32,
    prev_video: Option<&video::Overlay>,
    cur_video: Option<&video::Overlay>,
) {
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    p.rect_filled(rect, 0.0, Color32::BLACK);
    let fit = |t: &TextureHandle| {
        let [w, h] = t.size();
        let (s, ox, oy) = deck::fit(
            w as f32,
            h as f32,
            rect.width().round() as u32,
            rect.height().round() as u32,
        );
        Rect::from_min_size(
            rect.min + Vec2::new(ox as f32, oy as f32),
            Vec2::new(w as f32 * s, h as f32 * s),
        )
    };
    // A video over its slide, placed in the slide picture's pixels.
    let over = |t: &TextureHandle, v: Option<&video::Overlay>, tint: Color32| {
        if let Some(v) = v {
            let r = fit(t);
            let sx = r.width() / v.of.0.max(1) as f32;
            let sy = r.height() / v.of.1.max(1) as f32;
            let vr = Rect::from_min_size(
                r.min + Vec2::new(v.at.0 as f32 * sx, v.at.1 as f32 * sy),
                Vec2::new(v.size.0 as f32 * sx, v.size.1 as f32 * sy),
            );
            p.image(v.tex.id(), vr, uv, tint);
        }
    };
    if mix < 1.0 {
        if let Some(t) = prev {
            p.image(t.id(), fit(t), uv, Color32::WHITE);
            over(t, prev_video, Color32::WHITE);
        }
    }
    if let Some(t) = cur {
        let a = (mix.clamp(0.0, 1.0) * 255.0).round() as u8;
        p.image(t.id(), fit(t), uv, Color32::from_white_alpha(a));
        over(t, cur_video, Color32::from_white_alpha(a));
    } else if mix < 1.0 && prev.is_some() {
        // Fading to black (cleared).
        p.rect_filled(rect, 0.0, Color32::from_black_alpha((mix * 255.0) as u8));
    }
    if black > 0.0 {
        p.rect_filled(
            rect,
            0.0,
            Color32::from_black_alpha((black.clamp(0.0, 1.0) * 255.0).round() as u8),
        );
    }
}

/// A status mark (its shape says the same as its colour) and a label.
fn status(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    let font = egui::FontId::proportional(13.0);
    let g = ui.painter().layout_no_wrap(text.to_string(), font, TEXT);
    let size = Vec2::new(g.size().x + 18.0, 22.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    let mark = Rect::from_center_size(pos2(r.left() + 6.0, r.center().y), Vec2::splat(11.0));
    ui_kit::status_mark(ui.painter(), mark, status_of(color));
    ui.painter().galley(
        pos2(r.left() + 16.0, r.center().y - g.size().y / 2.0),
        g,
        TEXT,
    );
    resp
}

/// The status a colour stands for.
fn status_of(color: Color32) -> Status {
    match color {
        OK => Status::Ok,
        WARN => Status::Warn,
        DANGER => Status::Error,
        CURRENT | TC => Status::Active,
        _ => Status::Off,
    }
}

/// Colours of a [`show_button`].
#[derive(Clone, Copy)]
struct Look {
    body: Color32,
    block: Color32,
    mark: Color32,
    word: Color32,
}

impl Look {
    /// Grey, with a hint of `own` in the block.
    fn quiet(own: Color32) -> Look {
        Look {
            body: HOVER,
            block: mix(HOVER, own, 0.22),
            mark: own,
            word: ui_kit::c::TEXT_STRONG,
        }
    }
}

/// A button of the show row: the suite's symbol block, of exactly this size, with large words and
/// what it does under them.
fn show_button(
    ui: &mut egui::Ui,
    size: Vec2,
    icon: Icon,
    (word, sub): (&str, Option<&str>),
    look: Look,
    enabled: bool,
) -> egui::Response {
    let enabled = enabled && ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (r, resp) = ui.allocate_exact_size(size, sense);
    let name = match sub {
        Some(s) => format!("{word} {s}"),
        None => word.to_string(),
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
    let shade = |c: Color32| {
        if enabled && resp.is_pointer_button_down_on() {
            mix(c, ui_kit::c::INK, 0.18)
        } else if enabled && resp.hovered() {
            mix(c, Color32::WHITE, 0.10)
        } else {
            c
        }
    };
    let look = if enabled {
        look
    } else {
        Look {
            body: CARD,
            block: HOVER,
            mark: ui_kit::c::OFF,
            word: MUTED,
        }
    };
    let p = ui.painter();
    p.rect_filled(r, 4.0, shade(look.body));
    let block_w = r.height().min(r.width() * 0.36);
    let block = Rect::from_min_size(r.min, Vec2::new(block_w, r.height()));
    let left = CornerRadius {
        ne: 0,
        se: 0,
        ..CornerRadius::same(4)
    };
    p.rect_filled(block, left, look.block);
    let mark = Rect::from_center_size(block.center(), Vec2::splat(block_w * 0.46));
    ui_buttons::paint(p, mark, icon, look.mark);
    let pad = (r.width() * 0.05).clamp(6.0, 14.0);
    let text = Rect::from_min_max(
        pos2(block.right() + pad, r.top()),
        r.max - Vec2::new(pad, 0.0),
    );
    let line = |s: &str, size: f32, w: f32| {
        let mut job = egui::text::LayoutJob::single_section(
            s.to_string(),
            egui::TextFormat::simple(egui::FontId::proportional(size), look.word),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(w);
        p.layout_job(job)
    };
    let p = ui.painter();
    match sub {
        // Wide: the word large, what comes at the right.
        Some(s) if r.width() >= 230.0 => {
            let a = line(word, 26.0, text.width());
            let b = line(s, 14.0, (text.width() - a.size().x - 12.0).max(20.0));
            let (ah, bh) = (a.size().y, b.size().y);
            let right = text.right() - b.size().x;
            p.galley(pos2(text.left(), text.center().y - ah / 2.0), a, look.word);
            p.galley(pos2(right, text.center().y - bh / 2.0), b, look.word);
        }
        Some(s) => {
            let a = line(word, 22.0, text.width());
            let b = line(s, 12.0, text.width());
            let top = text.center().y - (a.size().y + b.size().y) / 2.0;
            let mid = top + a.size().y;
            p.galley(pos2(text.left(), top), a, look.word);
            p.galley(pos2(text.left(), mid), b, look.word);
        }
        None => {
            let a = line(word, 15.0, text.width());
            let at = pos2(
                text.left() + ((text.width() - a.size().x) / 2.0).clamp(0.0, 6.0),
                text.center().y - a.size().y / 2.0,
            );
            p.galley(at, a, look.word);
        }
    }
    resp
}

/// Font size that fits `chars` monospace digits into `width` and `height`.
fn fit_digits(chars: usize, width: f32, height: f32) -> f32 {
    // Monospace glyphs are about 0.6 em wide.
    let by_width = width / (chars.max(1) as f32 * 0.62);
    by_width.min(height).clamp(12.0, 72.0)
}

/// A clock cell: caption on top, large tabular digits below, an optional
/// accent bar on the left. Returns the free part of the caption row.
fn clock_cell(
    ui: &mut egui::Ui,
    rect: Rect,
    caption: &str,
    value: &str,
    color: Color32,
    accent: Option<Color32>,
    size: f32,
) -> Rect {
    let p = ui.painter_at(rect);
    p.rect(
        rect,
        4.0,
        CLOCK_BG,
        Stroke::new(1.0, LINE),
        egui::StrokeKind::Inside,
    );
    if let Some(a) = accent {
        p.rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())),
            CornerRadius {
                nw: 4,
                sw: 4,
                ne: 0,
                se: 0,
            },
            a,
        );
    }
    let pad = 12.0;
    let cap = p.text(
        rect.min + Vec2::new(pad, 7.0),
        egui::Align2::LEFT_TOP,
        caption,
        egui::FontId::proportional(12.0),
        MUTED,
    );
    let digits = Rect::from_min_max(
        pos2(rect.left() + pad, rect.top() + 24.0),
        pos2(rect.right() - pad, rect.bottom() - 4.0),
    );
    p.text(
        digits.left_center(),
        egui::Align2::LEFT_CENTER,
        value,
        egui::FontId::monospace(size),
        color,
    );
    Rect::from_min_max(
        pos2(cap.right() + 8.0, rect.top() + 5.0),
        pos2(rect.right() - 8.0, rect.top() + 21.0),
    )
}

/// A small badge painted leftwards from `right` (e.g. "LTC 25").
fn badge(
    ui: &mut egui::Ui,
    right: f32,
    center_y: f32,
    text: &str,
    on: bool,
    color: Color32,
) -> egui::Response {
    let font = egui::FontId::proportional(12.0);
    let fg = if on { ui_kit::c::INK } else { color };
    let g = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let size = g.size() + Vec2::new(10.0, 3.0);
    let r = Rect::from_min_size(pos2(right - size.x, center_y - size.y / 2.0), size);
    if on {
        ui.painter().rect_filled(r, 2.0, color);
    } else {
        ui.painter()
            .rect_stroke(r, 2.0, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    }
    ui.painter().galley(r.min + Vec2::new(5.0, 1.5), g, fg);
    ui.interact(r, ui.scope_id().with(("badge", text)), Sense::hover())
}

/// Widths of the transport row for the space there is: full size when wide,
/// smaller buttons when not, and Blackout / Reset on a row of their own when
/// even that does not fit. There is always at least `min_gap` between GO+
/// and Blackout.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TransportLayout {
    height: f32,
    go_back: f32,
    go: f32,
    blackout: f32,
    reset: f32,
    /// Between GO− and GO+.
    gap: f32,
    /// On each side of the line between Blackout and Reset.
    apart: f32,
    two_rows: bool,
}

impl TransportLayout {
    const MIN_GAP: f32 = 32.0;

    fn right_width(&self) -> f32 {
        self.blackout + 2.0 * self.apart + 1.0 + self.reset
    }

    #[cfg(test)]
    fn left_width(&self) -> f32 {
        self.go_back + self.gap + self.go
    }

    fn for_width(w: f32) -> Self {
        let full = TransportLayout {
            height: 54.0,
            go_back: 112.0,
            go: 0.0,
            blackout: 152.0,
            reset: 116.0,
            gap: 8.0,
            apart: 14.0,
            two_rows: false,
        };
        let compact = TransportLayout {
            height: 50.0,
            go_back: 88.0,
            go: 0.0,
            blackout: 136.0,
            reset: 94.0,
            gap: 6.0,
            apart: 10.0,
            two_rows: false,
        };
        for mut l in [full, compact] {
            let room = w - l.go_back - l.gap - l.right_width() - Self::MIN_GAP;
            let min_go = if l.height > 52.0 { 200.0 } else { 150.0 };
            if room >= min_go {
                l.go = room.min(320.0).min((w * 0.42).max(min_go));
                return l;
            }
        }
        // Two rows: GO− and GO+ fill the first, Blackout and Reset the second.
        let mut l = compact;
        l.two_rows = true;
        let room = (w - 2.0 * l.apart - 1.0).max(0.0);
        l.blackout = l.blackout.min(room * 0.6);
        l.reset = l.reset.min(room * 0.4);
        l.go = (w - l.go_back - l.gap).max(100.0);
        l
    }
}

/// Edit | Live. Live is red, as in Show Master.
fn mode_switch(ui: &mut egui::Ui, live: &mut bool) {
    // A scope keeps the top bar's centred layout, so the switch lines up with the other buttons.
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        // Right-to-left layout: "Live" first so it ends up on the right.
        let on = *live;
        let b = button(Icon::Lock, "Live")
            .selected(on)
            .color(if on { MODE_LIVE } else { DANGER });
        if ui
            .add(b)
            .on_hover_text(
                "The show is running: slide settings, opening and settings are locked (Ctrl/Cmd+E)",
            )
            .clicked()
        {
            *live = true;
        }
        if ui
            .add(button(Icon::Edit, "Edit").selected(!on))
            .on_hover_text("Set up slides, outputs and timecode (Ctrl/Cmd+E)")
            .clicked()
        {
            *live = false;
        }
    });
}

/// Choices side by side (in a second row when there is no room), one of them selected.
fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, Icon, &str)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
        for (v, icon, label) in options {
            // In one piece to the next row, not squeezed into the rest of this one.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            if ui
                .add(button(*icon, *label).selected(*value == *v).small())
                .clicked()
            {
                *value = *v;
            }
        }
    });
}

/// A heading with an amber mark, and some room above.
fn section(ui: &mut egui::Ui, text: &str) {
    if ui.min_rect().height() > 1.0 {
        ui.add_space(14.0);
    }
    heading(ui, text);
    ui.add_space(2.0);
}

/// The heading mark of Lantern: a short amber bar before the words.
fn heading(ui: &mut egui::Ui, text: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(3.0, 14.0), Sense::hover());
        ui.painter().rect_filled(r, 0.0, AMBER);
        ui.label(RichText::new(text).color(ui_kit::c::TEXT_STRONG));
    });
}

/// A notice line in the colour of its status, with the status's shape in front.
fn banner(ui: &mut egui::Ui, color: Color32, add: impl FnOnce(&mut egui::Ui)) {
    ui_kit::banner(color)
        .inner_margin(Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                ui_kit::status_mark(ui.painter(), r, status_of(color));
                ui.add_space(2.0);
                add(ui)
            });
        });
    ui.add_space(8.0);
}

fn clock() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

fn style(ctx: &egui::Context) {
    crate::theme::apply(ctx);
}

/// The latest show is written before the window is gone.
impl Drop for App {
    fn drop(&mut self) {
        self.save_now();
    }
}

impl eframe::App for App {
    /// The show itself. Also called while the Lantern window is minimised or covered (then `ui`
    /// is not): timecode, remotes, NDI, sound and the automatic saving go on. No input here,
    /// what `ctx.input` has then is old.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.guard_close(ctx);
        if self.displays_at.elapsed() > Duration::from_secs(2) {
            self.displays_at = Instant::now();
            self.look_at_displays(frame);
        }
        if self.office_found.is_none() && self.office_checked.elapsed() > Duration::from_secs(3) {
            self.office_checked = Instant::now();
            self.office_found = office::find();
        }
        // Loading finished?
        match self.loading.as_ref().map(|l| l.rx.try_recv()) {
            Some(Ok(r)) => self.finish_load(r),
            Some(Err(TryRecvError::Disconnected)) => {
                self.finish_load(Err("Reading the presentation broke off.".into()));
            }
            _ => {}
        }
        self.look_at_file();
        self.tc.apply(&self.show.timecode.clone());
        self.update_osc(ctx);
        self.update_web(ctx);
        self.follow_timecode();
        self.update_video(ctx);
        self.update_test_picture(ctx);
        let peak = self.audio.mixer.take_peak();
        for (m, p) in self.meter.iter_mut().zip(peak) {
            *m = p.max(*m * 0.85);
        }
        if self.meter.iter().any(|m| *m > 1e-3) {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        self.receive_pictures(ctx);
        self.want_pictures();
        self.update_on_air();
        self.update_ndi();
        self.update_preview();
        self.update_stage_ndi(frame);
        if self.screen == start::Screen::Main {
            self.update_health();
            self.update_log();
        } else {
            crate::suite_status::set(Default::default());
        }
        self.autosave();

        let osc_port = self.osc.as_ref().map(|l| l.port);
        let rtp = self
            .tc
            .rtp_port()
            .map(|p| (self.show.timecode.rtp_name.clone(), p));
        let web_port = self.web.server.as_ref().map(|w| w.port).filter(|p| *p != 0);
        self.net.update(osc_port, rtp, web_port);

        if self.player.animating() || self.on_air.mix() < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(
                if self.show.timecode.source == TcSource::Off {
                    250
                } else {
                    33
                },
            ));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Dropped files.
        let dropped: Option<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .find(|p| !p.as_os_str().is_empty())
        });
        if let Some(p) = dropped {
            match self.screen {
                start::Screen::Main if self.live() => self.locked(),
                start::Screen::Main => self.open(&p, &ctx),
                start::Screen::Start => self.open_main(&p, &ctx),
                // The wizard sets up the new show: no other file now.
                start::Screen::Wizard(_) => {}
            }
        }
        if self.screen == start::Screen::Main {
            self.keys(&ctx);
            self.close_question(&ctx);
            // What a key just did shows in this very frame.
            self.want_pictures();
            self.update_on_air();
            self.update_preview();
        }
        self.output_window(&ctx);
        self.stage_window(&ctx);
        self.preview_window(&ctx);

        match self.screen {
            start::Screen::Main => self.main_window(ui),
            start::Screen::Start => {
                egui::CentralPanel::default()
                    .frame(Frame::new().fill(BG))
                    .show(ui, |ui| self.start_screen(ui));
                self.toast(&ctx);
            }
            start::Screen::Wizard(step) => {
                egui::CentralPanel::default()
                    .frame(Frame::new().fill(BG))
                    .show(ui, |ui| self.wizard(ui, step));
                self.toast(&ctx);
            }
        }
        // GO in this frame: go on at once.
        if self.player.animating() || self.on_air.moving() {
            ctx.request_repaint();
        }
    }
}

impl App {
    /// Closing in Live takes the slides off the outputs: ask first. (Runs with the window hidden
    /// too.)
    fn guard_close(&mut self, ctx: &egui::Context) {
        let asked = ctx.input(|i| i.viewport().close_requested());
        if asked && !self.close_ok && self.live() && self.screen == start::Screen::Main {
            self.ask_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    /// The show goes on behind the question: GO, timecode and the remotes work.
    fn close_question(&mut self, ctx: &egui::Context) {
        if !self.ask_close {
            return;
        }
        let mut close = false;
        egui::Window::new("Close Lantern?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Foreground)
            .frame(
                Frame::window(&ctx.global_style())
                    .fill(PANEL)
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label("The show is live. Closing takes the slides off the outputs.");
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(button(Icon::Play, "Keep running").primary())
                        .clicked()
                    {
                        self.ask_close = false;
                    }
                    if ui
                        .add(button(Icon::Close, "Close Lantern").danger())
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
        if close || !self.live() {
            self.ask_close = false;
        }
        if close {
            self.close_ok = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Whether the presentation changed on the disk (every two seconds).
    fn look_at_file(&mut self) {
        if let Some(r) = self.mtime_rx.as_ref().map(|rx| rx.try_recv()) {
            match r {
                Ok(m) => {
                    self.mtime_rx = None;
                    if self.deck.is_some() && m.is_some() && m != self.mtime {
                        self.changed_on_disk = true;
                    }
                }
                Err(TryRecvError::Disconnected) => self.mtime_rx = None,
                Err(TryRecvError::Empty) => {}
            }
        } else if self.deck.is_some() && self.last_mtime_check.elapsed() > Duration::from_secs(2) {
            self.last_mtime_check = Instant::now();
            let (tx, rx) = channel();
            let file = self.show.presentation.clone();
            std::thread::spawn(move || {
                let _ = tx.send(std::fs::metadata(file).and_then(|m| m.modified()).ok());
            });
            self.mtime_rx = Some(rx);
        }
    }
}

impl App {
    fn main_window(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        #[cfg(test)]
        if self.stage.preview {
            let scene = self.stage_scene();
            egui::CentralPanel::default()
                .frame(Frame::new().fill(BG))
                .show(ui, |ui| stagewin::paint_stage(ui, ui.max_rect(), &scene));
            return;
        }
        egui::Panel::top("top")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(14, 8))
                    .stroke(if self.live() {
                        Stroke::new(2.0, MODE_LIVE)
                    } else {
                        Stroke::NONE
                    }),
            )
            .exact_size(46.0)
            .show(ui, |ui| self.top_bar(ui));
        // In a small window the log takes the slide list's place: the show itself stays whole.
        let small = ui.available_width() < 1200.0;
        if small && self.log.open {
            egui::Panel::left("log-left")
                .frame(Frame::new().fill(PANEL).inner_margin(Margin::same(12)))
                .default_size(300.0)
                .min_size(260.0)
                .resizable(true)
                .show(ui, |ui| self.log_panel(ui));
        } else if self.deck.is_some() {
            egui::Panel::left("slides")
                .frame(
                    Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(8, 10)),
                )
                .default_size(300.0)
                .min_size(220.0)
                .resizable(true)
                .show(ui, |ui| self.slide_list(ui));
        }
        if self.log.open && !small {
            egui::Panel::right("log")
                .frame(Frame::new().fill(PANEL).inner_margin(Margin::same(12)))
                .default_size(330.0)
                .min_size(260.0)
                .resizable(true)
                .show(ui, |ui| self.log_panel(ui));
        }
        if self.deck.is_some() && self.selected.is_some() && !self.live() {
            egui::Panel::right("inspector")
                .frame(Frame::new().fill(PANEL).inner_margin(Margin::same(14)))
                .default_size(290.0)
                .min_size(250.0)
                .resizable(true)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.inspector(ui));
                });
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(Margin::same(18)))
            .show(ui, |ui| {
                self.banners(ui);
                if self.deck.is_some() {
                    self.center(ui);
                } else {
                    self.welcome(ui);
                }
            });
        self.toast(&ctx);
        if self.settings_open {
            self.settings_window(&ctx);
        }
    }
}

#[path = "app_builds.rs"]
mod buildsui;
#[path = "app_displays.rs"]
mod displays;
#[path = "app_health.rs"]
mod health;
#[path = "app_log.rs"]
mod logui;
#[path = "app_motion.rs"]
mod motionui;
#[path = "app_onair.rs"]
mod onair;
#[path = "app_preview.rs"]
mod preview;
#[path = "app_stage.rs"]
mod stagewin;
#[path = "app_start.rs"]
mod start;
#[path = "app_testpic.rs"]
mod testpic;
#[path = "app_video.rs"]
mod video;
#[path = "app_web.rs"]
mod webui;

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
