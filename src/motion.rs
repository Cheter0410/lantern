//! Moving pictures: transitions between slides, shapes that fly or fade in with a click, and
//! Morph. Every effect is described as triangles with a picture on them ([`Motion::frame`]).
//! The outputs draw them on the graphics card (`app.rs`), NDI draws the same triangles here
//! ([`draw`]), so both show the same.

use crate::acts::{Act, Pose};
use crate::deck::Image;
use serde::{Deserialize, Serialize};

/// Which way things move.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
    LeftUp,
    RightUp,
    LeftDown,
    RightDown,
}

impl Dir {
    pub const STRAIGHT: [Dir; 4] = [Dir::Left, Dir::Right, Dir::Up, Dir::Down];

    fn v(self) -> [f32; 2] {
        match self {
            Dir::Left => [-1.0, 0.0],
            Dir::Right => [1.0, 0.0],
            Dir::Up => [0.0, -1.0],
            Dir::Down => [0.0, 1.0],
            Dir::LeftUp => [-1.0, -1.0],
            Dir::RightUp => [1.0, -1.0],
            Dir::LeftDown => [-1.0, 1.0],
            Dir::RightDown => [1.0, 1.0],
        }
    }

    fn back(self) -> Dir {
        match self {
            Dir::Left => Dir::Right,
            Dir::Right => Dir::Left,
            Dir::Up => Dir::Down,
            Dir::Down => Dir::Up,
            Dir::LeftUp => Dir::RightDown,
            Dir::RightUp => Dir::LeftDown,
            Dir::LeftDown => Dir::RightUp,
            Dir::RightDown => Dir::LeftUp,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Dir::Left => "To the left",
            Dir::Right => "To the right",
            Dir::Up => "Up",
            Dir::Down => "Down",
            Dir::LeftUp => "To the top left",
            Dir::RightUp => "To the top right",
            Dir::LeftDown => "To the bottom left",
            Dir::RightDown => "To the bottom right",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outline {
    Circle,
    Diamond,
    Box,
}

/// How a picture is uncovered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mask {
    Wipe(Dir),
    /// From the middle to the sides (`out`) or from the sides to the middle.
    Split {
        vertical: bool,
        out: bool,
    },
    Grow(Outline),
    Dissolve,
    Blinds {
        vertical: bool,
    },
    Checker {
        vertical: bool,
    },
    Bars {
        vertical: bool,
    },
    Wheel(u8),
}

/// How one slide follows the other.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fx {
    Fade,
    ThroughBlack,
    Push(Dir),
    Wipe(Dir),
    Cover(Dir),
    Uncover(Dir),
    Split {
        vertical: bool,
        out: bool,
    },
    Zoom {
        out: bool,
    },
    Shape {
        outline: Outline,
        out: bool,
    },
    Dissolve,
    Blinds {
        vertical: bool,
    },
    Checker {
        vertical: bool,
    },
    Bars {
        vertical: bool,
    },
    Wheel(u8),
    /// Shapes on both slides move to their new places (needs the shapes: `Kind::Morph`).
    Morph,
}

impl Fx {
    /// For the list in the settings of a slide (Morph comes only from a file).
    pub const CHOICES: [Fx; 13] = [
        Fx::ThroughBlack,
        Fx::Push(Dir::Left),
        Fx::Wipe(Dir::Right),
        Fx::Cover(Dir::Left),
        Fx::Uncover(Dir::Left),
        Fx::Split {
            vertical: true,
            out: true,
        },
        Fx::Zoom { out: false },
        Fx::Shape {
            outline: Outline::Circle,
            out: true,
        },
        Fx::Dissolve,
        Fx::Blinds { vertical: false },
        Fx::Checker { vertical: false },
        Fx::Bars { vertical: true },
        Fx::Wheel(1),
    ];

    pub fn name(self) -> &'static str {
        match self {
            Fx::Fade => "Fade",
            Fx::ThroughBlack => "Fade through black",
            Fx::Push(_) => "Push",
            Fx::Wipe(_) => "Wipe",
            Fx::Cover(_) => "Cover",
            Fx::Uncover(_) => "Uncover",
            Fx::Split { .. } => "Split",
            Fx::Zoom { .. } => "Zoom",
            Fx::Shape { .. } => "Shape",
            Fx::Dissolve => "Dissolve",
            Fx::Blinds { .. } => "Blinds",
            Fx::Checker { .. } => "Checkerboard",
            Fx::Bars { .. } => "Random bars",
            Fx::Wheel(_) => "Wheel",
            Fx::Morph => "Morph",
        }
    }

    /// The other ways this effect can run, with their names (none: it has only one).
    pub fn variants(self) -> Vec<(Fx, &'static str)> {
        let dirs = |f: fn(Dir) -> Fx| Dir::STRAIGHT.map(|d| (f(d), d.label())).to_vec();
        let lines = |f: fn(bool) -> Fx| vec![(f(false), "Horizontal"), (f(true), "Vertical")];
        match self {
            Fx::Push(_) => dirs(Fx::Push),
            Fx::Wipe(_) => dirs(Fx::Wipe),
            Fx::Cover(_) => dirs(Fx::Cover),
            Fx::Uncover(_) => dirs(Fx::Uncover),
            Fx::Split { .. } => {
                let f = |vertical, out| Fx::Split { vertical, out };
                vec![
                    (f(true, true), "Vertical, opening"),
                    (f(true, false), "Vertical, closing"),
                    (f(false, true), "Horizontal, opening"),
                    (f(false, false), "Horizontal, closing"),
                ]
            }
            Fx::Zoom { .. } => vec![
                (Fx::Zoom { out: false }, "In"),
                (Fx::Zoom { out: true }, "Out"),
            ],
            Fx::Shape { .. } => {
                let f = |outline, out| Fx::Shape { outline, out };
                vec![
                    (f(Outline::Circle, true), "Circle, opening"),
                    (f(Outline::Circle, false), "Circle, closing"),
                    (f(Outline::Diamond, true), "Diamond, opening"),
                    (f(Outline::Diamond, false), "Diamond, closing"),
                    (f(Outline::Box, true), "Box, opening"),
                    (f(Outline::Box, false), "Box, closing"),
                ]
            }
            Fx::Blinds { .. } => lines(|vertical| Fx::Blinds { vertical }),
            Fx::Checker { .. } => lines(|vertical| Fx::Checker { vertical }),
            Fx::Bars { .. } => lines(|vertical| Fx::Bars { vertical }),
            Fx::Wheel(_) => vec![
                (Fx::Wheel(1), "1 spoke"),
                (Fx::Wheel(2), "2 spokes"),
                (Fx::Wheel(4), "4 spokes"),
                (Fx::Wheel(8), "8 spokes"),
            ],
            _ => Vec::new(),
        }
    }
}

/// How a shape comes with a click (going away is the same backwards).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ObjFx {
    #[default]
    Appear,
    /// There all the time.
    Stay,
    Fade,
    /// From outside the slide.
    Fly(Dir),
    /// A short way, while it fades in.
    Float(Dir),
    Zoom {
        fade: bool,
    },
    /// Grows and turns.
    Turn,
    /// Opens around its upright axis.
    Swivel,
    Mask(Mask),
}

/// A shape in motion: which picture, and when.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Mover {
    pub pic: usize,
    pub fx: ObjFx,
    /// Comes (else it goes).
    pub entr: bool,
    /// Seconds.
    pub start: f32,
    pub len: f32,
    /// What it does besides coming or going.
    pub acts: Vec<Act>,
    /// Its place is this far from where its picture has it, in parts of the slide.
    pub shift: [f32; 2],
    /// The middle it grows and turns around, in the picture's page (none: that of the picture).
    pub about: Option<[f32; 2]>,
}

/// Where a picture of a shape is on its way in a Morph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// The picture's box, in parts of the output.
    pub rect: [f32; 4],
    /// Degrees, clockwise, around `about`.
    pub turn: f32,
    pub about: [f32; 2],
}

/// The way of a picture in a Morph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    pub pic: usize,
    pub from: Spot,
    pub to: Spot,
    /// How much of it shows at the beginning and at the end; below 0 and above 1 it stays at
    /// nothing and all for a while.
    pub alpha: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Slide(Fx),
    /// `base`: the slide without the shapes that move (none: the picture before).
    Build {
        base: Option<usize>,
        movers: Vec<Mover>,
    },
    Morph {
        from: usize,
        to: usize,
        ways: Vec<Way>,
    },
}

/// A picture of its own (a shape cut out, or a whole slide), its colours multiplied by its alpha.
#[derive(Clone)]
pub struct Pic {
    pub image: Image,
    /// Its box in parts of the output: x0, y0, x1, y1.
    pub rect: [f32; 4],
}

#[derive(Clone)]
pub struct Motion {
    pub kind: Kind,
    pub pics: Vec<Pic>,
    /// Seconds.
    pub len: f32,
    /// Where the slide is on the output (bars beside it): shapes show only there.
    pub area: [f32; 4],
    /// Something goes on moving after `len`: [`Motion::frame`] takes more than 1.
    pub endless: bool,
}

/// What is on a triangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Src {
    /// The picture before.
    Prev,
    /// The new picture.
    Cur,
    Pic(usize),
    /// The videos over the two slides.
    PrevVideo,
    CurVideo,
}

/// A corner: place in parts of the output, place in the picture (0..1), how much of it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub p: [f32; 2],
    pub uv: [f32; 2],
    pub a: f32,
}

/// Triangles with one picture.
#[derive(Clone, Debug)]
pub struct Part {
    pub src: Src,
    pub corners: Vec<Corner>,
    pub tris: Vec<[u32; 3]>,
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Quick first, then slower.
fn arrive(t: f32) -> f32 {
    let r = 1.0 - t.clamp(0.0, 1.0);
    1.0 - r * r * r
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub const FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

impl Part {
    fn new(src: Src) -> Part {
        Part {
            src,
            corners: Vec::new(),
            tris: Vec::new(),
        }
    }

    /// A polygon (corners in order, no dents).
    fn poly(&mut self, corners: &[Corner]) {
        if corners.len() < 3 {
            return;
        }
        let first = self.corners.len() as u32;
        self.corners.extend_from_slice(corners);
        for i in 1..corners.len() as u32 - 1 {
            self.tris.push([first, first + i, first + i + 1]);
        }
    }

    /// The whole picture in a box.
    fn whole(src: Src, r: [f32; 4], a: f32) -> Part {
        let mut p = Part::new(src);
        if a > 0.0 {
            p.poly(&[
                Corner {
                    p: [r[0], r[1]],
                    uv: [0.0, 0.0],
                    a,
                },
                Corner {
                    p: [r[2], r[1]],
                    uv: [1.0, 0.0],
                    a,
                },
                Corner {
                    p: [r[2], r[3]],
                    uv: [1.0, 1.0],
                    a,
                },
                Corner {
                    p: [r[0], r[3]],
                    uv: [0.0, 1.0],
                    a,
                },
            ]);
        }
        p
    }

    /// The whole picture in a box turned around a point; `aspect` is that of the output.
    fn turned(src: Src, r: [f32; 4], degrees: f32, about: [f32; 2], aspect: f32, a: f32) -> Part {
        let mut p = Part::whole(src, r, a);
        if degrees.abs() > 1e-3 {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let [cx, cy] = about;
            for c in &mut p.corners {
                let (x, y) = ((c.p[0] - cx) * aspect, c.p[1] - cy);
                c.p = [cx + (x * cos - y * sin) / aspect, cy + x * sin + y * cos];
            }
        }
        p
    }

    /// The part of a picture in a box that a mask shows.
    fn masked(src: Src, r: [f32; 4], mask: Mask, t: f32, aspect: f32) -> Part {
        let mut p = Part::new(src);
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        let own = if h.abs() > 1e-6 { aspect * w / h } else { 1.0 };
        for piece in mask.pieces(t.clamp(0.0, 1.0), own) {
            let corners: Vec<Corner> = piece
                .iter()
                .map(|[x, y, a]| Corner {
                    p: [r[0] + x * w, r[1] + y * h],
                    uv: [*x, *y],
                    a: *a,
                })
                .collect();
            p.poly(&corners);
        }
        p
    }

    /// What of this shows in a box `r` of its picture, with another picture in that box (a video
    /// on a slide that moves).
    pub fn window(&self, r: [f32; 4]) -> Part {
        let mut out = Part::new(self.src);
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        if w <= 0.0 || h <= 0.0 {
            return out;
        }
        for t in &self.tris {
            let mut poly: Vec<Corner> = t
                .iter()
                .filter_map(|i| self.corners.get(*i as usize).copied())
                .collect();
            for (axis, limit, side) in [
                (0, r[0], 1.0),
                (0, r[2], -1.0),
                (1, r[1], 1.0),
                (1, r[3], -1.0),
            ] {
                poly = cut(&poly, |c| (c.uv[axis] - limit) * side, mix_corners);
            }
            for c in &mut poly {
                c.uv = [(c.uv[0] - r[0]) / w, (c.uv[1] - r[1]) / h];
            }
            out.poly(&poly);
        }
        out
    }
}

fn mix_corners(a: &Corner, b: &Corner, t: f32) -> Corner {
    let m = |x: [f32; 2], y: [f32; 2]| [lerp(x[0], y[0], t), lerp(x[1], y[1], t)];
    Corner {
        p: m(a.p, b.p),
        uv: m(a.uv, b.uv),
        a: lerp(a.a, b.a, t),
    }
}

/// The part of a polygon where `side` is not negative.
fn cut<T: Copy>(poly: &[T], side: impl Fn(&T) -> f32, mix: impl Fn(&T, &T, f32) -> T) -> Vec<T> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (i, a) in poly.iter().enumerate() {
        let Some(b) = poly.get((i + 1) % poly.len()) else {
            continue;
        };
        let (da, db) = (side(a), side(b));
        if da >= 0.0 {
            out.push(*a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            out.push(mix(a, b, da / (da - db)));
        }
    }
    out
}

/// A steady "random" number from 0 to 1.
fn noise(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
    x ^= x >> 15;
    x = x.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2_ae35);
    x ^= x >> 16;
    (x & 0xffff) as f32 / 65535.0
}

type Piece = Vec<[f32; 3]>;

fn rect(x0: f32, y0: f32, x1: f32, y1: f32, a: f32) -> Piece {
    vec![[x0, y0, a], [x1, y0, a], [x1, y1, a], [x0, y1, a]]
}

/// A rectangle along x, or along y with `swap`.
fn bar(swap: bool, x0: f32, y0: f32, x1: f32, y1: f32) -> Piece {
    if swap {
        rect(y0, x0, y1, x1, 1.0)
    } else {
        rect(x0, y0, x1, y1, 1.0)
    }
}

impl Mask {
    /// The pieces of the unit square that show at `t` (0: nothing, 1: all), each with how much.
    /// `aspect`: width by height of what is masked.
    fn pieces(self, t: f32, aspect: f32) -> Vec<Piece> {
        if t <= 0.0 {
            return Vec::new();
        }
        if t >= 1.0 {
            return vec![rect(0.0, 0.0, 1.0, 1.0, 1.0)];
        }
        match self {
            Mask::Wipe(d) => {
                // An edge with a soft band runs across; `s` is how far a point lies along the way.
                let v = d.v();
                let n = v[0].abs() + v[1].abs();
                let along = |x: f32, y: f32| {
                    let one = |c: f32, v: f32| if v < 0.0 { 1.0 - c } else { c };
                    (one(x, v[0]) * v[0].abs() + one(y, v[1]) * v[1].abs()) / n
                };
                const SOFT: f32 = 0.12;
                let edge = t * (1.0 + SOFT);
                let full = edge - SOFT;
                let square = rect(0.0, 0.0, 1.0, 1.0, 1.0);
                let mix = |a: &[f32; 3], b: &[f32; 3], t: f32| {
                    [
                        lerp(a[0], b[0], t),
                        lerp(a[1], b[1], t),
                        lerp(a[2], b[2], t),
                    ]
                };
                let solid = cut(&square, |c| full - along(c[0], c[1]), mix);
                let mut soft = cut(&square, |c| along(c[0], c[1]) - full, mix);
                soft = cut(&soft, |c| edge - along(c[0], c[1]), mix);
                for c in &mut soft {
                    c[2] = ((edge - along(c[0], c[1])) / SOFT).clamp(0.0, 1.0);
                }
                vec![solid, soft]
            }
            Mask::Split { vertical, out } => {
                // Vertical: the gap is upright and opens to the sides.
                let h = t / 2.0;
                let b = |a, z| bar(!vertical, a, 0.0, z, 1.0);
                if out {
                    vec![b(0.5 - h, 0.5 + h)]
                } else {
                    vec![b(0.0, h), b(1.0 - h, 1.0)]
                }
            }
            Mask::Grow(outline) => {
                // Large enough at the end to reach the corners.
                let (n, reach) = match outline {
                    Outline::Circle => (96, (aspect * aspect + 1.0).sqrt() / 2.0),
                    Outline::Diamond => (4, (aspect + 1.0) / 2.0),
                    Outline::Box => {
                        let h = t / 2.0;
                        return vec![rect(0.5 - h, 0.5 - h, 0.5 + h, 0.5 + h, 1.0)];
                    }
                };
                let r = reach * t;
                let poly: Piece = (0..n)
                    .map(|i| {
                        let a = i as f32 / n as f32 * std::f32::consts::TAU;
                        [0.5 + a.cos() * r / aspect, 0.5 + a.sin() * r, 1.0]
                    })
                    .collect();
                vec![clip_square(poly)]
            }
            Mask::Dissolve => {
                let (nx, ny) = ((18.0 * aspect).round().clamp(2.0, 64.0) as u32, 18);
                let mut out = Vec::new();
                for y in 0..ny {
                    for x in 0..nx {
                        // Each tile has its moment, and fades in quickly.
                        let at = noise(y * 64 + x) * 0.85;
                        let a = ((t - at) / 0.15).clamp(0.0, 1.0);
                        if a > 0.0 {
                            let f = |i: u32, n: u32| i as f32 / n as f32;
                            out.push(rect(f(x, nx), f(y, ny), f(x + 1, nx), f(y + 1, ny), a));
                        }
                    }
                }
                out
            }
            Mask::Blinds { vertical } => {
                let n = 6;
                (0..n)
                    .map(|i| {
                        let a = i as f32 / n as f32;
                        bar(!vertical, a, 0.0, a + t / n as f32, 1.0)
                    })
                    .collect()
            }
            Mask::Checker { vertical } => {
                let (nx, ny) = (4, 6);
                let mut out = Vec::new();
                for y in 0..ny {
                    for x in 0..=nx {
                        // Every other row is half a field further.
                        let w = 1.0 / nx as f32;
                        let x0 = x as f32 * w - if y % 2 == 1 { w / 2.0 } else { 0.0 };
                        let (a, z) = (x0.max(0.0), (x0 + w * t).min(1.0));
                        if z > a {
                            let (y0, y1) = (y as f32 / ny as f32, (y + 1) as f32 / ny as f32);
                            out.push(bar(vertical, a, y0, z, y1));
                        }
                    }
                }
                out
            }
            Mask::Bars { vertical } => {
                let n = 96;
                (0..n)
                    .filter(|i| noise(*i + 7000) < t)
                    .map(|i| {
                        bar(
                            !vertical,
                            i as f32 / n as f32,
                            0.0,
                            (i + 1) as f32 / n as f32,
                            1.0,
                        )
                    })
                    .collect()
            }
            Mask::Wheel(spokes) => {
                let spokes = u32::from(spokes.clamp(1, 8));
                let turn = std::f32::consts::TAU / spokes as f32;
                let steps = 48 / spokes;
                let r = (aspect * aspect + 1.0).sqrt();
                let mut out = Vec::new();
                for s in 0..spokes {
                    for k in 0..steps {
                        let from = k as f32 / steps as f32;
                        let to = ((k + 1) as f32 / steps as f32).min(t);
                        if to <= from {
                            break;
                        }
                        // From the top, clockwise.
                        let at = |f: f32| {
                            let a = (s as f32 + f) * turn;
                            [0.5 + a.sin() * r / aspect, 0.5 - a.cos() * r, 1.0]
                        };
                        out.push(clip_square(vec![[0.5, 0.5, 1.0], at(from), at(to)]));
                    }
                }
                out
            }
        }
    }
}

fn clip_square(mut p: Piece) -> Piece {
    let mix = |a: &[f32; 3], b: &[f32; 3], t: f32| {
        [
            lerp(a[0], b[0], t),
            lerp(a[1], b[1], t),
            lerp(a[2], b[2], t),
        ]
    };
    for axis in 0..2 {
        p = cut(&p, |c| c[axis], mix);
        p = cut(&p, |c| 1.0 - c[axis], mix);
    }
    p
}

fn moved(r: [f32; 4], v: [f32; 2], by: f32) -> [f32; 4] {
    let (x, y) = (v[0] * by, v[1] * by);
    [r[0] + x, r[1] + y, r[2] + x, r[3] + y]
}

/// Bigger or smaller around the middle.
fn sized(r: [f32; 4], sx: f32, sy: f32) -> [f32; 4] {
    let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
    let (w, h) = ((r[2] - r[0]) / 2.0 * sx, (r[3] - r[1]) / 2.0 * sy);
    [cx - w, cy - h, cx + w, cy + h]
}

fn slide_frame(fx: Fx, t: f32, aspect: f32) -> Vec<Part> {
    let e = smooth(t);
    let prev = |r, a| Part::whole(Src::Prev, r, a);
    let cur = |r, a| Part::whole(Src::Cur, r, a);
    let mask = |m| vec![prev(FULL, 1.0), Part::masked(Src::Cur, FULL, m, e, aspect)];
    match fx {
        // Morph without its shapes: a fade.
        Fx::Fade | Fx::Morph => vec![prev(FULL, 1.0), cur(FULL, t)],
        Fx::ThroughBlack => {
            if t < 0.5 {
                vec![prev(FULL, 1.0 - 2.0 * t)]
            } else {
                vec![cur(FULL, 2.0 * t - 1.0)]
            }
        }
        Fx::Push(d) => vec![
            prev(moved(FULL, d.v(), e), 1.0),
            cur(moved(FULL, d.v(), e - 1.0), 1.0),
        ],
        Fx::Cover(d) => vec![prev(FULL, 1.0), cur(moved(FULL, d.v(), e - 1.0), 1.0)],
        Fx::Uncover(d) => vec![cur(FULL, 1.0), prev(moved(FULL, d.v(), e), 1.0)],
        Fx::Wipe(d) => mask(Mask::Wipe(d)),
        Fx::Split { vertical, out } => mask(Mask::Split { vertical, out }),
        Fx::Zoom { out } => {
            // In: both come nearer. Out: both go away.
            let (p, c) = if out {
                (lerp(1.0, 0.6, e), lerp(1.6, 1.0, e))
            } else {
                (lerp(1.0, 1.6, e), lerp(0.6, 1.0, e))
            };
            vec![prev(sized(FULL, p, p), 1.0 - e), cur(sized(FULL, c, c), e)]
        }
        Fx::Shape { outline, out: true } => mask(Mask::Grow(outline)),
        // Closing: the slide before gets smaller over the new one.
        Fx::Shape {
            outline,
            out: false,
        } => vec![
            cur(FULL, 1.0),
            Part::masked(Src::Prev, FULL, Mask::Grow(outline), 1.0 - e, aspect),
        ],
        Fx::Dissolve => vec![
            prev(FULL, 1.0),
            Part::masked(Src::Cur, FULL, Mask::Dissolve, t, aspect),
        ],
        Fx::Blinds { vertical } => mask(Mask::Blinds { vertical }),
        Fx::Checker { vertical } => mask(Mask::Checker { vertical }),
        Fx::Bars { vertical } => mask(Mask::Bars { vertical }),
        Fx::Wheel(n) => mask(Mask::Wheel(n)),
    }
}

/// A shape on its way: `p` 0 = not there yet, 1 = in its place.
fn mover_part(m: &Mover, r: [f32; 4], p: f32, aspect: f32) -> Part {
    let src = Src::Pic(m.pic);
    let p = p.clamp(0.0, 1.0);
    match m.fx {
        ObjFx::Stay => Part::whole(src, r, 1.0),
        ObjFx::Appear => Part::whole(src, r, if p > 0.0 { 1.0 } else { 0.0 }),
        ObjFx::Fade => Part::whole(src, r, p),
        ObjFx::Fly(d) => {
            let v = d.v();
            // As far as it takes to be outside.
            let far = |v: f32, lo: f32, hi: f32| match v {
                v if v < 0.0 => 1.0 - lo,
                v if v > 0.0 => hi,
                _ => 0.0,
            };
            let way = [v[0] * far(v[0], r[0], r[2]), v[1] * far(v[1], r[1], r[3])];
            Part::whole(src, moved(r, way, arrive(p) - 1.0), 1.0)
        }
        ObjFx::Float(d) => Part::whole(src, moved(r, d.v(), 0.1 * (arrive(p) - 1.0)), p),
        ObjFx::Zoom { fade } => {
            let s = arrive(p);
            Part::whole(src, sized(r, s, s), if fade { p } else { 1.0 })
        }
        ObjFx::Turn => {
            let s = arrive(p);
            let about = [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
            Part::turned(src, sized(r, s, s), 90.0 * (1.0 - s), about, aspect, p)
        }
        ObjFx::Swivel => {
            let s = (arrive(p) * std::f32::consts::FRAC_PI_2).sin();
            Part::whole(src, sized(r, s, 1.0), p)
        }
        ObjFx::Mask(mask) => {
            // Going away starts on the side where coming starts.
            let mask = match mask {
                Mask::Wipe(d) if !m.entr => Mask::Wipe(d.back()),
                m => m,
            };
            Part::masked(src, r, mask, smooth(p), aspect)
        }
    }
}

/// The shape moved, sized and turned as its acts have it at `now`; false: not to see.
fn posed(m: &Mover, part: &mut Part, r: [f32; 4], now: f32, area: [f32; 4], aspect: f32) -> bool {
    if m.acts.is_empty() && m.shift == [0.0; 2] {
        return true;
    }
    let mut pose = Pose::default();
    let mut seen = true;
    for a in &m.acts {
        seen &= a.apply(&mut pose, now);
    }
    let (w, h) = (area[2] - area[0], area[3] - area[1]);
    let [cx, cy] = match m.about {
        Some(a) => [area[0] + a[0] * w, area[1] + a[1] * h],
        None => [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0],
    };
    let (dx, dy) = ((pose.at[0] + m.shift[0]) * w, (pose.at[1] + m.shift[1]) * h);
    let (sin, cos) = pose.turn.to_radians().sin_cos();
    for c in &mut part.corners {
        let x = (c.p[0] - cx) * pose.size[0] * aspect;
        let y = (c.p[1] - cy) * pose.size[1];
        c.p = [
            cx + dx + (x * cos - y * sin) / aspect,
            cy + dy + x * sin + y * cos,
        ];
        c.a *= pose.alpha;
    }
    seen
}

fn between(a: &Spot, b: &Spot, t: f32) -> Spot {
    // The short way round.
    let turn = (b.turn - a.turn + 540.0).rem_euclid(360.0) - 180.0;
    Spot {
        rect: std::array::from_fn(|i| lerp(a.rect[i], b.rect[i], t)),
        turn: a.turn + turn * t,
        about: std::array::from_fn(|i| lerp(a.about[i], b.about[i], t)),
    }
}

impl Motion {
    /// The picture at `t` (0: begins, 1: done), back to front, on black. `aspect`: width by
    /// height of the output.
    pub fn frame(&self, t: f32, aspect: f32) -> Vec<Part> {
        let t = t.clamp(0.0, if self.endless { f32::MAX } else { 1.0 });
        let rect_of = |i: usize| self.pics.get(i).map_or(FULL, |p| p.rect);
        match &self.kind {
            Kind::Slide(fx) => slide_frame(*fx, t, aspect),
            Kind::Build { base, movers } => {
                let base = base.map_or(Src::Prev, Src::Pic);
                let mut out = vec![Part::whole(base, FULL, 1.0)];
                let now = t * self.len;
                for m in movers {
                    let p = ((now - m.start) / m.len.max(0.001)).clamp(0.0, 1.0);
                    let p = if m.entr { p } else { 1.0 - p };
                    let r = rect_of(m.pic);
                    let mut part = mover_part(m, r, p, aspect);
                    if posed(m, &mut part, r, now, self.area, aspect) {
                        out.push(part);
                    }
                }
                out
            }
            Kind::Morph { from, to, ways } => {
                let e = smooth(t);
                let mut out = vec![Part::whole(Src::Pic(*from), FULL, 1.0)];
                if from != to {
                    out.push(Part::whole(Src::Pic(*to), FULL, e));
                }
                for w in ways {
                    let s = between(&w.from, &w.to, e);
                    let a = lerp(w.alpha[0], w.alpha[1], e).clamp(0.0, 1.0);
                    let src = Src::Pic(w.pic);
                    out.push(Part::turned(src, s.rect, s.turn, s.about, aspect, a));
                }
                out
            }
        }
    }

    /// [`Motion::frame`] with the videos of the two slides in it (their boxes in parts of the
    /// output).
    pub fn frame_with(
        &self,
        t: f32,
        aspect: f32,
        prev_video: Option<[f32; 4]>,
        cur_video: Option<[f32; 4]>,
    ) -> Vec<Part> {
        let parts = self.frame(t, aspect);
        if prev_video.is_none() && cur_video.is_none() {
            return parts;
        }
        let e = smooth(t);
        let mut out = Vec::with_capacity(parts.len() + 2);
        let last = parts.len().saturating_sub(1);
        for (i, part) in parts.into_iter().enumerate() {
            let over = match (&self.kind, part.src) {
                // The video lies on its slide and goes with it.
                (Kind::Slide(_), Src::Prev) => prev_video.map(|v| (part.window(v), Src::PrevVideo)),
                (Kind::Slide(_), Src::Cur) => cur_video.map(|v| (part.window(v), Src::CurVideo)),
                // The same slide: it plays on under what moves.
                (Kind::Build { .. }, _) if i == 0 => {
                    cur_video.map(|v| (Part::whole(Src::CurVideo, v, 1.0), Src::CurVideo))
                }
                (Kind::Morph { .. }, _) if i == 0 => {
                    prev_video.map(|v| (Part::whole(Src::PrevVideo, v, 1.0 - e), Src::PrevVideo))
                }
                _ => None,
            };
            out.push(part);
            if let Some((mut v, src)) = over {
                v.src = src;
                out.push(v);
            }
            if i == last && matches!(self.kind, Kind::Morph { .. }) {
                out.extend(cur_video.map(|v| Part::whole(Src::CurVideo, v, e)));
            }
        }
        out
    }
}

// ---------------------------------------------------------------- drawing without a graphics card

/// A value that changes evenly over a triangle.
#[derive(Clone, Copy)]
struct Plane {
    dx: f32,
    dy: f32,
    c: f32,
}

impl Plane {
    fn at(&self, x: f32, y: f32) -> f32 {
        self.c + self.dx * x + self.dy * y
    }
}

/// Rows `y0..` of the output, `out` being just these rows.
fn triangle(img: &Image, c: [Corner; 3], w: u32, h: u32, y0: u32, out: &mut [u8]) {
    let px = c.map(|c| [c.p[0] * w as f32, c.p[1] * h as f32]);
    let area = (px[1][0] - px[0][0]) * (px[2][1] - px[0][1])
        - (px[2][0] - px[0][0]) * (px[1][1] - px[0][1]);
    if !area.is_finite() || area.abs() < 1e-6 || img.w == 0 || img.h == 0 {
        return;
    }
    let plane = |v: [f32; 3]| {
        let (a, b) = (v[1] - v[0], v[2] - v[0]);
        let dx = (a * (px[2][1] - px[0][1]) - b * (px[1][1] - px[0][1])) / area;
        let dy = (b * (px[1][0] - px[0][0]) - a * (px[2][0] - px[0][0])) / area;
        Plane {
            dx,
            dy,
            c: v[0] - dx * px[0][0] - dy * px[0][1],
        }
    };
    // In pixels of the picture.
    let (iw, ih) = (img.w as f32, img.h as f32);
    let u = plane(c.map(|c| c.uv[0] * iw));
    let v = plane(c.map(|c| c.uv[1] * ih));
    let a = plane(c.map(|c| c.a));
    let even = a.dx.abs() * w as f32 <= 1e-4 && a.dy.abs() * h as f32 <= 1e-4;
    // Pixel by pixel as it is: no resampling.
    let plain = (u.dx - 1.0).abs() < 1e-4
        && u.dy.abs() < 1e-4
        && v.dx.abs() < 1e-4
        && (v.dy - 1.0).abs() < 1e-4;
    let rows = out.len() as u32 / (w * 4).max(1);
    let top = px.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    let bottom = px.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    let from = (top - 0.5).ceil().max(y0 as f32) as u32;
    let to = (bottom - 0.5).ceil().clamp(0.0, (y0 + rows) as f32) as u32;
    for y in from..to {
        let cy = y as f32 + 0.5;
        // Where the edges cross the middle of this row.
        let (mut l, mut r) = (f32::MAX, f32::MIN);
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            // The same edge gives the same number in the triangle beside it.
            let (p, q) = if (px[i][1], px[i][0]) <= (px[j][1], px[j][0]) {
                (px[i], px[j])
            } else {
                (px[j], px[i])
            };
            if p[1] <= cy && cy < q[1] {
                let x = p[0] + (q[0] - p[0]) * ((cy - p[1]) / (q[1] - p[1]));
                l = l.min(x);
                r = r.max(x);
            }
        }
        if l >= r {
            continue;
        }
        let x0 = (l - 0.5).ceil().clamp(0.0, w as f32) as u32;
        let x1 = (r - 0.5).ceil().clamp(0.0, w as f32) as u32;
        if x0 >= x1 {
            continue;
        }
        let start = ((y - y0) * w + x0) as usize * 4;
        let Some(row) = out.get_mut(start..start + (x1 - x0) as usize * 4) else {
            continue;
        };
        let cx = x0 as f32 + 0.5;
        let (mut uu, mut vv, mut aa) = (u.at(cx, cy), v.at(cx, cy), a.at(cx, cy));
        if plain {
            let sy = (vv.max(0.0) as u32).min(img.h - 1);
            for (sx, d) in (uu.floor() as i64..).zip(row.chunks_exact_mut(4)) {
                let s = ((sy * img.w) as i64 + sx.clamp(0, i64::from(img.w) - 1)) as usize * 4;
                if let Some(s) = img.rgba.get(s..s + 4) {
                    over(d, [s[0], s[1], s[2], s[3]], weight(aa));
                }
                if !even {
                    aa += a.dx;
                }
            }
        } else if v.dx.abs() < 1e-5 {
            // Larger or smaller, not turned: the same two rows of the picture all along.
            stretched(img, [uu, vv], u.dx, [aa, a.dx], row);
        } else {
            for d in row.chunks_exact_mut(4) {
                over(d, sample(img, uu, vv), weight(aa));
                uu += u.dx;
                vv += v.dx;
                aa += a.dx;
            }
        }
    }
}

fn weight(a: f32) -> u32 {
    (a.clamp(0.0, 1.0) * 256.0 + 0.5) as u32
}

/// Two colours of a pixel at once (each in 16 bits).
const PAIR: u32 = 0x00ff_00ff;

/// All four colours of a pixel times `f` (0 to 256).
#[inline]
fn times(p: u32, f: u32) -> u32 {
    let low = ((p & PAIR) * f + 0x0080_0080) >> 8 & PAIR;
    let high = ((p >> 8 & PAIR) * f + 0x0080_0080) & !PAIR;
    low | high
}

/// From `a` to `b`, `f` of 256.
#[inline]
fn blend(a: u32, b: u32, f: u32) -> u32 {
    let g = 256 - f;
    let low = ((a & PAIR) * g + (b & PAIR) * f + 0x0080_0080) >> 8 & PAIR;
    let high = ((a >> 8 & PAIR) * g + (b >> 8 & PAIR) * f + 0x0080_0080) & !PAIR;
    low | high
}

/// `s` (multiplied by its alpha) over `d`.
#[inline]
fn over(d: &mut [u8], s: [u8; 4], a: u32) {
    if a == 256 && s[3] == 255 {
        d.copy_from_slice(&s);
        return;
    }
    let (Ok(under), s) = (<[u8; 4]>::try_from(&*d), u32::from_le_bytes(s)) else {
        return;
    };
    let s = if a == 256 { s } else { times(s, a) };
    // 0 to 255 as 0 to 256: what is covered whole is gone.
    let alpha = s >> 24;
    let keep = 256 - (alpha + (alpha >> 7));
    let [r, g, b, _] = times(u32::from_le_bytes(under), keep).to_le_bytes();
    let [sr, sg, sb, _] = s.to_le_bytes();
    d.copy_from_slice(&[
        r.saturating_add(sr),
        g.saturating_add(sg),
        b.saturating_add(sb),
        255,
    ]);
}

/// A row of a picture drawn larger or smaller: `sample` for each pixel, in whole numbers.
fn stretched(img: &Image, [u, v]: [f32; 2], step: f32, [mut a, da]: [f32; 2], out: &mut [u8]) {
    let y = (v - 0.5).clamp(0.0, (img.h - 1) as f32);
    let (y0, fy) = (y as usize, ((y - y.floor()) * 256.0) as u32);
    let y1 = (y0 + 1).min(img.h as usize - 1);
    let width = img.w as usize * 4;
    let rows = (
        img.rgba.get(y0 * width..(y0 + 1) * width),
        img.rgba.get(y1 * width..(y1 + 1) * width),
    );
    let (Some(upper), Some(lower)) = rows else {
        return;
    };
    const ONE: f32 = 65536.0;
    let end = i64::from(img.w - 1) << 16;
    let (mut x, step) = (((u - 0.5) * ONE) as i64, (step * ONE) as i64);
    let at = |row: &[u8], x: usize| match row.get(x * 4..x * 4 + 4) {
        Some(p) => u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
        None => 0,
    };
    let last = img.w as usize - 1;
    for d in out.chunks_exact_mut(4) {
        let xx = x.clamp(0, end) as usize;
        let (x0, fx) = (xx >> 16, (xx >> 8 & 0xff) as u32);
        let x1 = (x0 + 1).min(last);
        let top = blend(at(upper, x0), at(upper, x1), fx);
        let low = blend(at(lower, x0), at(lower, x1), fx);
        over(d, blend(top, low, fy).to_le_bytes(), weight(a));
        x += step;
        a += da;
    }
}

/// The picture between its pixels.
#[inline]
fn sample(img: &Image, u: f32, v: f32) -> [u8; 4] {
    let (x, y) = (
        (u - 0.5).clamp(0.0, (img.w - 1) as f32),
        (v - 0.5).clamp(0.0, (img.h - 1) as f32),
    );
    let (x0, y0) = (x as u32, y as u32);
    let (fx, fy) = (
        ((x - x0 as f32) * 256.0) as u32,
        ((y - y0 as f32) * 256.0) as u32,
    );
    let right = usize::from(x0 + 1 < img.w) * 4;
    let below = usize::from(y0 + 1 < img.h) * img.w as usize * 4;
    let i = (y0 as usize * img.w as usize + x0 as usize) * 4;
    let at = |i: usize| match img.rgba.get(i..i + 4) {
        Some(p) => u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
        None => 0,
    };
    let top = blend(at(i), at(i + right), fx);
    let low = blend(at(i + below), at(i + below + right), fx);
    blend(top, low, fy).to_le_bytes()
}

/// Draw the parts on black, only in `area` (parts of the output), `black` (0..1) over it, into
/// `out` (RGBA, `w` x `h`).
pub fn draw<'a>(
    parts: &[Part],
    area: [f32; 4],
    pic: impl Fn(Src) -> Option<&'a Image>,
    black: f32,
    w: u32,
    h: u32,
    out: &mut Vec<u8>,
) {
    let row = w as usize * 4;
    out.resize(row * h as usize, 0);
    if row == 0 || h == 0 {
        return;
    }
    let parts: Vec<(&Part, &Image)> = parts
        .iter()
        .filter_map(|p| Some((p, pic(p.src)?)))
        .collect();
    let keep = 256 - weight(black);
    let edge = |v: f32, n: u32| (v * n as f32).round().clamp(0.0, n as f32) as usize;
    let (left, right) = (edge(area[0], w) * 4, edge(area[2], w) * 4);
    let (top, bottom) = (edge(area[1], h), edge(area[3], h));
    // Some of the computer's cores: the rest of the program goes on.
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 2)
        .clamp(1, 6);
    let rows = (h as usize).div_ceil(threads);
    std::thread::scope(|s| {
        for (i, band) in out.chunks_mut(rows * row).enumerate() {
            let parts = &parts;
            s.spawn(move || {
                for px in band.chunks_exact_mut(4) {
                    px.copy_from_slice(&[0, 0, 0, 255]);
                }
                for (p, img) in parts {
                    for t in &p.tris {
                        let c = t.map(|i| p.corners.get(i as usize).copied());
                        if let [Some(a), Some(b), Some(c)] = c {
                            triangle(img, [a, b, c], w, h, (i * rows) as u32, band);
                        }
                    }
                }
                for (y, line) in band.chunks_exact_mut(row).enumerate() {
                    let y = y + i * rows;
                    let bars = if (top..bottom).contains(&y) {
                        [0..left.min(row), right.min(row)..row]
                    } else {
                        [0..row, row..row]
                    };
                    for b in bars {
                        for px in line[b].chunks_exact_mut(4) {
                            px.copy_from_slice(&[0, 0, 0, 255]);
                        }
                    }
                }
                if keep < 256 {
                    for px in band.chunks_exact_mut(4) {
                        for v in px.iter_mut().take(3) {
                            *v = ((u32::from(*v) * keep) >> 8) as u8;
                        }
                    }
                }
            });
        }
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn plain(w: u32, h: u32, c: [u8; 4]) -> Image {
        Image {
            w,
            h,
            rgba: Arc::new(c.repeat((w * h) as usize)),
        }
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    /// The picture of a motion between a red and a blue slide.
    fn shot(m: &Motion, t: f32, w: u32, h: u32) -> Vec<u8> {
        let (a, b) = (plain(w, h, RED), plain(w, h, BLUE));
        let mut out = Vec::new();
        draw(
            &m.frame(t, w as f32 / h as f32),
            m.area,
            |s| match s {
                Src::Prev => Some(&a),
                Src::Cur => Some(&b),
                Src::Pic(i) => m.pics.get(i).map(|p| &p.image),
                _ => None,
            },
            0.0,
            w,
            h,
            &mut out,
        );
        out
    }

    fn at(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2]]
    }

    fn slide(fx: Fx) -> Motion {
        Motion {
            kind: Kind::Slide(fx),
            pics: Vec::new(),
            len: 1.0,
            area: FULL,
            endless: false,
        }
    }

    fn all() -> Vec<Fx> {
        let mut v = vec![Fx::Fade, Fx::Morph];
        for f in Fx::CHOICES {
            v.push(f);
            v.extend(f.variants().into_iter().map(|(f, _)| f));
        }
        for d in [Dir::LeftUp, Dir::RightUp, Dir::LeftDown, Dir::RightDown] {
            v.extend([Fx::Wipe(d), Fx::Cover(d), Fx::Uncover(d)]);
        }
        v
    }

    /// Whatever the effect: it begins with the slide before and ends with the new one, on every
    /// pixel, so nothing jumps.
    #[test]
    fn every_transition_begins_and_ends_clean() {
        for fx in all() {
            let m = slide(fx);
            let first = shot(&m, 0.0, 97, 54);
            let last = shot(&m, 1.0, 97, 54);
            for y in 0..54 {
                for x in 0..97 {
                    assert_eq!(at(&first, 97, x, y), [255, 0, 0], "{fx:?} begins {x} {y}");
                    assert_eq!(at(&last, 97, x, y), [0, 0, 255], "{fx:?} ends {x} {y}");
                }
            }
        }
    }

    /// On the way there is always a slide: no gaps between the triangles, no pixel twice. (Red
    /// and blue together stay at full strength; only zoom and black may show black.)
    #[test]
    fn nothing_shines_through_on_the_way() {
        for fx in all() {
            if matches!(fx, Fx::ThroughBlack | Fx::Zoom { .. }) {
                continue;
            }
            for t in [0.03, 0.21, 0.5, 0.77, 0.98] {
                let p = shot(&slide(fx), t, 192, 108);
                for y in 0..108 {
                    for x in 0..192 {
                        let [r, _, b] = at(&p, 192, x, y);
                        let sum = u32::from(r) + u32::from(b);
                        assert!((252..=258).contains(&sum), "{fx:?} at {t}: {x} {y} {r} {b}");
                    }
                }
            }
        }
    }

    #[test]
    fn directions_are_the_ones_of_powerpoint() {
        // Push to the left: the new slide comes from the right.
        let p = shot(&slide(Fx::Push(Dir::Left)), 0.5, 100, 60);
        assert_eq!(at(&p, 100, 10, 30), [255, 0, 0]);
        assert_eq!(at(&p, 100, 90, 30), [0, 0, 255]);
        let p = shot(&slide(Fx::Wipe(Dir::Right)), 0.5, 100, 60);
        assert_eq!(at(&p, 100, 5, 30), [0, 0, 255]);
        assert_eq!(at(&p, 100, 95, 30), [255, 0, 0]);
        let p = shot(&slide(Fx::Uncover(Dir::Down)), 0.5, 100, 60);
        assert_eq!(at(&p, 100, 50, 5), [0, 0, 255]);
        assert_eq!(at(&p, 100, 50, 55), [255, 0, 0]);
    }

    fn sprite() -> Pic {
        Pic {
            image: plain(20, 12, [0, 255, 0, 255]),
            rect: [0.4, 0.4, 0.6, 0.6],
        }
    }

    #[test]
    fn a_shape_flies_in_and_out() {
        let build = |entr| Motion {
            kind: Kind::Build {
                base: None,
                movers: vec![Mover {
                    pic: 0,
                    fx: ObjFx::Fly(Dir::Up),
                    entr,
                    start: 0.5,
                    len: 0.5,
                    ..Mover::default()
                }],
            },
            pics: vec![sprite()],
            len: 1.0,
            area: FULL,
            endless: false,
        };
        let green = |p: &[u8]| {
            (0..60)
                .flat_map(|y| (0..100).map(move |x| (x, y)))
                .filter(|(x, y)| at(p, 100, *x, *y) == [0, 255, 0])
                .count()
        };
        // Its turn has not come: outside.
        assert_eq!(green(&shot(&build(true), 0.4, 100, 60)), 0);
        let on_the_way = shot(&build(true), 0.6, 100, 60);
        assert!(green(&on_the_way) > 0);
        assert_ne!(at(&on_the_way, 100, 50, 26), [0, 255, 0], "from below");
        let there = shot(&build(true), 1.0, 100, 60);
        assert_eq!(green(&there), 20 * 12);
        assert_eq!(at(&there, 100, 40, 24), [0, 255, 0]);
        assert_eq!(green(&shot(&build(false), 0.4, 100, 60)), 20 * 12);
        assert_eq!(green(&shot(&build(false), 1.0, 100, 60)), 0);
    }

    #[test]
    fn shapes_come_whole_with_every_effect() {
        for fx in [
            ObjFx::Appear,
            ObjFx::Fade,
            ObjFx::Fly(Dir::LeftUp),
            ObjFx::Float(Dir::Down),
            ObjFx::Zoom { fade: true },
            ObjFx::Zoom { fade: false },
            ObjFx::Turn,
            ObjFx::Swivel,
            ObjFx::Mask(Mask::Wheel(4)),
            ObjFx::Mask(Mask::Dissolve),
        ] {
            let m = Mover {
                pic: 0,
                fx,
                entr: true,
                start: 0.0,
                len: 1.0,
                ..Mover::default()
            };
            let m = Motion {
                kind: Kind::Build {
                    base: None,
                    movers: vec![m],
                },
                pics: vec![sprite()],
                len: 1.0,
                area: FULL,
                endless: false,
            };
            let p = shot(&m, 1.0, 100, 60);
            for (x, y) in [(40, 24), (59, 24), (40, 35), (59, 35), (50, 30)] {
                assert_eq!(at(&p, 100, x, y), [0, 255, 0], "{fx:?} {x} {y}");
            }
            assert_eq!(at(&p, 100, 39, 30), [255, 0, 0], "{fx:?}");
            assert_eq!(at(&shot(&m, 0.0, 100, 60), 100, 50, 30), [255, 0, 0]);
        }
    }

    #[test]
    fn morph_moves_a_shape_half_way() {
        let s = |x: f32, turn| Spot {
            rect: [x, 0.4, x + 0.2, 0.6],
            turn,
            about: [x + 0.1, 0.5],
        };
        let white = Pic {
            image: plain(100, 60, [255; 4]),
            rect: FULL,
        };
        let m = Motion {
            kind: Kind::Morph {
                from: 1,
                to: 1,
                ways: vec![Way {
                    pic: 0,
                    from: s(0.0, 350.0),
                    to: s(0.8, 10.0),
                    alpha: [1.0, 1.0],
                }],
            },
            pics: vec![sprite(), white],
            len: 1.0,
            area: FULL,
            endless: false,
        };
        let p = shot(&m, 0.5, 100, 60);
        // In the middle, upright (over 360 degrees, not the long way round).
        assert_eq!(at(&p, 100, 41, 25), [0, 255, 0]);
        assert_eq!(at(&p, 100, 58, 34), [0, 255, 0]);
        assert_eq!(at(&p, 100, 38, 30), [255, 255, 255]);
        assert_eq!(at(&p, 100, 10, 30), [255, 255, 255]);
    }

    /// A video on a slide moves with it.
    #[test]
    fn a_window_of_a_moving_slide() {
        let parts = slide(Fx::Push(Dir::Left)).frame(0.5, 1.6);
        let w = parts[1].window([0.25, 0.0, 0.5, 1.0]);
        let xs: Vec<f32> = w.corners.iter().map(|c| c.p[0]).collect();
        let (lo, hi) = (
            xs.iter().copied().fold(f32::MAX, f32::min),
            xs.iter().copied().fold(f32::MIN, f32::max),
        );
        assert!(
            (lo - 0.75).abs() < 1e-4 && (hi - 1.0).abs() < 1e-4,
            "{lo} {hi}"
        );
        assert!(w.corners.iter().any(|c| c.uv[0].abs() < 1e-4));
        assert!(w.corners.iter().any(|c| (c.uv[0] - 1.0).abs() < 1e-4));
    }

    /// NDI: `cargo test --release how_long -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_picture_takes() {
        for fx in all() {
            let m = slide(fx);
            let t = std::time::Instant::now();
            for i in 0..20 {
                shot(&m, i as f32 / 20.0, 1920, 1080);
            }
            println!("{fx:?}: {:.1} ms", t.elapsed().as_secs_f32() * 50.0);
        }
    }
}
