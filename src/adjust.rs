//! Fitting the picture to one display: cropped, moved, pulled into shape at its corners and
//! darker. What was painted for the output is turned into small triangles and bent; without
//! an adjustment nothing of this runs.

use crate::show::Adjust;
use egui::epaint::{Mesh, Vertex};
use egui::{pos2, Color32, Pos2, Rect, Shape};

/// Triangles are split until their edges are at most this part of the picture.
const FINE: f32 = 1.0 / 24.0;

/// The mapping of the unit square to four corners (left top, right top, right bottom, left
/// bottom), with perspective.
#[derive(Clone, Copy, Debug)]
pub struct Quad([f32; 8]);

impl Quad {
    /// None when the corners make no proper shape.
    pub fn new(c: [[f32; 2]; 4]) -> Option<Quad> {
        // Every corner turns the same way: nothing is folded over.
        for i in 0..4 {
            let (a, b, d) = (c[i], c[(i + 1) % 4], c[(i + 2) % 4]);
            let turn = (b[0] - a[0]) * (d[1] - b[1]) - (b[1] - a[1]) * (d[0] - b[0]);
            if !turn.is_finite() || turn < 1e-4 {
                return None;
            }
        }
        let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = c;
        let (dx1, dy1) = (x1 - x2, y1 - y2);
        let (dx2, dy2) = (x3 - x2, y3 - y2);
        let (sx, sy) = (x0 - x1 + x2 - x3, y0 - y1 + y2 - y3);
        let det = dx1 * dy2 - dx2 * dy1;
        if det.abs() < 1e-9 {
            return None;
        }
        let g = (sx * dy2 - dx2 * sy) / det;
        let h = (dx1 * sy - sx * dy1) / det;
        Some(Quad([
            x1 - x0 + g * x1,
            x3 - x0 + h * x3,
            x0,
            y1 - y0 + g * y1,
            y3 - y0 + h * y3,
            y0,
            g,
            h,
        ]))
    }

    pub fn at(&self, u: f32, v: f32) -> [f32; 2] {
        let [a, b, c, d, e, f, g, h] = self.0;
        let w = (g * u + h * v + 1.0).max(1e-6);
        [(a * u + b * v + c) / w, (d * u + e * v + f) / w]
    }
}

#[derive(Clone, Copy)]
struct Point {
    /// In parts of the cropped picture.
    p: [f32; 2],
    uv: Pos2,
    color: Color32,
}

fn between(a: Point, b: Point, t: f32) -> Point {
    let m = |x: f32, y: f32| x + (y - x) * t;
    let c = |x: u8, y: u8| m(f32::from(x), f32::from(y)).round() as u8;
    let (x, y) = (a.color.to_array(), b.color.to_array());
    Point {
        p: [m(a.p[0], b.p[0]), m(a.p[1], b.p[1])],
        uv: pos2(m(a.uv.x, b.uv.x), m(a.uv.y, b.uv.y)),
        color: Color32::from_rgba_premultiplied(
            c(x[0], y[0]),
            c(x[1], y[1]),
            c(x[2], y[2]),
            c(x[3], y[3]),
        ),
    }
}

/// Cut a polygon off at one side.
fn cut(poly: &[Point], axis: usize, at: f32, keep_above: bool) -> Vec<Point> {
    let inside = |p: &Point| {
        if keep_above {
            p.p[axis] >= at
        } else {
            p.p[axis] <= at
        }
    };
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (i, a) in poly.iter().enumerate() {
        let b = &poly[(i + 1) % poly.len()];
        if inside(a) {
            out.push(*a);
        }
        if inside(a) != inside(b) {
            out.push(between(*a, *b, (at - a.p[axis]) / (b.p[axis] - a.p[axis])));
        }
    }
    out
}

fn split(t: [Point; 3], q: &Quad, to: Rect, out: &mut Mesh, depth: u32) {
    let long = |a: Point, b: Point| (a.p[0] - b.p[0]).hypot(a.p[1] - b.p[1]);
    let l = [long(t[0], t[1]), long(t[1], t[2]), long(t[2], t[0])];
    let most = l.iter().copied().fold(0.0, f32::max);
    if most > FINE && depth < 24 {
        let i = l.iter().position(|x| *x >= most).unwrap_or(0);
        let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
        let m = between(a, b, 0.5);
        split([a, m, c], q, to, out, depth + 1);
        split([m, b, c], q, to, out, depth + 1);
        return;
    }
    let first = out.vertices.len() as u32;
    for p in t {
        let [x, y] = q.at(p.p[0], p.p[1]);
        out.vertices.push(Vertex {
            pos: pos2(to.left() + x * to.width(), to.top() + y * to.height()),
            uv: p.uv,
            color: p.color,
        });
    }
    out.indices.extend([first, first + 1, first + 2]);
}

/// A shape as triangles: those the outputs are painted with.
fn triangles(shape: &Shape) -> Option<Mesh> {
    match shape {
        Shape::Mesh(m) => Some((**m).clone()),
        Shape::Rect(r) => {
            let (tex, uv) = match &r.brush {
                Some(b) => (b.fill_texture_id, b.uv),
                None => (
                    egui::TextureId::default(),
                    Rect::from_min_max(egui::epaint::WHITE_UV, egui::epaint::WHITE_UV),
                ),
            };
            let mut m = Mesh::with_texture(tex);
            m.add_rect_with_uv(r.rect, uv, r.fill);
            Some(m)
        }
        _ => None,
    }
}

/// Bend what was painted into `rect` (with its clip) as the display needs it.
pub fn bend(shape: &Shape, clip: Rect, rect: Rect, a: &Adjust, q: &Quad) -> Shape {
    let Some(m) = triangles(shape) else {
        return Shape::Noop;
    };
    let [l, t, r, b] = a.crop.map(|c| c.clamp(0.0, 0.45));
    let part = |p: Pos2| {
        [
            ((p.x - rect.left()) / rect.width().max(1.0) - l) / (1.0 - l - r),
            ((p.y - rect.top()) / rect.height().max(1.0) - t) / (1.0 - t - b),
        ]
    };
    let (lo, hi) = (part(clip.min), part(clip.max));
    let lo = [lo[0].max(0.0), lo[1].max(0.0)];
    let hi = [hi[0].min(1.0), hi[1].min(1.0)];
    let mut out = Mesh::with_texture(m.texture_id);
    for i in m.indices.chunks_exact(3) {
        let v = |n: usize| {
            m.vertices.get(i[n] as usize).map(|v| Point {
                p: part(v.pos),
                uv: v.uv,
                color: v.color,
            })
        };
        let (Some(a), Some(b), Some(c)) = (v(0), v(1), v(2)) else {
            continue;
        };
        let mut poly = vec![a, b, c];
        for axis in 0..2 {
            poly = cut(&poly, axis, lo[axis], true);
            poly = cut(&poly, axis, hi[axis], false);
        }
        for k in 1..poly.len().saturating_sub(1) {
            split([poly[0], poly[k], poly[k + 1]], q, rect, &mut out, 0);
        }
    }
    Shape::mesh(out)
}

/// Paint an output, adjusted to its display.
pub fn painted(
    ctx: &egui::Context,
    rect: Rect,
    adjust: Option<&Adjust>,
    paint: impl FnOnce(&egui::Painter),
) {
    let layer = egui::LayerId::background();
    let p = ctx.layer_painter(layer);
    let Some((a, q)) = adjust
        .filter(|a| a.changes())
        .and_then(|a| Some((a, Quad::new(a.corners)?)))
    else {
        paint(&p);
        return;
    };
    p.rect_filled(rect, 0.0, Color32::BLACK);
    let next = || ctx.graphics_mut(|g| g.entry(layer).next_idx());
    let from = next();
    paint(&p);
    let to = next();
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        for i in from.0..to.0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |s| {
                s.shape = bend(&s.shape, s.clip_rect, rect, a, &q);
                s.clip_rect = Rect::EVERYTHING;
            });
        }
    });
    if a.brightness < 1.0 {
        let dark = ((1.0 - a.brightness.clamp(0.0, 1.0)) * 255.0).round() as u8;
        p.rect_filled(rect, 0.0, Color32::from_black_alpha(dark));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn corners_land_where_they_are_put() {
        let c = [[0.1, 0.05], [0.95, 0.0], [1.0, 1.0], [0.0, 0.9]];
        let q = Quad::new(c).unwrap();
        for (uv, want) in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
            .iter()
            .zip(c)
        {
            let p = q.at(uv[0], uv[1]);
            assert!((p[0] - want[0]).abs() < 1e-4 && (p[1] - want[1]).abs() < 1e-4);
        }
        assert!(Quad::new([[0.0, 0.0], [1.0, 0.0], [0.2, 0.1], [0.0, 1.0]]).is_none());
        assert!(Quad::new([[1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0]]).is_none());
    }

    #[test]
    fn a_cropped_picture_fills_the_display() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 500.0));
        let a = Adjust {
            crop: [0.1, 0.0, 0.1, 0.2],
            ..Adjust::default()
        };
        let q = Quad::new(a.corners).unwrap();
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let mut m = Mesh::with_texture(egui::TextureId::User(1));
        m.add_rect_with_uv(rect, whole, Color32::WHITE);
        let Shape::Mesh(m) = bend(&Shape::mesh(m), rect, rect, &a, &q) else {
            panic!("a mesh")
        };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(near(m.calc_bounds().width(), 1000.0) && near(m.calc_bounds().height(), 500.0));
        for v in &m.vertices {
            assert!(near(v.uv.x, 0.1 + 0.8 * v.pos.x / 1000.0), "{v:?}");
            assert!(near(v.uv.y, 0.8 * v.pos.y / 500.0), "{v:?}");
        }
        assert!(m.vertices.len() < 20_000);
    }
}
