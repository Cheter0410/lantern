//! The suite's buttons: a block in the app's colour with a drawn symbol on the left, the word
//! beside it.
//!
//! **The same file in every suite app** (Pulse, Blueprint, Maestro, Beamweave, Lantern, Show
//! Master) – change it in all of them together. The app's own colour comes in once through
//! [`install`].
//!
//! - [`button`]: the normal one. [`IconButton::primary`]: the one thing to do here, at most one per
//!   view. [`IconButton::danger`]: deletes, stops. [`IconButton::quiet`]: dense rows and toolbars.
//! - [`icon_only`]: only the block; the word is its tooltip and its name for screen readers.
//! - Symbols are lines on a grid from -1 to 1, no font glyphs.

#![allow(dead_code)]

use crate::ui_kit::{c, mix, r, ts, Brand};
use egui::{
    pos2, vec2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Role, Sense, Shape,
    Stroke, StrokeKind, TextWrapMode, Ui, Vec2, WidgetInfo, WidgetText,
};

/// Height of a normal button; the block is as wide as it is high.
pub const H: f32 = 30.0;
/// In dense rows.
pub const H_SMALL: f32 = 26.0;
/// In show views, for fingers and from afar.
pub const H_LARGE: f32 = 44.0;

/// Tells the buttons the app's colour. Call once at start, next to `ui_kit::apply`.
pub fn install(ctx: &egui::Context, brand: Brand) {
    ctx.data_mut(|d| d.insert_temp(brand_id(), brand));
}

fn brand_id() -> egui::Id {
    egui::Id::unique("suite-ui-buttons-brand")
}

fn brand(ctx: &egui::Context) -> Brand {
    ctx.data(|d| d.get_temp(brand_id())).unwrap_or(Brand {
        color: c::ACTIVE,
        on: c::INK,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Normal,
    Primary,
    Danger,
    Quiet,
}

#[must_use = "add it with ui.add()"]
pub struct IconButton {
    icon: Icon,
    text: WidgetText,
    name: String,
    kind: Kind,
    selected: Option<bool>,
    height: f32,
    min_width: f32,
    only_icon: bool,
    color: Option<Color32>,
}

/// A button with a symbol and a word.
pub fn button(icon: Icon, text: impl Into<String>) -> IconButton {
    let name = text.into();
    IconButton {
        icon,
        text: name.clone().into(),
        name,
        kind: Kind::Normal,
        selected: None,
        height: H,
        min_width: 0.0,
        only_icon: false,
        color: None,
    }
}

/// Only the block; `name` is the tooltip and what screen readers say.
pub fn icon_only(icon: Icon, name: impl Into<String>) -> IconButton {
    IconButton {
        only_icon: true,
        ..button(icon, name)
    }
}

impl IconButton {
    /// The one thing to do here: filled with the app's colour.
    pub fn primary(mut self) -> Self {
        self.kind = Kind::Primary;
        self
    }
    /// Deletes, stops, removes: a red block.
    pub fn danger(mut self) -> Self {
        self.kind = Kind::Danger;
        self
    }
    /// The block only hints at the colour: many buttons side by side stay calm.
    pub fn quiet(mut self) -> Self {
        self.kind = Kind::Quiet;
        self
    }
    /// A switch or one of several choices: filled when on, quiet when off.
    pub fn selected(mut self, on: bool) -> Self {
        self.selected = Some(on);
        self
    }
    pub fn small(mut self) -> Self {
        self.height = H_SMALL;
        self
    }
    pub fn large(mut self) -> Self {
        self.height = H_LARGE;
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = h;
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }
    /// Another colour for the block, where the colour itself says something.
    pub fn color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }
}

impl egui::Widget for IconButton {
    fn ui(self, ui: &mut Ui) -> Response {
        let h = self.height;
        let brand = brand(ui.ctx());
        let size = if h >= H_LARGE { ts::TITLE } else { ts::BODY };
        let gap = (h * 0.32).round();
        let galley = (!self.only_icon).then(|| {
            let wrap = match ui.wrap_mode() {
                TextWrapMode::Extend => TextWrapMode::Extend,
                _ => TextWrapMode::Truncate,
            };
            let room = (ui.available_width() - h - 2.0 * gap).max(20.0);
            self.text
                .clone()
                .into_galley(ui, Some(wrap), room, FontId::proportional(size))
        });
        let width = galley
            .as_ref()
            .map_or(h, |g| h + 2.0 * gap + g.size().x)
            .max(self.min_width);
        let (rect, mut resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
        let enabled = ui.is_enabled();
        resp.widget_info(|| match self.selected {
            Some(on) => WidgetInfo::selected(Role::Button, enabled, on, &self.name),
            None => WidgetInfo::labeled(Role::Button, enabled, &self.name),
        });
        if ui.is_rect_visible(rect) {
            let down = enabled && resp.is_pointer_button_down_on();
            let over = enabled && (resp.hovered() || resp.has_focus());
            let on = self.selected == Some(true);
            let own = self.color.unwrap_or(match self.kind {
                Kind::Danger => c::LIVE,
                _ => brand.color,
            });
            let ink = match (self.color, self.kind) {
                (None, Kind::Danger) => Color32::WHITE,
                (None, _) => brand.on,
                (Some(k), _) => ink_on(k),
            };
            // Lighter under the pointer, darker while held.
            let shade = |k: Color32| {
                if down {
                    mix(k, c::INK, 0.18)
                } else if over {
                    mix(k, Color32::WHITE, 0.10)
                } else {
                    k
                }
            };
            let filled = self.kind == Kind::Primary || on;
            let (mut body, mut word, mut block, mut mark) = if filled {
                (shade(own), ink, mix(own, c::INK, 0.86), own)
            } else if self.kind == Kind::Quiet || self.selected == Some(false) {
                (shade(c::BG3), c::TEXT, shade(mix(c::BG3, own, 0.22)), own)
            } else {
                (shade(c::BG3), c::TEXT_STRONG, shade(own), ink)
            };
            if !enabled {
                (body, word, block, mark) = (c::BG2, c::OFF, c::BG3, c::OFF);
            }
            let p = ui.painter();
            let rad = CornerRadius::same(r::M);
            p.rect_filled(rect, rad, body);
            let square = Rect::from_min_size(rect.min, Vec2::splat(h));
            let left = if self.only_icon {
                rad
            } else {
                CornerRadius {
                    ne: 0,
                    se: 0,
                    ..rad
                }
            };
            p.rect_filled(square, left, block);
            paint(p, square.shrink(h * 0.27), self.icon, mark);
            if let Some(g) = galley {
                let free = rect.width() - h - g.size().x;
                let at = pos2(
                    square.right() + (free / 2.0).min(gap),
                    rect.center().y - g.size().y / 2.0,
                );
                p.galley_with_override_text_color(at, g, word);
            }
            if over && !filled {
                p.rect_stroke(
                    rect,
                    rad,
                    Stroke::new(1.0, mix(c::BG3, own, 0.6)),
                    StrokeKind::Inside,
                );
            }
        }
        if self.only_icon {
            resp = resp
                .on_hover_text(self.name.clone())
                .on_disabled_hover_text(self.name);
        }
        resp
    }
}

/// Dark or white ink, whichever reads better on `k`.
fn ink_on(k: Color32) -> Color32 {
    let l = 0.299 * f32::from(k.r()) + 0.587 * f32::from(k.g()) + 0.114 * f32::from(k.b());
    if l > 110.0 {
        c::INK
    } else {
        Color32::WHITE
    }
}

/// One stroke of a symbol.
enum S {
    /// A line through these points.
    L(&'static [(f32, f32)]),
    /// A filled convex shape.
    F(&'static [(f32, f32)]),
    /// A ring: centre and radius.
    O(f32, f32, f32),
    /// A dot.
    D(f32, f32, f32),
}
use S::{D, F, L, O};

macro_rules! icons {
    ($($name:ident => [$($s:expr),* $(,)?]),* $(,)?) => {
        /// The symbols. Pick by meaning; the same thing has the same symbol in every app.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon { $($name),* }
        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$name),*];
            fn strokes(self) -> &'static [S] {
                match self { $(Icon::$name => { const X: &[S] = &[$($s),*]; X })* }
            }
        }
    };
}

icons! {
    // Transport
    Play => [F(&[(-0.6, -0.9), (0.9, 0.0), (-0.6, 0.9)])],
    Pause => [F(&[(-0.7, -0.9), (-0.2, -0.9), (-0.2, 0.9), (-0.7, 0.9)]),
              F(&[(0.2, -0.9), (0.7, -0.9), (0.7, 0.9), (0.2, 0.9)])],
    Stop => [F(&[(-0.75, -0.75), (0.75, -0.75), (0.75, 0.75), (-0.75, 0.75)])],
    Record => [D(0.0, 0.0, 0.75)],
    Next => [F(&[(-0.8, -0.85), (0.45, 0.0), (-0.8, 0.85)]), L(&[(0.75, -0.85), (0.75, 0.85)])],
    Previous => [F(&[(0.8, -0.85), (-0.45, 0.0), (0.8, 0.85)]), L(&[(-0.75, -0.85), (-0.75, 0.85)])],
    // Edit
    Plus => [L(&[(0.0, -0.85), (0.0, 0.85)]), L(&[(-0.85, 0.0), (0.85, 0.0)])],
    Minus => [L(&[(-0.85, 0.0), (0.85, 0.0)])],
    Close => [L(&[(-0.75, -0.75), (0.75, 0.75)]), L(&[(0.75, -0.75), (-0.75, 0.75)])],
    Check => [L(&[(-0.85, 0.05), (-0.25, 0.7), (0.9, -0.65)])],
    Trash => [L(&[(-0.9, -0.6), (0.9, -0.6)]), L(&[(-0.3, -0.6), (-0.3, -0.95), (0.3, -0.95), (0.3, -0.6)]),
              L(&[(-0.65, -0.6), (-0.5, 0.95), (0.5, 0.95), (0.65, -0.6)])],
    Edit => [L(&[(-0.9, 0.9), (-0.7, 0.2), (0.5, -0.95), (0.95, -0.5), (-0.2, 0.7), (-0.9, 0.9)])],
    Duplicate => [L(&[(-0.9, -0.9), (0.35, -0.9), (0.35, 0.35), (-0.9, 0.35), (-0.9, -0.9)]),
                  L(&[(0.35, -0.35), (0.9, -0.35), (0.9, 0.9), (-0.35, 0.9), (-0.35, 0.35)])],
    Undo => [L(&[(-0.4, -0.85), (-0.9, -0.35), (-0.4, 0.15)]),
             L(&[(-0.9, -0.35), (0.4, -0.35), (0.85, 0.0), (0.85, 0.45), (0.4, 0.8), (-0.4, 0.8)])],
    Redo => [L(&[(0.4, -0.85), (0.9, -0.35), (0.4, 0.15)]),
             L(&[(0.9, -0.35), (-0.4, -0.35), (-0.85, 0.0), (-0.85, 0.45), (-0.4, 0.8), (0.4, 0.8)])],
    Move => [L(&[(0.0, -0.95), (0.0, 0.95)]), L(&[(-0.95, 0.0), (0.95, 0.0)]),
             L(&[(-0.3, -0.65), (0.0, -0.95), (0.3, -0.65)]), L(&[(-0.3, 0.65), (0.0, 0.95), (0.3, 0.65)]),
             L(&[(-0.65, -0.3), (-0.95, 0.0), (-0.65, 0.3)]), L(&[(0.65, -0.3), (0.95, 0.0), (0.65, 0.3)])],
    // Files
    File => [L(&[(-0.65, -0.95), (0.25, -0.95), (0.7, -0.5), (0.7, 0.95), (-0.65, 0.95), (-0.65, -0.95)]),
             L(&[(0.25, -0.95), (0.25, -0.45), (0.7, -0.45)])],
    Folder => [L(&[(-0.95, 0.75), (-0.95, -0.7), (-0.3, -0.7), (0.0, -0.4), (0.95, -0.4), (0.95, 0.75), (-0.95, 0.75)])],
    Save => [L(&[(-0.85, -0.85), (0.5, -0.85), (0.85, -0.5), (0.85, 0.85), (-0.85, 0.85), (-0.85, -0.85)]),
             L(&[(-0.4, -0.85), (-0.4, -0.35), (0.3, -0.35), (0.3, -0.85)]),
             L(&[(-0.45, 0.85), (-0.45, 0.2), (0.45, 0.2), (0.45, 0.85)])],
    Import => [L(&[(0.0, -0.95), (0.0, 0.35)]), L(&[(-0.45, -0.1), (0.0, 0.35), (0.45, -0.1)]),
               L(&[(-0.9, 0.3), (-0.9, 0.9), (0.9, 0.9), (0.9, 0.3)])],
    Export => [L(&[(0.0, 0.4), (0.0, -0.9)]), L(&[(-0.45, -0.45), (0.0, -0.9), (0.45, -0.45)]),
               L(&[(-0.9, 0.3), (-0.9, 0.9), (0.9, 0.9), (0.9, 0.3)])],
    Print => [L(&[(-0.5, -0.35), (-0.5, -0.95), (0.5, -0.95), (0.5, -0.35)]),
              L(&[(-0.5, 0.5), (-0.95, 0.5), (-0.95, -0.35), (0.95, -0.35), (0.95, 0.5), (0.5, 0.5)]),
              L(&[(-0.5, 0.15), (0.5, 0.15), (0.5, 0.95), (-0.5, 0.95), (-0.5, 0.15)])],
    // Look and find
    Search => [O(-0.2, -0.2, 0.65), L(&[(0.28, 0.28), (0.9, 0.9)])],
    Eye => [L(&[(-0.95, 0.0), (-0.5, -0.5), (0.0, -0.65), (0.5, -0.5), (0.95, 0.0),
                (0.5, 0.5), (0.0, 0.65), (-0.5, 0.5), (-0.95, 0.0)]), D(0.0, 0.0, 0.26)],
    EyeOff => [L(&[(-0.95, 0.0), (-0.5, -0.5), (0.0, -0.65), (0.5, -0.5), (0.95, 0.0),
                   (0.5, 0.5), (0.0, 0.65), (-0.5, 0.5), (-0.95, 0.0)]), L(&[(-0.8, 0.85), (0.8, -0.85)])],
    List => [L(&[(-0.4, -0.65), (0.95, -0.65)]), L(&[(-0.4, 0.0), (0.95, 0.0)]), L(&[(-0.4, 0.65), (0.95, 0.65)]),
             D(-0.82, -0.65, 0.13), D(-0.82, 0.0, 0.13), D(-0.82, 0.65, 0.13)],
    Grid => [L(&[(-0.85, -0.85), (-0.2, -0.85), (-0.2, -0.2), (-0.85, -0.2), (-0.85, -0.85)]),
             L(&[(0.2, -0.85), (0.85, -0.85), (0.85, -0.2), (0.2, -0.2), (0.2, -0.85)]),
             L(&[(-0.85, 0.2), (-0.2, 0.2), (-0.2, 0.85), (-0.85, 0.85), (-0.85, 0.2)]),
             L(&[(0.2, 0.2), (0.85, 0.2), (0.85, 0.85), (0.2, 0.85), (0.2, 0.2)])],
    // Directions
    Up => [L(&[(-0.75, 0.4), (0.0, -0.4), (0.75, 0.4)])],
    Down => [L(&[(-0.75, -0.4), (0.0, 0.4), (0.75, -0.4)])],
    Left => [L(&[(0.4, -0.75), (-0.4, 0.0), (0.4, 0.75)])],
    Right => [L(&[(-0.4, -0.75), (0.4, 0.0), (-0.4, 0.75)])],
    Refresh => [L(&[(0.8, -0.25), (0.45, -0.7), (0.0, -0.85), (-0.5, -0.7), (-0.82, -0.25), (-0.82, 0.25),
                    (-0.5, 0.7), (0.0, 0.85), (0.5, 0.7), (0.8, 0.3)]),
                L(&[(0.85, -0.85), (0.85, -0.22), (0.25, -0.22)])],
    // Things
    Settings => [L(&[(-0.95, -0.6), (0.95, -0.6)]), L(&[(-0.95, 0.0), (0.95, 0.0)]), L(&[(-0.95, 0.6), (0.95, 0.6)]),
                 D(0.35, -0.6, 0.24), D(-0.4, 0.0, 0.24), D(0.5, 0.6, 0.24)],
    Screen => [L(&[(-0.95, -0.75), (0.95, -0.75), (0.95, 0.45), (-0.95, 0.45), (-0.95, -0.75)]),
               L(&[(0.0, 0.45), (0.0, 0.85)]), L(&[(-0.5, 0.88), (0.5, 0.88)])],
    Image => [L(&[(-0.95, -0.8), (0.95, -0.8), (0.95, 0.8), (-0.95, 0.8), (-0.95, -0.8)]),
              L(&[(-0.9, 0.6), (-0.3, -0.1), (0.15, 0.4), (0.45, 0.1), (0.9, 0.6)]), D(0.45, -0.35, 0.16)],
    Video => [L(&[(-0.95, -0.6), (0.35, -0.6), (0.35, 0.6), (-0.95, 0.6), (-0.95, -0.6)]),
              F(&[(0.5, 0.0), (0.95, -0.5), (0.95, 0.5)])],
    Sound => [F(&[(-0.45, -0.3), (0.05, -0.8), (0.05, 0.8), (-0.45, 0.3)]),
              F(&[(-0.9, -0.3), (-0.45, -0.3), (-0.45, 0.3), (-0.9, 0.3)]),
              L(&[(0.4, -0.35), (0.52, 0.0), (0.4, 0.35)]), L(&[(0.72, -0.65), (0.92, 0.0), (0.72, 0.65)])],
    Music => [L(&[(-0.35, 0.6), (-0.35, -0.85), (0.8, -0.95), (0.8, 0.4)]), D(-0.6, 0.62, 0.28), D(0.55, 0.45, 0.28)],
    Text => [L(&[(-0.8, -0.5), (-0.8, -0.85), (0.8, -0.85), (0.8, -0.5)]), L(&[(0.0, -0.85), (0.0, 0.9)]),
             L(&[(-0.35, 0.9), (0.35, 0.9)])],
    Light => [L(&[(-0.35, -0.95), (0.35, -0.95), (0.55, -0.3), (-0.55, -0.3), (-0.35, -0.95)]),
              L(&[(-0.5, 0.0), (-0.85, 0.9)]), L(&[(0.0, 0.0), (0.0, 0.9)]), L(&[(0.5, 0.0), (0.85, 0.9)])],
    Network => [L(&[(0.0, -0.35), (0.0, 0.05)]), L(&[(-0.65, 0.4), (-0.65, 0.05), (0.65, 0.05), (0.65, 0.4)]),
                L(&[(-0.35, -0.95), (0.35, -0.95), (0.35, -0.35), (-0.35, -0.35), (-0.35, -0.95)]),
                L(&[(-0.95, 0.4), (-0.35, 0.4), (-0.35, 0.9), (-0.95, 0.9), (-0.95, 0.4)]),
                L(&[(0.35, 0.4), (0.95, 0.4), (0.95, 0.9), (0.35, 0.9), (0.35, 0.4)])],
    Clock => [O(0.0, 0.0, 0.88), L(&[(0.0, -0.5), (0.0, 0.05), (0.4, 0.3)])],
    Flag => [L(&[(-0.6, 0.95), (-0.6, -0.9), (0.75, -0.45), (-0.6, 0.05)])],
    Link => [L(&[(-0.1, -0.4), (-0.55, -0.4), (-0.9, 0.0), (-0.55, 0.4), (-0.1, 0.4)]),
             L(&[(0.1, -0.4), (0.55, -0.4), (0.9, 0.0), (0.55, 0.4), (0.1, 0.4)]), L(&[(-0.4, 0.0), (0.4, 0.0)])],
    Lock => [L(&[(-0.7, -0.1), (0.7, -0.1), (0.7, 0.9), (-0.7, 0.9), (-0.7, -0.1)]),
             L(&[(-0.42, -0.1), (-0.42, -0.6), (-0.2, -0.92), (0.2, -0.92), (0.42, -0.6), (0.42, -0.1)])],
    Unlock => [L(&[(-0.7, -0.1), (0.7, -0.1), (0.7, 0.9), (-0.7, 0.9), (-0.7, -0.1)]),
               L(&[(-0.42, -0.1), (-0.42, -0.6), (-0.2, -0.92), (0.2, -0.92), (0.42, -0.6)])],
    Power => [L(&[(0.0, -0.95), (0.0, -0.05)]),
              L(&[(-0.45, -0.65), (-0.8, -0.2), (-0.8, 0.35), (-0.4, 0.8), (0.0, 0.9), (0.4, 0.8),
                  (0.8, 0.35), (0.8, -0.2), (0.45, -0.65)])],
    User => [O(0.0, -0.45, 0.42), L(&[(-0.85, 0.9), (-0.7, 0.4), (-0.3, 0.2), (0.3, 0.2), (0.7, 0.4), (0.85, 0.9)])],
    Warning => [L(&[(0.0, -0.9), (0.95, 0.8), (-0.95, 0.8), (0.0, -0.9)]), L(&[(0.0, -0.25), (0.0, 0.3)]),
                D(0.0, 0.55, 0.11)],
    Info => [O(0.0, 0.0, 0.88), L(&[(0.0, -0.05), (0.0, 0.5)]), D(0.0, -0.42, 0.12)],
    More => [D(-0.7, 0.0, 0.18), D(0.0, 0.0, 0.18), D(0.7, 0.0, 0.18)],
    // Maps, plans, tempo
    Shape => [L(&[(-0.8, -0.55), (0.75, -0.8), (0.65, 0.75), (-0.6, 0.6), (-0.8, -0.55)]),
              D(-0.8, -0.55, 0.17), D(0.75, -0.8, 0.17), D(0.65, 0.75, 0.17), D(-0.6, 0.6, 0.17)],
    Table => [L(&[(-0.9, -0.8), (0.9, -0.8), (0.9, 0.8), (-0.9, 0.8), (-0.9, -0.8)]),
              L(&[(-0.9, -0.25), (0.9, -0.25)]), L(&[(-0.9, 0.28), (0.9, 0.28)]), L(&[(-0.25, -0.8), (-0.25, 0.8)])],
    Metronome => [L(&[(-0.35, -0.9), (0.35, -0.9), (0.75, 0.9), (-0.75, 0.9), (-0.35, -0.9)]),
                  L(&[(0.0, 0.55), (0.75, -0.7)])],
    Pulse => [L(&[(-0.95, 0.1), (-0.45, 0.1), (-0.2, -0.75), (0.2, 0.8), (0.45, 0.1), (0.95, 0.1)])],
}

/// Draws a symbol into `rect`, for places other than buttons.
pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let half = rect.width().min(rect.height()) / 2.0;
    let at = |(x, y): (f32, f32)| -> Pos2 { rect.center() + vec2(x, y) * half };
    let line = Stroke::new((half * 0.21).max(1.4), color);
    for s in icon.strokes() {
        match s {
            L(pts) => {
                let pts: Vec<Pos2> = pts.iter().map(|q| at(*q)).collect();
                let closed = pts.len() > 3 && pts.first() == pts.last();
                p.add(if closed {
                    Shape::closed_line(pts[..pts.len() - 1].to_vec(), line)
                } else {
                    Shape::line(pts, line)
                });
            }
            F(pts) => {
                let pts = pts.iter().map(|q| at(*q)).collect();
                p.add(Shape::convex_polygon(pts, color, Stroke::NONE));
            }
            O(x, y, r) => {
                p.circle_stroke(at((*x, *y)), r * half, line);
            }
            D(x, y, r) => {
                p.circle_filled(at((*x, *y)), r * half, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_symbol_draws_inside_its_square() {
        for i in Icon::ALL {
            assert!(!i.strokes().is_empty(), "{i:?}");
            for s in i.strokes() {
                let ok = match s {
                    L(p) => p.len() > 1 && p.iter().all(|q| q.0.abs() <= 1.0 && q.1.abs() <= 1.0),
                    F(p) => p.len() > 2 && p.iter().all(|q| q.0.abs() <= 1.0 && q.1.abs() <= 1.0),
                    O(x, y, r) | D(x, y, r) => x.abs() + r <= 1.0 && y.abs() + r <= 1.0,
                };
                assert!(ok, "{i:?} leaves its square");
            }
        }
    }
}
