//! Over the slides: the pause picture, names, logo and clock – what is on, its fading, the
//! buttons for it and Settings › Graphics.

use super::*;
use crate::graphics::{self, Over, Pen, Places};
use crate::show::{ClockCfg, Corner, Fader, LogoCfg, TitleCfg, TitleLook};

/// Seconds the pause picture and the graphics take to come and go.
const PAUSE_FADE: f32 = 0.5;
const FADE: f32 = 0.35;
/// Live: how long the clock button waits for the second click, and how soon is too soon.
const ASK: Duration = Duration::from_secs(4);
const HASTY: Duration = Duration::from_millis(400);

/// A picture with its texture.
#[derive(Clone)]
struct Drawn {
    image: Image,
    tex: TextureHandle,
}

impl Drawn {
    fn new(ctx: &egui::Context, name: &str, image: Image) -> Self {
        let size = [image.w as usize, image.h as usize];
        let ci = egui::ColorImage::from_rgba_premultiplied(size, &image.rgba);
        Drawn {
            tex: ctx.load_texture(name, ci, egui::TextureOptions::LINEAR),
            image,
        }
    }
}

/// What a picture file is prepared for: file, its date, width, height, on black.
type FileKey = (PathBuf, u32, u32, bool);

/// A picture file, read and scaled on a thread of its own.
#[derive(Default)]
struct FilePic {
    key: Option<FileKey>,
    rx: Option<Receiver<Result<Image, String>>>,
    drawn: Option<Drawn>,
    error: Option<String>,
}

impl FilePic {
    fn update(&mut self, ctx: &egui::Context, key: Option<FileKey>) {
        if self.key != key {
            self.key = key.clone();
            self.rx = None;
            self.error = None;
            match key {
                Some((file, w, h, fill)) => {
                    let (tx, rx) = channel();
                    let c = ctx.clone();
                    std::thread::spawn(move || {
                        let r = std::fs::read(&file)
                            .map_err(|e| format!("{}: {e}", file.display()))
                            .and_then(|b| graphics::picture(&b, w, h, fill));
                        let _ = tx.send(r);
                        c.request_repaint();
                    });
                    self.rx = Some(rx);
                }
                None => self.drawn = None,
            }
        }
        match self.rx.as_ref().map(|r| r.try_recv()) {
            Some(Ok(Ok(img))) => {
                self.drawn = Some(Drawn::new(ctx, "graphics-file", img));
                self.rx = None;
            }
            Some(Ok(Err(e))) => {
                self.error = Some(e);
                self.drawn = None;
                self.rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.rx = None,
            _ => {}
        }
    }
}

/// A name on its way in, there, or on its way out.
struct Title {
    cfg: TitleCfg,
    /// What it was drawn for.
    drawn: Option<(TitleLook, (u32, u32), Drawn)>,
    since: Instant,
    gone: Option<Instant>,
}

pub(super) struct GraphicsUi {
    pub pause: Fader,
    /// The video was playing when the pause picture came.
    resume: bool,
    pause_pic: FilePic,
    logo: Fader,
    logo_pic: FilePic,
    clock: Fader,
    clock_pic: Option<(String, u32, f32, Drawn)>,
    /// Live: the clock button was pressed once.
    clock_asked: Option<Instant>,
    titles: Vec<Title>,
    pen: Option<Pen>,
    /// What lies over the slides now.
    layers: Vec<(Over, TextureHandle)>,
    /// Without the pause picture, for the NDI source of the graphics.
    own: Vec<Over>,
    sender: Option<ndi::FrameSender>,
    closing: Option<ndi::Closing>,
    pub ndi_error: Option<String>,
    sent: Option<Vec<Over>>,
}

impl Default for GraphicsUi {
    fn default() -> Self {
        GraphicsUi {
            pause: Fader::new(PAUSE_FADE),
            resume: false,
            pause_pic: FilePic::default(),
            logo: Fader::new(FADE),
            logo_pic: FilePic::default(),
            clock: Fader::new(FADE),
            clock_pic: None,
            clock_asked: None,
            titles: Vec::new(),
            pen: None,
            layers: Vec::new(),
            own: Vec::new(),
            sender: None,
            closing: None,
            ndi_error: None,
            sent: None,
        }
    }
}

impl GraphicsUi {
    pub fn moving(&self) -> bool {
        let title = |t: &Title| {
            t.since.elapsed().as_secs_f32() < 2.0 * FADE
                || t.gone.is_some_and(|g| g.elapsed().as_secs_f32() < FADE)
        };
        self.pause.moving()
            || self.logo.moving()
            || self.clock.moving()
            || self.titles.iter().any(title)
    }

    /// For the NDI output.
    pub fn over(&self) -> Vec<Over> {
        self.layers.iter().map(|l| l.0.clone()).collect()
    }
}

/// The layers over a picture painted in `rect`, which shows an output of `of` pixels.
pub(super) fn paint_layers(
    p: &egui::Painter,
    rect: Rect,
    of: (u32, u32),
    layers: &[(Over, TextureHandle)],
) {
    if layers.is_empty() {
        return;
    }
    let (s, ox, oy) = deck::fit(
        of.0.max(1) as f32,
        of.1.max(1) as f32,
        rect.width().round() as u32,
        rect.height().round() as u32,
    );
    let from = rect.min + Vec2::new(ox as f32, oy as f32);
    let size = Vec2::new(of.0 as f32, of.1 as f32) * s;
    let p = p.with_clip_rect(p.clip_rect().intersect(Rect::from_min_size(from, size)));
    for (o, tex) in layers {
        let cols = o.reveal.clamp(0.0, 1.0);
        let at = from + Vec2::new(o.at.0 as f32, o.at.1 as f32) * s;
        let size = Vec2::new(o.image.w as f32 * cols, o.image.h as f32) * s;
        p.image(
            tex.id(),
            Rect::from_min_size(at, size),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(cols, 1.0)),
            Color32::from_white_alpha((o.alpha.clamp(0.0, 1.0) * 255.0).round() as u8),
        );
    }
}

/// The blackout, over everything.
pub(super) fn paint_black(p: &egui::Painter, rect: Rect, black: f32) {
    if black > 0.0 {
        let a = (black.clamp(0.0, 1.0) * 255.0).round() as u8;
        p.rect_filled(rect, 0.0, Color32::from_black_alpha(a));
    }
}

impl App {
    pub(super) fn layers(&self) -> &[(Over, TextureHandle)] {
        &self.graphics.layers
    }

    /// The pause picture on or off. The live video waits meanwhile.
    pub(super) fn set_pause(&mut self, on: bool) {
        if on == self.graphics.pause.on {
            return;
        }
        if on && self.show.graphics.pause.as_os_str().is_empty() {
            self.note("Choose a pause picture first (Settings › Graphics)");
            return;
        }
        if on && self.graphics.pause_pic.error.is_some() {
            self.note("The pause picture can't be read (Settings › Graphics)");
            return;
        }
        self.graphics.pause.set(on);
        if on {
            self.graphics.resume =
                self.video_left().is_some_and(|(_, runs)| runs) && !self.video_paused();
            if self.graphics.resume {
                self.video_command(osc::VideoCmd::Pause);
            }
        } else if std::mem::take(&mut self.graphics.resume) && self.video_paused() {
            self.video_command(osc::VideoCmd::Play);
        }
    }

    /// Show a name (none: take the one shown away).
    pub(super) fn show_title(&mut self, t: Option<TitleCfg>) {
        let g = &mut self.graphics;
        for old in g.titles.iter_mut().filter(|o| o.gone.is_none()) {
            old.gone = Some(Instant::now());
        }
        if let Some(cfg) = t.filter(|t| !t.name.trim().is_empty() || !t.role.trim().is_empty()) {
            g.titles.push(Title {
                cfg,
                drawn: None,
                since: Instant::now(),
                gone: None,
            });
        }
    }

    /// The name over the slides now.
    pub(super) fn title_shown(&self) -> Option<&TitleCfg> {
        let mut t = self.graphics.titles.iter().filter(|t| t.gone.is_none());
        t.next().map(|t| &t.cfg)
    }

    pub(super) fn graphics_command(&mut self, c: osc::GraphicsCmd) {
        use osc::GraphicsCmd as C;
        match c {
            C::Pause(on) => self.set_pause(on.unwrap_or(!self.graphics.pause.on)),
            C::Title(None) => self.show_title(None),
            C::Title(Some(n)) => match self.show.graphics.titles.get(n).cloned() {
                Some(t) => self.show_title(Some(t)),
                None => self.note(format!("There is no name {}", n.saturating_add(1))),
            },
            C::TitleText(name, role) => self.show_title(Some(TitleCfg { name, role })),
            C::Logo(on) => {
                let l = &mut self.show.graphics.logo;
                l.on = on.unwrap_or(!l.on);
            }
            C::Clock(on) => {
                let l = &mut self.show.graphics.clock;
                l.on = on.unwrap_or(!l.on);
            }
        }
    }

    /// Every frame: what lies over the slides.
    pub(super) fn update_graphics(&mut self, ctx: &egui::Context) {
        let (w, h) = self.output_size();
        let cfg = self.show.graphics.clone();
        let countdown = cfg.clock.countdown;
        let left = crate::stage::fmt_countdown(self.stage.timer.remaining());
        let g = &mut self.graphics;
        let file = |f: &Path| (!f.as_os_str().is_empty()).then(|| f.to_path_buf());
        g.pause_pic
            .update(ctx, file(&cfg.pause).map(|f| (f, w, h, true)));
        let lh = (h as f32 * cfg.logo.size.clamp(0.02, 0.8)).round() as u32;
        let logo = file(&cfg.logo.file).map(|f| (f, w * 9 / 10, lh.max(4), false));
        g.logo_pic.update(ctx, logo);
        g.logo.set(cfg.logo.on);
        g.clock.set(cfg.clock.on);
        if cfg.pause.as_os_str().is_empty() {
            g.pause.set(false);
        }

        let mut places = Places::new(w, h);
        let mut own: Vec<(Over, TextureHandle)> = Vec::new();
        let alpha = g.logo.level() * cfg.logo.opacity.clamp(0.0, 1.0);
        if let Some(d) = g.logo_pic.drawn.as_ref().filter(|_| alpha > 0.0) {
            let at = places.put(cfg.logo.corner, d.image.w, d.image.h);
            own.push((over(d, at, alpha, 1.0), d.tex.clone()));
        }
        let alpha = g.clock.level();
        if alpha > 0.0 {
            let text = if countdown {
                left
            } else {
                chrono::Local::now().format("%H:%M:%S").to_string()
            };
            let k = (text, h, cfg.clock.size);
            let same = |c: &(String, u32, f32, Drawn)| (&c.0, c.1, c.2) == (&k.0, k.1, k.2);
            if !g.clock_pic.as_ref().is_some_and(same) {
                let img = g.pen.get_or_insert_with(Pen::default).clock(&k.0, k.2, h);
                g.clock_pic = Some((k.0, k.1, k.2, Drawn::new(ctx, "clock", img)));
            }
            if let Some((.., d)) = &g.clock_pic {
                let at = places.put(cfg.clock.corner, d.image.w, d.image.h);
                own.push((over(d, at, alpha, 1.0), d.tex.clone()));
            }
        }
        let secs = cfg.look.secs;
        g.titles
            .retain(|t| t.gone.is_none_or(|g| g.elapsed().as_secs_f32() < FADE));
        let corner = if cfg.look.right {
            Corner::BottomRight
        } else {
            Corner::BottomLeft
        };
        let mut spot = None;
        for t in &mut g.titles {
            let there = t.since.elapsed().as_secs_f32();
            if secs > 0.0 && there > secs && t.gone.is_none() {
                t.gone = Some(Instant::now());
            }
            let fits = |d: &(TitleLook, (u32, u32), Drawn)| d.0 == cfg.look && d.1 == (w, h);
            if !t.drawn.as_ref().is_some_and(fits) {
                let pen = g.pen.get_or_insert_with(Pen::default);
                let img = pen.title(&t.cfg, &cfg.look, w, h);
                t.drawn = Some((cfg.look.clone(), (w, h), Drawn::new(ctx, "title", img)));
            }
            let Some((.., d)) = &t.drawn else { continue };
            // One leaving and one coming share the place.
            let at = *spot.get_or_insert_with(|| places.put(corner, d.image.w, d.image.h));
            let at = match corner {
                Corner::BottomRight => (
                    w as i32 - (h as f32 * 0.05).round() as i32 - d.image.w as i32,
                    at.1,
                ),
                _ => at,
            };
            let k = (there / (1.6 * FADE)).clamp(0.0, 1.0);
            let come = 1.0 - (1.0 - k).powi(3);
            let go = t
                .gone
                .map_or(1.0, |g| 1.0 - (g.elapsed().as_secs_f32() / FADE).min(1.0));
            own.push((over(d, at, go, come), d.tex.clone()));
        }
        g.own = own.iter().map(|l| l.0.clone()).collect();
        let level = g.pause.level();
        let pause = g.pause_pic.drawn.as_ref().filter(|_| level > 0.0);
        g.layers = pause
            .map(|d| (over(d, (0, 0), level, 1.0), d.tex.clone()))
            .into_iter()
            .chain(own)
            .collect();
        if g.moving() {
            ctx.request_repaint();
        }
        self.update_graphics_ndi((w, h), &cfg.ndi_name, cfg.ndi);
    }

    /// Names, logo and clock alone as an NDI source, see-through.
    fn update_graphics_ndi(&mut self, size: (u32, u32), name: &str, on: bool) {
        let g = &mut self.graphics;
        if !on {
            if let Some(s) = g.sender.take() {
                g.closing = s.close();
            }
            g.ndi_error = None;
            g.sent = None;
            return;
        }
        let name = match name.trim() {
            "" => "Lantern Graphics",
            n => n,
        };
        let same = |s: &ndi::FrameSender| s.name == name && s.size == size;
        if !g.sender.as_ref().is_some_and(same) {
            if let Some(s) = g.sender.take() {
                g.closing = s.close();
            }
            g.sent = None;
            match ndi::FrameSender::start(name, size.0, size.1, 60, true, g.closing.take()) {
                Ok(s) => {
                    g.sender = Some(s);
                    g.ndi_error = None;
                }
                Err(e) => {
                    g.ndi_error = Some(e);
                    return;
                }
            }
        }
        let Some(s) = &g.sender else { return };
        if s.failed() {
            g.ndi_error = Some(format!(
                "NDI could not make the source \"{name}\". Choose another name or restart Lantern."
            ));
        }
        let shown = g.sent.as_ref().is_some_and(|old| {
            old.len() == g.own.len() && old.iter().zip(&g.own).all(|(a, b)| a.same(b))
        });
        if shown {
            return;
        }
        s.set_over(g.own.clone());
        g.sent = Some(g.own.clone());
    }

    /// Under GO: the pause picture, timed slides, names, logo and clock.
    pub(super) fn graphics_row(&mut self, ui: &mut egui::Ui) {
        let cfg = self.show.graphics.clone();
        let shown = self.title_shown().cloned();
        let mut title: Option<Option<TitleCfg>> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let on = self.graphics.pause.on;
            let set = !cfg.pause.as_os_str().is_empty();
            let hover = if set {
                "Shows the pause picture instead of the slides (key H). The show stays where it is"
            } else {
                "Choose a pause picture first (Settings › Graphics)"
            };
            let word = if on {
                "Pause picture on"
            } else {
                "Pause picture"
            };
            let b = button(Icon::Image, word).selected(on).quiet();
            if ui.add(b).on_hover_text(hover).clicked() {
                if set {
                    self.set_pause(!on);
                } else if !self.live() {
                    self.settings_open = true;
                    self.settings_tab = SettingsTab::Graphics;
                } else {
                    self.set_pause(true);
                }
            }
            self.auto_button(ui);
            if !cfg.logo.file.as_os_str().is_empty()
                && ui
                    .add(button(Icon::Flag, "Logo").selected(cfg.logo.on).quiet())
                    .clicked()
            {
                self.show.graphics.logo.on = !cfg.logo.on;
            }
            self.clock_button(ui, &cfg.clock);
            for (i, t) in cfg.titles.iter().enumerate() {
                let on = shown.as_ref() == Some(t);
                let words = if t.name.trim().is_empty() {
                    &t.role
                } else {
                    &t.name
                };
                let mut short: String = words.trim().chars().take(24).collect();
                if short.is_empty() {
                    short = format!("Name {}", i + 1);
                }
                let b = button(Icon::User, short).selected(on).quiet();
                if ui
                    .add(b)
                    .on_hover_text(format!("Name over the slides: {} {}", t.name, t.role))
                    .clicked()
                {
                    title = Some((!on).then(|| t.clone()));
                }
            }
        });
        if let Some(t) = title {
            self.show_title(t);
        }
    }

    /// The clock over the slides. In Live it only comes with a second click, so a slip of the
    /// hand does not put it on the outputs; off is one click.
    fn clock_button(&mut self, ui: &mut egui::Ui, cfg: &ClockCfg) {
        let asked = self.graphics.clock_asked.map(|t| t.elapsed());
        let asked = asked.filter(|t| *t < ASK && self.live() && !cfg.on);
        if asked.is_none() {
            self.graphics.clock_asked = None;
        }
        let word = match (asked.is_some(), cfg.countdown) {
            (false, true) => "Countdown",
            (false, false) => "Clock",
            (true, true) => "Click again: countdown on the outputs",
            (true, false) => "Click again: clock on the outputs",
        };
        let mut b = button(Icon::Clock, word).selected(cfg.on).quiet();
        if let Some(t) = asked {
            b = button(Icon::Clock, word).selected(true);
            ui.ctx().request_repaint_after(ASK - t);
        }
        let hover = if self.live() && !cfg.on {
            "Over the slides, on the outputs. In Live: click twice"
        } else {
            "Over the slides, on the outputs"
        };
        if !ui.add(b).on_hover_text(hover).clicked() {
            return;
        }
        match asked {
            None if self.live() && !cfg.on => self.graphics.clock_asked = Some(Instant::now()),
            // A hasty double click is no answer.
            Some(t) if t < HASTY => {}
            _ => {
                self.graphics.clock_asked = None;
                self.show.graphics.clock.on = !cfg.on;
            }
        }
    }

    /// A picture for the show: copied into the show folder when there is one.
    fn pick_picture(&mut self) -> Option<PathBuf> {
        let f = rfd::FileDialog::new()
            .add_filter("Pictures", &["png", "jpg", "jpeg", "webp", "bmp", "gif"])
            .pick_file()?;
        let folder = self
            .show_file
            .as_deref()
            .and_then(crate::showfolder::folder_of);
        match folder.map(|d| crate::showfolder::bring_in(&f, &d)) {
            None => Some(f),
            Some(Ok(p)) => Some(p),
            Some(Err(e)) => {
                self.note(e);
                None
            }
        }
    }

    /// The row "file name, Choose, Remove" of a picture.
    fn picture_row(&mut self, ui: &mut egui::Ui, pick: impl Fn(&mut Show) -> &mut PathBuf) {
        let now = pick(&mut self.show).clone();
        ui.horizontal(|ui| {
            if ui.add(button(Icon::Folder, "Choose…").small()).clicked() {
                if let Some(f) = self.pick_picture() {
                    *pick(&mut self.show) = f;
                }
            }
            if now.as_os_str().is_empty() {
                ui.label(RichText::new("None chosen").color(MUTED));
            } else {
                if ui
                    .add(icon_only(Icon::Close, "Remove").quiet().small())
                    .clicked()
                {
                    *pick(&mut self.show) = PathBuf::new();
                }
                ui.add(egui::Label::new(file_name(&now)).truncate())
                    .on_hover_text(now.display().to_string());
            }
        });
    }

    /// Settings › Graphics.
    pub(super) fn settings_graphics(&mut self, ui: &mut egui::Ui) {
        section(ui, "Pause picture");
        self.picture_row(ui, |s| &mut s.graphics.pause);
        if let Some(e) = &self.graphics.pause_pic.error {
            ui.label(RichText::new(e).color(DANGER));
        }
        ui.label(
            RichText::new(
                "Shown instead of the slides with the button Pause picture, key H, OSC or the web \
                 remote. The show stays where it is, a video waits.",
            )
            .small()
            .color(MUTED),
        );

        section(ui, "Names (lower thirds)");
        let mut out = None;
        let g = &mut self.show.graphics;
        let n = g.titles.len();
        for (i, t) in g.titles.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}", i + 1)).monospace().color(MUTED));
                let w = (ui.available_width() - 44.0) / 2.0;
                ui.add(
                    egui::TextEdit::singleline(&mut t.name)
                        .hint_text("Name")
                        .desired_width(w - 12.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut t.role)
                        .hint_text("What the person does")
                        .desired_width(w - 12.0),
                );
                if ui
                    .add(icon_only(Icon::Close, "Remove").quiet().small())
                    .clicked()
                {
                    out = Some(i);
                }
            });
        }
        if let Some(i) = out.filter(|i| *i < n) {
            g.titles.remove(i);
        }
        if ui.add(button(Icon::Plus, "Add name").small()).clicked() {
            g.titles.push(TitleCfg::default());
        }
        ui.add_space(6.0);
        let l = &mut g.look;
        egui::Grid::new("titles")
            .num_columns(2)
            .spacing([14.0, 8.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Side").color(MUTED));
                segmented(
                    ui,
                    &mut l.right,
                    &[(false, Icon::Left, "Left"), (true, Icon::Right, "Right")],
                );
                ui.end_row();
                ui.label(RichText::new("Color").color(MUTED));
                ui.color_edit_button_srgb(&mut l.color);
                ui.end_row();
                ui.label(RichText::new("Size").color(MUTED));
                percent(ui, &mut l.size, 0.5..=2.0);
                ui.end_row();
                ui.label(RichText::new("Goes after").color(MUTED));
                ui.add(
                    egui::DragValue::new(&mut l.secs)
                        .range(0.0..=600.0)
                        .speed(0.2)
                        .custom_formatter(|v, _| {
                            if v <= 0.0 {
                                "stays".into()
                            } else {
                                format!("{v:.0} s")
                            }
                        }),
                );
                ui.end_row();
            });

        section(ui, "Logo");
        self.picture_row(ui, |s| &mut s.graphics.logo.file);
        if let Some(e) = &self.graphics.logo_pic.error {
            ui.label(RichText::new(e).color(DANGER));
        }
        let LogoCfg {
            on,
            corner,
            size,
            opacity,
            ..
        } = &mut self.show.graphics.logo;
        egui::Grid::new("logo")
            .num_columns(2)
            .spacing([14.0, 8.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Shown").color(MUTED));
                ui.checkbox(on, "over the slides");
                ui.end_row();
                corner_row(ui, "logocorner", corner);
                ui.label(RichText::new("Height").color(MUTED));
                percent(ui, size, 0.02..=0.8);
                ui.end_row();
                ui.label(RichText::new("Opacity").color(MUTED));
                percent(ui, opacity, 0.05..=1.0);
                ui.end_row();
            });

        section(ui, "Clock");
        let ClockCfg {
            on,
            countdown,
            corner,
            size,
        } = &mut self.show.graphics.clock;
        egui::Grid::new("clock")
            .num_columns(2)
            .spacing([14.0, 8.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Shown").color(MUTED));
                ui.checkbox(on, "over the slides");
                ui.end_row();
                ui.label(RichText::new("Shows").color(MUTED));
                segmented(
                    ui,
                    countdown,
                    &[
                        (false, Icon::Clock, "Time of day"),
                        (true, Icon::Metronome, "Stage countdown"),
                    ],
                );
                ui.end_row();
                corner_row(ui, "clockcorner", corner);
                ui.label(RichText::new("Size").color(MUTED));
                percent(ui, size, 0.5..=4.0);
                ui.end_row();
            });

        section(ui, "For a video mixer");
        let g = &mut self.show.graphics;
        ui.horizontal(|ui| {
            ui.checkbox(&mut g.ndi, "NDI, see-through, as");
            ui.add_enabled(
                g.ndi,
                egui::TextEdit::singleline(&mut g.ndi_name)
                    .hint_text("Lantern Graphics")
                    .desired_width(160.0),
            );
        });
        if let Some(e) = &self.graphics.ndi_error {
            ui.label(RichText::new(e).color(DANGER));
        }
        ui.label(
            RichText::new(
                "Names, logo and clock alone, with transparency. They are also in the picture of \
                 the outputs.",
            )
            .small()
            .color(MUTED),
        );
    }
}

fn over(d: &Drawn, at: (i32, i32), alpha: f32, reveal: f32) -> Over {
    Over {
        image: d.image.clone(),
        at,
        alpha,
        reveal,
    }
}

pub(super) fn percent(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>) {
    let mut p = *v * 100.0;
    let range = range.start() * 100.0..=range.end() * 100.0;
    let s = egui::Slider::new(&mut p, range)
        .suffix(" %")
        .fixed_decimals(0);
    if ui.add(s).changed() {
        *v = p / 100.0;
    }
}

fn corner_row(ui: &mut egui::Ui, id: &str, corner: &mut Corner) {
    ui.label(RichText::new("Corner").color(MUTED));
    let all = [
        (Corner::TopLeft, "Top left"),
        (Corner::TopRight, "Top right"),
        (Corner::BottomLeft, "Bottom left"),
        (Corner::BottomRight, "Bottom right"),
    ];
    let now = all.iter().find(|c| c.0 == *corner).map_or("", |c| c.1);
    egui::ComboBox::from_id_salt(id)
        .selected_text(now)
        .show_ui(ui, |ui| {
            for (c, name) in all {
                ui.selectable_value(corner, c, name);
            }
        });
    ui.end_row();
}
