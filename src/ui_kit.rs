//! The Showtime Suite look: design tokens (colours, spacing, radii, type) and the small set of
//! components every suite app builds its windows from.
//!
//! **The same file in every suite app** (Showtime Suite, Pulse, Blueprint, Maestro, Beamweave,
//! Lantern, Show Master) – change it in all of them together. An app's own colour comes in through
//! [`Brand`]; nothing else differs.
//!
//! Rules: flat surfaces, 1 px lines, shadows only under popups and dialogs, no pills, text never
//! below 12 px, status colours only for status and always with a shape or a word.

#![allow(dead_code)]

use egui::{
    pos2, vec2, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Painter, Rect, RichText,
    Shape, Stroke, TextStyle, Visuals,
};
use std::path::{Path, PathBuf};

/// Colours. Greys are slightly cool; nothing is pure black or white.
pub mod c {
    use egui::Color32;

    /// Window background, insets (text fields).
    pub const BG0: Color32 = Color32::from_rgb(15, 17, 20);
    /// Panels.
    pub const BG1: Color32 = Color32::from_rgb(21, 24, 28);
    /// Raised: dialogs, list rows, cards.
    pub const BG2: Color32 = Color32::from_rgb(28, 31, 37);
    /// Controls.
    pub const BG3: Color32 = Color32::from_rgb(38, 43, 51);
    /// Controls under the pointer.
    pub const BG3_HOVER: Color32 = Color32::from_rgb(48, 54, 64);
    /// Controls being pressed.
    pub const BG3_ACTIVE: Color32 = Color32::from_rgb(58, 65, 77);
    /// 1 px separators and frames.
    pub const LINE: Color32 = Color32::from_rgb(45, 50, 58);
    /// Frames that need to be seen (inputs, hovered controls).
    pub const LINE_STRONG: Color32 = Color32::from_rgb(70, 77, 89);

    /// Values, titles, what matters.
    pub const TEXT_STRONG: Color32 = Color32::from_rgb(236, 238, 241);
    /// Body text.
    pub const TEXT: Color32 = Color32::from_rgb(208, 211, 216);
    /// Secondary: labels of fields, meta information (7 : 1 on panels).
    pub const TEXT2: Color32 = Color32::from_rgb(166, 172, 182);
    /// Tertiary: hints (at least 4.5 : 1 on every surface but a hovered control).
    pub const TEXT3: Color32 = Color32::from_rgb(145, 152, 163);
    /// Ink on a coloured fill (status colours, light brand colours).
    pub const INK: Color32 = Color32::from_rgb(12, 14, 16);

    /// Status. Only for status, always together with a shape or a word.
    pub const OK: Color32 = Color32::from_rgb(63, 185, 80);
    pub const WARN: Color32 = Color32::from_rgb(227, 179, 65);
    pub const ERROR: Color32 = Color32::from_rgb(240, 82, 79);
    /// Selected, running, playing.
    pub const ACTIVE: Color32 = Color32::from_rgb(76, 141, 246);
    /// Live mode, PANIC, danger buttons (white ink).
    pub const LIVE: Color32 = Color32::from_rgb(190, 38, 38);
    /// Unknown, off, not checked.
    pub const OFF: Color32 = Color32::from_rgb(120, 127, 139);
    pub const LINK: Color32 = Color32::from_rgb(120, 170, 250);
    /// Selection behind text and selected rows.
    pub const SELECT: Color32 = Color32::from_rgb(33, 58, 102);

    /// A status colour as a quiet row or banner background.
    pub fn dim(c: Color32) -> Color32 {
        super::mix(BG1, c, 0.16)
    }
}

/// Spacing: a 4 px grid.
pub mod sp {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
}

/// Corner radii. No pills.
pub mod r {
    /// Badges, small marks.
    pub const S: u8 = 2;
    /// Buttons, fields, cards, rows.
    pub const M: u8 = 4;
    /// Dialogs, popups, menus.
    pub const L: u8 = 6;
}

/// Type sizes (egui's Ubuntu and Hack). Four sizes plus mono; display sizes (clocks, GO, live
/// screens) are set by the views that need them.
pub mod ts {
    /// Meta, captions, status bars. The smallest text there is.
    pub const META: f32 = 12.0;
    /// Body text and controls.
    pub const BODY: f32 = 14.0;
    /// Section titles.
    pub const TITLE: f32 = 17.0;
    /// Page titles.
    pub const HEADING: f32 = 22.0;
    /// Numbers, timecode, addresses.
    pub const MONO: f32 = 13.0;
}

/// An app's own colour: its mark, the active mode and the primary button.
#[derive(Clone, Copy, Debug)]
pub struct Brand {
    pub color: Color32,
    /// Ink on the brand colour.
    pub on: Color32,
}

/// `a` towards `b` by `t` (0 = a, 1 = b), opaque.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// The suite style on `ctx` (dark). Call once at start; it also starts looking whether the
/// system asks for less motion.
pub fn apply(ctx: &egui::Context, brand: Brand) {
    let mut style = (*ctx.global_style()).clone();
    style.visuals = visuals(brand);
    let s = &mut style.spacing;
    s.item_spacing = vec2(sp::S, 6.0);
    s.button_padding = vec2(10.0, 5.0);
    s.interact_size.y = 26.0;
    s.window_margin = Margin::same(sp::L as i8);
    s.menu_margin = Margin::same(sp::XS as i8);
    s.indent = 16.0;
    for (t, size, family) in [
        (TextStyle::Body, ts::BODY, FontFamily::Proportional),
        (TextStyle::Button, ts::BODY, FontFamily::Proportional),
        (TextStyle::Small, ts::META, FontFamily::Proportional),
        (TextStyle::Heading, ts::HEADING, FontFamily::Proportional),
        (TextStyle::Monospace, ts::MONO, FontFamily::Monospace),
    ] {
        style.text_styles.insert(t, FontId::new(size, family));
    }
    // Functional only: collapsing sections and the like, quick.
    style.animation_time = 0.1;
    ctx.set_style_of(egui::Theme::Dark, style);
    ctx.set_theme(egui::Theme::Dark);
    watch_reduce_motion(ctx);
}

fn visuals(brand: Brand) -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = c::BG1;
    v.window_fill = c::BG2;
    v.extreme_bg_color = c::BG0;
    v.text_edit_bg_color = Some(c::BG0);
    v.faint_bg_color = mix(c::BG1, c::BG2, 0.5);
    v.code_bg_color = c::BG2;
    v.hyperlink_color = c::LINK;
    v.warn_fg_color = c::WARN;
    v.error_fg_color = c::ERROR;
    v.weak_text_color = Some(c::TEXT3);
    v.window_stroke = Stroke::new(1.0, c::LINE);
    v.window_corner_radius = CornerRadius::same(r::L);
    v.menu_corner_radius = CornerRadius::same(r::M);
    let shadow = egui::epaint::Shadow {
        offset: [0, 2],
        blur: 8,
        spread: 0,
        color: Color32::from_black_alpha(90),
    };
    v.window_shadow = shadow;
    v.popup_shadow = shadow;
    v.selection.bg_fill = c::SELECT;
    v.selection.stroke = Stroke::new(1.0, c::TEXT_STRONG);
    v.slider_trailing_fill = true;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = true;
    let radius = CornerRadius::same(r::M);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = c::BG1;
    w.noninteractive.weak_bg_fill = c::BG1;
    w.noninteractive.bg_stroke = Stroke::new(1.0, c::LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, c::TEXT);
    w.noninteractive.corner_radius = radius;
    w.inactive.bg_fill = c::BG3;
    w.inactive.weak_bg_fill = c::BG3;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, c::TEXT);
    w.inactive.corner_radius = radius;
    w.hovered.bg_fill = c::BG3_HOVER;
    w.hovered.weak_bg_fill = c::BG3_HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0, c::LINE_STRONG);
    w.hovered.fg_stroke = Stroke::new(1.5, c::TEXT_STRONG);
    w.hovered.corner_radius = radius;
    w.active.bg_fill = c::BG3_ACTIVE;
    w.active.weak_bg_fill = c::BG3_ACTIVE;
    w.active.bg_stroke = Stroke::new(1.0, c::LINE_STRONG);
    w.active.fg_stroke = Stroke::new(2.0, c::TEXT_STRONG);
    w.active.corner_radius = radius;
    w.open = w.hovered;
    // No growing under the pointer.
    for x in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        x.expansion = 0.0;
    }
    let _ = brand;
    v
}

/// Turns animations off when the system asks for less motion (macOS "Reduce motion", Windows
/// "Show animations" off, GNOME animations off). Looked up once, in the background.
fn watch_reduce_motion(ctx: &egui::Context) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let ctx = ctx.clone();
    STARTED.call_once(move || {
        std::thread::spawn(move || {
            if reduce_motion() {
                ctx.all_styles_mut(|s| s.animation_time = 0.0);
                ctx.request_repaint();
            }
        });
    });
}

fn reduce_motion() -> bool {
    let out = |cmd: &str, args: &[&str]| -> Option<String> {
        let mut c = std::process::Command::new(cmd);
        c.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // no console window
        }
        let o = c.output().ok()?;
        Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    if cfg!(target_os = "macos") {
        out(
            "defaults",
            &["read", "com.apple.universalaccess", "reduceMotion"],
        )
        .as_deref()
            == Some("1")
    } else if cfg!(windows) {
        out(
            "reg",
            &[
                "query",
                r"HKCU\Control Panel\Desktop\WindowMetrics",
                "/v",
                "MinAnimate",
            ],
        )
        .is_some_and(|s| s.trim_end().ends_with(" 0"))
    } else {
        out(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "enable-animations"],
        )
        .as_deref()
            == Some("false")
    }
}

// ---------------------------------------------------------------------------------------------
// Text

/// Meta text: 12 px, secondary.
pub fn meta(text: impl Into<String>) -> RichText {
    RichText::new(text).size(ts::META).color(c::TEXT2)
}

/// A hint: 12 px, tertiary.
pub fn hint(text: impl Into<String>) -> RichText {
    RichText::new(text).size(ts::META).color(c::TEXT3)
}

/// A value or name that matters.
pub fn strong(text: impl Into<String>) -> RichText {
    RichText::new(text).color(c::TEXT_STRONG)
}

/// Numbers, timecode, addresses.
pub fn mono(text: impl Into<String>) -> RichText {
    RichText::new(text).monospace().color(c::TEXT)
}

/// One line that is cut with "…" when it does not fit; the whole text shows on hover.
pub fn line(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    ui.add(egui::Label::new(text).truncate())
}

/// A page title (22 px).
pub fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(ts::HEADING).color(c::TEXT_STRONG));
}

/// A section title (17 px) with a hairline under it.
pub fn section(ui: &mut egui::Ui, text: &str) {
    ui.add_space(sp::XS);
    ui.label(RichText::new(text).size(ts::TITLE).color(c::TEXT_STRONG));
    separator(ui);
}

/// A group label inside a panel (sidebar groups, field groups): 12 px, secondary, as written.
pub fn group(ui: &mut egui::Ui, text: &str) {
    ui.add_space(sp::XS);
    ui.label(meta(text));
}

/// A 1 px line across the available width.
pub fn separator(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.center().y, Stroke::new(1.0, c::LINE));
    ui.add_space(sp::XS);
}

// ---------------------------------------------------------------------------------------------
// Buttons

/// The one thing to do here: in the app's colour.
pub fn primary(text: &str, brand: Brand) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(brand.on))
        .fill(brand.color)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(r::M))
}

/// Everything else.
pub fn secondary(text: &str) -> egui::Button<'_> {
    egui::Button::new(text).corner_radius(CornerRadius::same(r::M))
}

/// Deletes, stops, removes.
pub fn danger(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE))
        .fill(c::LIVE)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(r::M))
}

/// A quiet text button (12 px): "What's new", "Remove…".
pub fn ghost(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(ts::META).color(c::TEXT2)).frame(false)
}

/// The same button height everywhere a row of buttons stands.
pub const BUTTON_H: f32 = 30.0;

// ---------------------------------------------------------------------------------------------
// Status

/// A status, shown as colour, shape and word together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Error,
    /// Running, playing, selected.
    Active,
    /// Unknown, off, not installed.
    Off,
}

impl Status {
    pub fn color(self) -> Color32 {
        match self {
            Status::Ok => c::OK,
            Status::Warn => c::WARN,
            Status::Error => c::ERROR,
            Status::Active => c::ACTIVE,
            Status::Off => c::OFF,
        }
    }
}

/// The shape of a status in `r`: a disc (ok), a triangle (warning), a square (error), a ring with a
/// dot (active), a ring (off).
pub fn status_mark(p: &Painter, r: Rect, s: Status) {
    let cen = r.center();
    let rad = r.width().min(r.height()) / 2.0;
    let col = s.color();
    match s {
        Status::Ok => {
            p.circle_filled(cen, rad * 0.8, col);
        }
        Status::Warn => {
            p.add(Shape::convex_polygon(
                vec![
                    cen + vec2(0.0, -0.95) * rad,
                    cen + vec2(0.95, 0.75) * rad,
                    cen + vec2(-0.95, 0.75) * rad,
                ],
                col,
                Stroke::NONE,
            ));
        }
        Status::Error => {
            p.rect_filled(
                Rect::from_center_size(cen, vec2(rad * 1.5, rad * 1.5)),
                CornerRadius::same(1),
                col,
            );
        }
        Status::Active => {
            p.circle_stroke(cen, rad * 0.75, Stroke::new(1.5, col));
            p.circle_filled(cen, rad * 0.35, col);
        }
        Status::Off => {
            p.circle_stroke(cen, rad * 0.7, Stroke::new(1.5, col));
        }
    }
}

/// A status mark followed by its word, in the status colour (`size`: the text size). Kept in one
/// piece: in a wrapping row it moves to the next line as a whole.
pub fn status(ui: &mut egui::Ui, s: Status, word: &str, size: f32) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(vec2(size * 0.8, size), egui::Sense::hover());
        status_mark(ui.painter(), r, s);
        ui.add(egui::Label::new(RichText::new(word).size(size).color(s.color())).extend());
    })
    .response
}

/// A small badge: a word in a frame of its colour (2 px corners, no fill but a tint).
pub fn badge(ui: &mut egui::Ui, word: &str, color: Color32) -> egui::Response {
    Frame::new()
        .fill(c::dim(color))
        .stroke(Stroke::new(1.0, mix(c::BG1, color, 0.5)))
        .corner_radius(CornerRadius::same(r::S))
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(word).size(ts::META).color(color));
        })
        .response
}

// ---------------------------------------------------------------------------------------------
// Surfaces

/// A raised surface: cards, groups of fields. 1 px line, 4 px corners, no shadow.
pub fn card() -> Frame {
    Frame::new()
        .fill(c::BG2)
        .stroke(Stroke::new(1.0, c::LINE))
        .corner_radius(CornerRadius::same(r::M))
        .inner_margin(Margin::same(sp::L as i8))
}

/// A row in a list (no frame): only its edge marks state.
pub fn row_edge(p: &Painter, row: Rect, color: Color32) {
    p.rect_filled(
        Rect::from_min_max(row.min, pos2(row.left() + 3.0, row.bottom())),
        CornerRadius::ZERO,
        color,
    );
}

/// A banner across the panel for something that needs attention (update ready, a problem):
/// a tint of its colour, a line of its colour on the left.
pub fn banner(color: Color32) -> Frame {
    Frame::new()
        .fill(c::dim(color))
        .stroke(Stroke::new(1.0, mix(c::BG1, color, 0.45)))
        .corner_radius(CornerRadius::same(r::M))
        .inner_margin(Margin::symmetric(sp::L as i8, sp::M as i8))
}

/// "Nothing here yet": one line, left aligned, tertiary.
pub fn empty(ui: &mut egui::Ui, text: &str) {
    ui.add_space(sp::S);
    ui.label(hint(text));
}

// ---------------------------------------------------------------------------------------------
// Focus

/// A visible 2 px ring around the widget that has the keyboard focus, after Tab was used (not
/// after a click). Call at the end of every frame.
pub fn focus_ring(ctx: &egui::Context) {
    let id = egui::Id::unique("suite-ui-kit-keyboard");
    let (tab, pointer) = ctx.input(|i| (i.key_pressed(egui::Key::Tab), i.pointer.any_pressed()));
    let mut keyboard = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if tab {
        keyboard = true;
    } else if pointer {
        keyboard = false;
    }
    ctx.data_mut(|d| d.insert_temp(id, keyboard));
    if !keyboard {
        return;
    }
    let Some(focus) = ctx.memory(|m| m.focused()) else {
        return;
    };
    let Some(resp) = ctx.read_response(focus) else {
        return;
    };
    let p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("suite-ui-kit-focus"),
    ));
    p.rect_stroke(
        resp.rect.expand(2.0),
        CornerRadius::same(r::M + 1),
        Stroke::new(2.0, c::LINK),
        egui::StrokeKind::Outside,
    );
}

// ---------------------------------------------------------------------------------------------
// Window size and place

/// Where the main window was, kept in a small text file of the app's settings.
pub mod window {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Geometry {
        pub x: f32,
        pub y: f32,
        pub w: f32,
        pub h: f32,
        pub maximized: bool,
    }

    impl Geometry {
        /// `x y w h maximized` (points; outer position, inner size).
        pub fn parse(s: &str) -> Option<Geometry> {
            let mut it = s.split_whitespace();
            let mut n = || it.next()?.parse::<f32>().ok();
            let (x, y, w, h) = (n()?, n()?, n()?, n()?);
            let maximized = s.split_whitespace().nth(4) == Some("1");
            Some(Geometry {
                x,
                y,
                w,
                h,
                maximized,
            })
        }

        pub fn line(&self) -> String {
            format!(
                "{} {} {} {} {}",
                self.x.round(),
                self.y.round(),
                self.w.round(),
                self.h.round(),
                u8::from(self.maximized)
            )
        }

        /// A size and place the window can be restored to: at least `min`, and not so far out
        /// that a monitor which is gone again leaves the window out of reach.
        pub fn sane(&self, min: [f32; 2]) -> bool {
            [self.x, self.y, self.w, self.h]
                .iter()
                .all(|v| v.is_finite())
                && (min[0]..=10_000.0).contains(&self.w)
                && (min[1]..=10_000.0).contains(&self.h)
                && (-200.0..=8_000.0).contains(&self.x)
                && (-50.0..=6_000.0).contains(&self.y)
        }
    }

    /// Keeps the main window's geometry: restores it at start, follows it while the app runs and
    /// writes it (at most every two seconds, only when it changed).
    #[derive(Default)]
    pub struct Keeper {
        path: Option<PathBuf>,
        pub geometry: Option<Geometry>,
        written: Option<Geometry>,
        last_write: Option<std::time::Instant>,
        /// Off-screen check done (once, when the monitor is known).
        checked: bool,
    }

    impl Keeper {
        /// From `path` (None: remember nothing, e.g. in tests). `min`: the window's minimum size.
        pub fn load(path: Option<PathBuf>, min: [f32; 2]) -> Keeper {
            let geometry = path
                .as_deref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|s| Geometry::parse(&s))
                .filter(|g| g.sane(min));
            Keeper {
                path,
                geometry,
                written: geometry,
                ..Keeper::default()
            }
        }

        /// The viewport with the last size and place.
        pub fn restore(&self, vb: egui::ViewportBuilder) -> egui::ViewportBuilder {
            match self.geometry {
                Some(g) => vb
                    .with_inner_size([g.w, g.h])
                    .with_position([g.x, g.y])
                    .with_maximized(g.maximized),
                None => vb,
            }
        }

        /// Call every frame (cheap: looks every 15th pass).
        pub fn track(&mut self, ctx: &egui::Context) {
            if ctx.cumulative_pass_nr() % 15 > 0 {
                return;
            }
            let info = ctx.input(|i| i.viewport().clone());
            if info.minimized == Some(true) || info.fullscreen == Some(true) {
                return;
            }
            let (Some(outer), Some(inner)) = (info.outer_rect, info.inner_rect) else {
                return; // Wayland: no positions
            };
            // A window restored onto a monitor that is not there any more sits on no monitor at
            // all (no monitor size): back into view, once.
            if !self.checked && ctx.cumulative_pass_nr() >= 30 {
                self.checked = true;
                if info.monitor_size.is_none() && self.geometry.is_some() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos2(40.0, 40.0)));
                }
            }
            let maximized = info.maximized == Some(true);
            let g = match (maximized, self.geometry) {
                (true, Some(g)) => Geometry {
                    maximized: true,
                    ..g
                },
                (true, None) => return,
                (false, _) => Geometry {
                    x: outer.min.x,
                    y: outer.min.y,
                    w: inner.width(),
                    h: inner.height(),
                    maximized: false,
                },
            };
            self.geometry = Some(g);
            self.write(false);
        }

        /// Write now if it changed (`now`: also within two seconds of the last write, e.g. on exit).
        pub fn write(&mut self, now: bool) {
            let (Some(path), Some(g)) = (&self.path, self.geometry) else {
                return;
            };
            if self.written == Some(g)
                || (!now
                    && self
                        .last_write
                        .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2)))
            {
                return;
            }
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if std::fs::write(path, g.line()).is_ok() {
                self.written = Some(g);
            }
            self.last_write = Some(std::time::Instant::now());
        }

        pub fn path(&self) -> Option<&Path> {
            self.path.as_deref()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn geometry_round_trips_and_nonsense_is_refused() {
            let g = Geometry {
                x: 120.0,
                y: 80.0,
                w: 1280.0,
                h: 720.0,
                maximized: true,
            };
            assert_eq!(Geometry::parse(&g.line()), Some(g));
            assert!(g.sane([900.0, 600.0]));
            assert!(
                !Geometry { w: 400.0, ..g }.sane([900.0, 600.0]),
                "below the minimum"
            );
            assert!(
                !Geometry { x: 20_000.0, ..g }.sane([900.0, 600.0]),
                "far off"
            );
            assert!(!Geometry { y: f32::NAN, ..g }.sane([900.0, 600.0]));
            assert_eq!(Geometry::parse("garbage"), None);
        }

        #[test]
        fn a_keeper_without_a_file_writes_nothing() {
            let mut k = Keeper::load(None, [900.0, 600.0]);
            k.geometry = Some(Geometry {
                x: 0.0,
                y: 0.0,
                w: 1000.0,
                h: 700.0,
                maximized: false,
            });
            k.write(true);
            assert!(k.path().is_none());
        }

        #[test]
        fn a_keeper_restores_what_it_wrote() {
            let dir = std::env::temp_dir().join(format!("suite-ui-kit-{}", std::process::id()));
            let path = dir.join("window.txt");
            let mut k = Keeper::load(Some(path.clone()), [900.0, 600.0]);
            assert!(k.geometry.is_none());
            k.geometry = Some(Geometry {
                x: 50.0,
                y: 60.0,
                w: 1300.0,
                h: 800.0,
                maximized: false,
            });
            k.write(true);
            let again = Keeper::load(Some(path), [900.0, 600.0]);
            assert_eq!(again.geometry, k.geometry);
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Checking layouts (tests)

/// Problems with what was drawn: widgets cut off at the left or right edge of the window (the
/// bottom is where scroll areas go on), texts that lie on each other. For the size tests: pass
/// every widget's name, rect and whether it is text.
pub fn layout_problems(window: Rect, items: &[(String, Rect, bool)]) -> Vec<String> {
    let mut out = Vec::new();
    let visible = |r: &Rect| {
        r.width() > 0.0
            && r.height() > 0.0
            && r.top() < window.bottom()
            && r.bottom() > window.top()
    };
    for (name, r, _) in items.iter().filter(|(_, r, _)| visible(r)) {
        if r.left() < window.left() - 0.5 || r.right() > window.right() + 0.5 {
            out.push(format!("'{name}' is cut off at the side: {r:?}"));
        }
    }
    let texts: Vec<_> = items
        .iter()
        .filter(|(_, r, t)| *t && visible(r) && window.contains_rect(*r))
        .collect();
    for (i, (a, ra, _)) in texts.iter().enumerate() {
        for (b, rb, _) in texts.iter().skip(i + 1) {
            let o = ra.intersect(*rb);
            if o.width() > 2.0
                && o.height() > 2.0
                && !ra.contains_rect(*rb)
                && !rb.contains_rect(*ra)
            {
                out.push(format!("'{a}' and '{b}' lie on each other"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlaps_and_overflow_are_found() {
        let w = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let items = vec![
            (
                "a".to_string(),
                Rect::from_min_size(pos2(10.0, 10.0), vec2(100.0, 20.0)),
                true,
            ),
            (
                "b".to_string(),
                Rect::from_min_size(pos2(50.0, 15.0), vec2(100.0, 20.0)),
                true,
            ),
            (
                "c".to_string(),
                Rect::from_min_size(pos2(750.0, 100.0), vec2(100.0, 20.0)),
                false,
            ),
            (
                "below the fold".to_string(),
                Rect::from_min_size(pos2(10.0, 590.0), vec2(100.0, 20.0)),
                true,
            ),
            (
                "d".to_string(),
                Rect::from_min_size(pos2(10.0, 300.0), vec2(100.0, 20.0)),
                true,
            ),
        ];
        let p = layout_problems(w, &items);
        assert_eq!(p.len(), 2, "{p:?}");
    }

    #[test]
    fn text_colours_meet_wcag_aa_on_every_surface() {
        fn lum(c: Color32) -> f32 {
            let f = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.039_28 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        }
        let ratio = |a: Color32, b: Color32| {
            let (a, b) = (lum(a), lum(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for bg in [c::BG0, c::BG1, c::BG2, c::BG3] {
            for fg in [
                c::TEXT_STRONG,
                c::TEXT,
                c::TEXT2,
                c::TEXT3,
                c::OK,
                c::WARN,
                c::LINK,
            ] {
                assert!(ratio(fg, bg) >= 4.5, "{fg:?} on {bg:?}: {}", ratio(fg, bg));
            }
        }
        for fill in [c::OK, c::WARN, c::ERROR, c::ACTIVE] {
            assert!(ratio(c::INK, fill) >= 4.5, "ink on {fill:?}");
        }
        assert!(ratio(Color32::WHITE, c::LIVE) >= 4.5);
    }
}
