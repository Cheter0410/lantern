//! Pictures that lie over the slides: names (lower thirds), a logo, a clock, and the pause
//! picture. They are drawn here once, as pixels, and then laid over the outputs and NDI.
//!
//! All pictures here have their colours multiplied by the alpha.

use crate::deck::Image;
use crate::show::{Corner, TitleCfg, TitleLook};
use std::sync::Arc;

/// A picture over the slides.
#[derive(Clone)]
pub struct Over {
    pub image: Image,
    /// Left and top, in pixels of the output.
    pub at: (i32, i32),
    pub alpha: f32,
    /// How much of its width shows, from the left (0..1).
    pub reveal: f32,
}

impl Over {
    /// Columns that show.
    fn cols(&self) -> i32 {
        (self.image.w as f32 * self.reveal.clamp(0.0, 1.0)).round() as i32
    }

    /// Same place, same look (the picture by its memory).
    pub fn same(&self, o: &Over) -> bool {
        Arc::ptr_eq(&self.image.rgba, &o.image.rgba)
            && (self.at, self.alpha, self.reveal) == (o.at, o.alpha, o.reveal)
    }
}

/// Lay `o` over a picture of `w` x `h`. `bright`: 1 as it is, 0 black (the blackout).
/// `out` keeps its alpha when it is see-through itself.
pub fn lay_over(out: &mut [u8], w: u32, h: u32, o: &Over, bright: f32) {
    let k = (o.alpha.clamp(0.0, 1.0) * 256.0).round() as u32;
    let kc = (f32::from(k as u16) * bright.clamp(0.0, 1.0)).round() as u32;
    let (x0, y0) = o.at;
    let from = (-x0).max(0);
    let to = o.cols().min(w as i32 - x0);
    if k == 0 || from >= to {
        return;
    }
    for y in 0..o.image.h as i32 {
        let ty = y + y0;
        if ty < 0 || ty >= h as i32 {
            continue;
        }
        let s = ((y * o.image.w as i32 + from) * 4) as usize;
        let d = ((ty * w as i32 + x0 + from) * 4) as usize;
        let n = ((to - from) * 4) as usize;
        let (Some(src), Some(dst)) = (o.image.rgba.get(s..s + n), out.get_mut(d..d + n)) else {
            continue;
        };
        for (p, q) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let a = (u32::from(p[3]) * k) >> 8;
            if a == 0 {
                continue;
            }
            if a == 255 && kc == 256 {
                q.copy_from_slice(p);
                continue;
            }
            let rest = 255 - a;
            for c in 0..3 {
                let v = ((u32::from(p[c]) * kc) >> 8) + (u32::from(q[c]) * rest + 127) / 255;
                q[c] = v.min(255) as u8;
            }
            q[3] = (a + (u32::from(q[3]) * rest + 127) / 255).min(255) as u8;
        }
    }
}

/// Colours no longer multiplied (NDI wants them so).
pub fn straight(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4) {
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            for v in p.iter_mut().take(3) {
                *v = (u32::from(*v) * 255 / a).min(255) as u8;
            }
        }
    }
}

/// Pixels being painted.
struct Canvas {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        let (w, h) = (w.max(1), h.max(1));
        Canvas {
            w,
            h,
            px: vec![0; (w * h * 4) as usize],
        }
    }

    fn rect(&mut self, x: u32, y: u32, w: u32, h: u32, c: [u8; 3], a: f32) {
        let m = |v: u8| (f32::from(v) * a).round() as u8;
        let c = [m(c[0]), m(c[1]), m(c[2]), (a * 255.0).round() as u8];
        for row in y..(y + h).min(self.h) {
            for col in x..(x + w).min(self.w) {
                let i = ((row * self.w + col) * 4) as usize;
                if let Some(p) = self.px.get_mut(i..i + 4) {
                    p.copy_from_slice(&c);
                }
            }
        }
    }

    fn done(self) -> Image {
        Image {
            w: self.w,
            h: self.h,
            rgba: Arc::new(self.px),
        }
    }
}

/// Lays out text as pixels, with the fonts of the window.
pub struct Pen {
    ctx: egui::Context,
}

impl Default for Pen {
    fn default() -> Self {
        let ctx = egui::Context::default();
        Pen { ctx }
    }
}

/// Text ready to be painted.
struct Words {
    galley: Arc<egui::Galley>,
    w: u32,
    h: u32,
}

impl Pen {
    /// Before a picture: the fonts are there after the first pass, and a pass makes room when
    /// many sizes were used.
    fn begin(&self) {
        let mut out = self.ctx.run_ui(egui::RawInput::default(), |_| {});
        // Read from the fonts directly, no texture is made.
        out.textures_delta.clear();
    }

    /// `digits`: all of the same width, so a clock does not wobble.
    fn words(&self, text: &str, size: f32, digits: bool) -> Words {
        let font = if digits {
            egui::FontId::monospace(size)
        } else {
            egui::FontId::proportional(size)
        };
        let galley = self
            .ctx
            .fonts_mut(|f| f.layout_no_wrap(text.to_string(), font, egui::Color32::WHITE));
        let s = galley.size();
        Words {
            w: s.x.ceil() as u32,
            h: s.y.ceil() as u32,
            galley,
        }
    }

    fn paint(&self, on: &mut Canvas, t: &Words, x: f32, y: f32, color: [u8; 3]) {
        let atlas = self.ctx.fonts(|f| f.image());
        let [aw, ah] = atlas.size;
        for row in &t.galley.rows {
            for q in row.visuals.mesh.vertices.chunks_exact(4) {
                let (a, b) = (q[0], q[3]);
                let left = (a.pos.x + row.pos.x + x).round() as i32;
                let top = (a.pos.y + row.pos.y + y).round() as i32;
                let (u0, v0) = (a.uv.x.round() as i32, a.uv.y.round() as i32);
                let (n, m) = (
                    (b.uv.x - a.uv.x).round() as i32,
                    (b.uv.y - a.uv.y).round() as i32,
                );
                for j in 0..m {
                    for i in 0..n {
                        let (u, v) = (u0 + i, v0 + j);
                        let (px, py) = (left + i, top + j);
                        let inside = u >= 0 && v >= 0 && (u as usize) < aw && (v as usize) < ah;
                        let on_it = px >= 0 && py >= 0 && px < on.w as i32 && py < on.h as i32;
                        if !inside || !on_it {
                            continue;
                        }
                        let Some(g) = atlas.pixels.get(v as usize * aw + u as usize) else {
                            continue;
                        };
                        let cover = u32::from(g.a());
                        let at = ((py * on.w as i32 + px) * 4) as usize;
                        let Some(p) = on.px.get_mut(at..at + 4) else {
                            continue;
                        };
                        for c in 0..3 {
                            p[c] = ((u32::from(color[c]) * cover + u32::from(p[c]) * (255 - cover))
                                / 255) as u8;
                        }
                        p[3] = (cover + u32::from(p[3]) * (255 - cover) / 255) as u8;
                    }
                }
            }
        }
    }

    /// A name with what the person does under it, for an output `h` pixels high.
    pub fn title(&self, t: &TitleCfg, look: &TitleLook, w: u32, h: u32) -> Image {
        self.begin();
        let k = h as f32 / 1080.0 * look.size.clamp(0.5, 2.0);
        let most = w as f32 * 0.86;
        let (mut a, mut b) = (58.0 * k, 36.0 * k);
        let pad = (30.0 * k).round();
        let bar = (12.0 * k).round().max(2.0);
        let (mut name, mut role) = (
            self.words(t.name.trim(), a, false),
            self.words(t.role.trim(), b, false),
        );
        let widest = name.w.max(role.w) as f32 + 2.0 * pad + bar;
        if widest > most {
            // A long one gets smaller rather than leaving the picture.
            let s = (most - 2.0 * pad - bar) / (widest - 2.0 * pad - bar);
            (a, b) = ((a * s).max(8.0), (b * s).max(8.0));
            name = self.words(t.name.trim(), a, false);
            role = self.words(t.role.trim(), b, false);
        }
        let two = !t.role.trim().is_empty();
        let gap = (4.0 * k).round();
        let inner = name.h as f32 + if two { role.h as f32 + gap } else { 0.0 };
        let cw = (name.w.max(if two { role.w } else { 0 }) as f32 + 2.0 * pad + bar) as u32;
        let ch = (inner + pad) as u32;
        let mut c = Canvas::new(cw, ch);
        c.rect(0, 0, cw, ch, [14, 16, 20], 0.88);
        c.rect(0, 0, bar as u32, ch, look.color, 1.0);
        let x = bar + pad;
        let y = pad / 2.0;
        self.paint(&mut c, &name, x, y, [255, 255, 255]);
        if two {
            let soft = |v: u8| ((u16::from(v) + 255 * 2) / 3) as u8;
            let color = look.color.map(soft);
            self.paint(&mut c, &role, x, y + name.h as f32 + gap, color);
        }
        c.done()
    }

    /// The clock or the countdown.
    pub fn clock(&self, text: &str, size: f32, h: u32) -> Image {
        self.begin();
        let k = h as f32 / 1080.0 * size.clamp(0.5, 4.0);
        let t = self.words(text, 46.0 * k, true);
        let (px, py) = ((18.0 * k).round(), (8.0 * k).round());
        let mut c = Canvas::new(t.w + 2 * px as u32, t.h + 2 * py as u32);
        let (cw, ch) = (c.w, c.h);
        c.rect(0, 0, cw, ch, [14, 16, 20], 0.72);
        self.paint(&mut c, &t, px, py, [255, 255, 255]);
        c.done()
    }
}

/// Puts pictures into the corners; a second one in the same corner goes beside the first.
pub struct Places {
    w: i32,
    h: i32,
    margin: i32,
    used: [i32; 4],
}

impl Places {
    pub fn new(w: u32, h: u32) -> Self {
        Places {
            w: w as i32,
            h: h as i32,
            margin: (h as f32 * 0.05).round() as i32,
            used: [0; 4],
        }
    }

    pub fn put(&mut self, corner: Corner, w: u32, h: u32) -> (i32, i32) {
        let (w, h) = (w as i32, h as i32);
        let n = corner as usize;
        let off = self.margin + self.used[n];
        self.used[n] += h + self.margin / 3;
        let x = match corner {
            Corner::TopLeft | Corner::BottomLeft => self.margin,
            Corner::TopRight | Corner::BottomRight => self.w - self.margin - w,
        };
        let y = match corner {
            Corner::TopLeft | Corner::TopRight => off,
            Corner::BottomLeft | Corner::BottomRight => self.h - off - h,
        };
        (x, y)
    }
}

/// A picture file as large as it fits into `w` x `h`; see-through parts stay so.
/// `fill`: on black, exactly `w` x `h`.
pub fn picture(bytes: &[u8], w: u32, h: u32, fill: bool) -> Result<Image, String> {
    let img = crate::deck::guarded(|| Some(crate::deck::read_rgba(bytes)))
        .unwrap_or_else(|| Err("This picture is damaged.".into()))?;
    let (iw, ih) = (img.width().max(1), img.height().max(1));
    let s = (w as f32 / iw as f32).min(h as f32 / ih as f32);
    let size = |v: u32, max: u32| ((v as f32 * s).round() as u32).clamp(1, max.max(1));
    let (sw, sh) = (size(iw, w), size(ih, h));
    let mut img = img;
    for p in img.pixels_mut() {
        let a = u16::from(p.0[3]);
        for v in p.0.iter_mut().take(3) {
            *v = (u16::from(*v) * a / 255) as u8;
        }
    }
    let small = image::imageops::resize(&img, sw, sh, image::imageops::FilterType::CatmullRom);
    let mut small = small.into_raw();
    // The filter may overshoot.
    for p in small.chunks_exact_mut(4) {
        for c in 0..3 {
            p[c] = p[c].min(p[3]);
        }
    }
    let small = Image {
        w: sw,
        h: sh,
        rgba: Arc::new(small),
    };
    if !fill {
        return Ok(small);
    }
    let mut out = (*Image::black(w, h).rgba).clone();
    let at = (((w - sw) / 2) as i32, ((h - sh) / 2) as i32);
    let o = Over {
        image: small,
        at,
        alpha: 1.0,
        reveal: 1.0,
    };
    lay_over(&mut out, w, h, &o, 1.0);
    Ok(Image {
        w,
        h,
        rgba: Arc::new(out),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn bright(i: &Image) -> usize {
        i.rgba
            .chunks_exact(4)
            .filter(|p| p[0] > 200 && p[1] > 200)
            .count()
    }

    #[test]
    fn a_title_has_its_words_and_fits() {
        let pen = Pen::default();
        let look = TitleLook::default();
        let t = |name: &str, role: &str| TitleCfg {
            name: name.into(),
            role: role.into(),
        };
        let one = pen.title(&t("Änne Groß", ""), &look, 1920, 1080);
        let two = pen.title(&t("Änne Groß", "Projektleitung"), &look, 1920, 1080);
        assert!(bright(&one) > 500, "letters: {}", bright(&one));
        assert!(two.h > one.h);
        let long = pen.title(&t(&"Lang ".repeat(60), "x"), &look, 1920, 1080);
        assert!(long.w <= 1920 * 9 / 10, "{}", long.w);
        if let Some(d) = std::env::var_os("LANTERN_SHOTS") {
            let mut px = (*two.rgba).clone();
            straight(&mut px);
            let img = image::RgbaImage::from_raw(two.w, two.h, px).unwrap();
            let _ = img.save(std::path::Path::new(&d).join("60-title.png"));
        }
    }

    #[test]
    fn laid_over_see_through_and_black() {
        let half = Over {
            image: Image {
                w: 1,
                h: 1,
                rgba: Arc::new(vec![128, 0, 0, 128]),
            },
            at: (1, 0),
            alpha: 1.0,
            reveal: 1.0,
        };
        let mut out = [0, 0, 200, 255].repeat(3);
        lay_over(&mut out, 3, 1, &half, 1.0);
        assert_eq!(out[0..4], [0, 0, 200, 255]);
        assert_eq!(out[4], 128);
        assert!((99..=101).contains(&out[6]), "{}", out[6]);
        // During a blackout it is dark but still covers what is below.
        let mut out = [0, 0, 0, 255].repeat(3);
        lay_over(&mut out, 3, 1, &half, 0.0);
        assert_eq!(out[4..8], [0, 0, 0, 255]);
        // Past the edges: only what is on the picture.
        for at in [(-5, 0), (9, 0), (0, -3), (0, 7)] {
            lay_over(&mut out, 3, 1, &Over { at, ..half.clone() }, 1.0);
        }
        // Alone: the colours come back.
        let mut alone = vec![0; 12];
        lay_over(&mut alone, 3, 1, &half, 1.0);
        straight(&mut alone);
        assert_eq!(alone[7], 128);
        assert!(alone[4] >= 254);
    }

    #[test]
    fn two_in_a_corner_do_not_cover_each_other() {
        let mut p = Places::new(1920, 1080);
        let a = p.put(Corner::TopRight, 200, 100);
        let b = p.put(Corner::TopRight, 300, 50);
        assert_eq!(a, (1920 - 54 - 200, 54));
        assert!(b.1 >= a.1 + 100);
        assert_eq!(p.put(Corner::BottomLeft, 10, 10), (54, 1080 - 54 - 10));
    }
}
