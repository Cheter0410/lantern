//! Slide pictures: a worker thread owns the PDF (or the picture) and renders pages on
//! request, fitted (letterboxed) into the size asked for.

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// RGBA pixels.
#[derive(Clone)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgba: Arc<Vec<u8>>,
}

impl Image {
    pub fn black(w: u32, h: u32) -> Self {
        let mut v = vec![0u8; (w * h * 4) as usize];
        for px in v.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Image {
            w,
            h,
            rgba: Arc::new(v),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// For the output, in its resolution.
    Full,
    /// Small picture for the slide list.
    Thumb,
}

/// A picture to draw: page and size.
type Job = (usize, u32, u32, Kind);

/// What the window wants and what the drawing thread did.
#[derive(Default)]
struct Board {
    /// Output pictures wanted, the most urgent first. Each `want` replaces the list.
    full: Vec<Job>,
    thumbs: VecDeque<Job>,
    /// Being drawn right now.
    busy: Option<Job>,
    done: Vec<Rendered>,
    closed: bool,
}

struct Shared {
    board: Mutex<Board>,
    changed: Condvar,
}

impl Shared {
    fn board(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Rendered {
    pub page: usize,
    pub kind: Kind,
    pub image: Image,
    /// The page could not be drawn: `image` is black.
    pub failed: bool,
}

/// The pages of a PDF, drawn by a thread of their own.
pub struct Deck {
    pub pages: usize,
    /// Page aspect ratio (width / height).
    pub aspect: f32,
    shared: Arc<Shared>,
}

impl Drop for Deck {
    fn drop(&mut self) {
        self.shared.board().closed = true;
        self.shared.changed.notify_all();
    }
}

/// Fit `pw` x `ph` into `w` x `h`: scale and offset.
pub fn fit(pw: f32, ph: f32, w: u32, h: u32) -> (f32, u32, u32) {
    let s = (w as f32 / pw).min(h as f32 / ph);
    let (rw, rh) = ((pw * s).round() as u32, (ph * s).round() as u32);
    (s, w.saturating_sub(rw) / 2, h.saturating_sub(rh) / 2)
}

fn render_page<'a>(
    pdf: &'a Pdf,
    cache: &RenderCache<'a>,
    page: usize,
    w: u32,
    h: u32,
) -> Option<Image> {
    let pages = pdf.pages();
    let p = pages.get(page)?;
    let (pw, ph) = p.render_dimensions();
    if !(pw.is_finite() && ph.is_finite() && pw >= 1.0 && ph >= 1.0) {
        return None;
    }
    let (s, ox, oy) = fit(pw, ph, w, h);
    let settings = PixmapSettings {
        x_scale: s,
        y_scale: s,
        bg_color: WHITE,
    };
    let pm = render(
        p,
        cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &settings,
    );
    let (sw, sh) = (u32::from(pm.width()), u32::from(pm.height()));
    let src = pm.data_as_u8_slice();
    let img = Image::black(w, h);
    let mut out = (*img.rgba).clone();
    for y in 0..sh.min(h.saturating_sub(oy)) {
        let cols = sw.min(w.saturating_sub(ox)) as usize;
        let s0 = (y * sw) as usize * 4;
        let d0 = (((y + oy) * w + ox) as usize) * 4;
        out[d0..d0 + cols * 4].copy_from_slice(&src[s0..s0 + cols * 4]);
    }
    Some(Image {
        w,
        h,
        rgba: Arc::new(out),
    })
}

/// Runs `f`; a panic in it (the PDF library on a damaged page) counts as no result.
pub fn guarded<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(None)
}

fn draw_pdf(shared: &Shared, pdf: &Pdf, wake: &dyn Fn()) {
    let mut cache = RenderCache::new();
    draw(shared, wake, |page, w, h| {
        let image = guarded(|| render_page(pdf, &cache, page, w, h));
        if image.is_none() {
            cache = RenderCache::new();
        }
        image
    });
}

/// The largest picture read, in pixels (a phone's panorama is 60 million).
const MAX_PIXELS: u64 = 120_000_000;

/// Read a picture, turned the way the camera was held, on black.
fn read_picture(bytes: &[u8]) -> Result<Image, String> {
    use image::ImageDecoder;
    let bad = |e: &dyn std::fmt::Display| format!("This picture can't be read ({e}).");
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| bad(&e))?
        .into_decoder()
        .map_err(|e| bad(&e))?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(format!("This picture is too large ({w} × {h})."));
    }
    let turn = decoder.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| bad(&e))?;
    if let Some(o) = turn {
        img.apply_orientation(o);
    }
    let mut img = img.into_rgba8();
    for px in img.pixels_mut() {
        let [r, g, b, a] = px.0;
        if a < 255 {
            let on_black = |v: u8| (u16::from(v) * u16::from(a) / 255) as u8;
            px.0 = [on_black(r), on_black(g), on_black(b), 255];
        }
    }
    Ok(Image {
        w: img.width(),
        h: img.height(),
        rgba: Arc::new(img.into_raw()),
    })
}

/// `img` fitted into `w` x `h` with bars, resampled smoothly.
fn scaled(img: &Image, w: u32, h: u32) -> Option<Image> {
    let (s, ox, oy) = fit(img.w as f32, img.h as f32, w, h);
    let size = |v: u32, max: u32| ((v as f32 * s).round() as u32).clamp(1, max.max(1));
    let (sw, sh) = (size(img.w, w), size(img.h, h));
    let src: image::ImageBuffer<image::Rgba<u8>, &[u8]> =
        image::ImageBuffer::from_raw(img.w, img.h, img.rgba.as_slice())?;
    let small = image::imageops::resize(&src, sw, sh, image::imageops::FilterType::CatmullRom);
    let mut out = (*Image::black(w, h).rgba).clone();
    let small = small.into_raw();
    let cols = sw.min(w.saturating_sub(ox)) as usize * 4;
    for y in 0..sh.min(h.saturating_sub(oy)) {
        let from = (y * sw) as usize * 4;
        let to = ((y + oy) * w + ox) as usize * 4;
        out.get_mut(to..to + cols)?
            .copy_from_slice(small.get(from..from + cols)?);
    }
    Some(Image {
        w,
        h,
        rgba: Arc::new(out),
    })
}

/// Draws what the board asks for until the deck is closed.
fn draw(
    shared: &Shared,
    wake: &dyn Fn(),
    mut page_image: impl FnMut(usize, u32, u32) -> Option<Image>,
) {
    loop {
        let job = {
            let mut b = shared.board();
            loop {
                if b.closed {
                    return;
                }
                // Output pictures first.
                let next = if b.full.is_empty() {
                    b.thumbs.pop_front()
                } else {
                    Some(b.full.remove(0))
                };
                if let Some(job) = next {
                    b.busy = Some(job);
                    break job;
                }
                b = shared.changed.wait(b).unwrap_or_else(|e| e.into_inner());
            }
        };
        let (page, w, h, kind) = job;
        let image = page_image(page, w, h);
        let failed = image.is_none();
        {
            let mut b = shared.board();
            b.busy = None;
            b.done.push(Rendered {
                page,
                kind,
                image: image.unwrap_or_else(|| Image::black(w, h)),
                failed,
            });
        }
        wake();
    }
}

impl Deck {
    /// Read the PDF (takes a moment: not on the window's thread). `wake` is called after each
    /// picture drawn.
    pub fn open(pdf_bytes: Vec<u8>, wake: impl Fn() + Send + 'static) -> Result<Self, String> {
        let opened = guarded(|| {
            Some(match Pdf::new(pdf_bytes) {
                Ok(pdf) => {
                    let size = pdf.pages().first().map(|p| p.render_dimensions());
                    Ok((pdf.pages().len(), size, pdf))
                }
                Err(e) => Err(format!("This PDF can't be read ({e:?}).")),
            })
        });
        let (pages, size, pdf) = opened.unwrap_or_else(|| Err("This PDF is damaged.".into()))?;
        if pages == 0 {
            return Err("The converted presentation has no pages.".into());
        }
        Self::start(pages, size, move |sh| draw_pdf(sh, &pdf, &wake))
    }

    /// One picture (PNG, JPEG …) as a deck of one page; what is see-through is black.
    pub fn open_picture(bytes: &[u8], wake: impl Fn() + Send + 'static) -> Result<Self, String> {
        let opened = guarded(|| Some(read_picture(bytes)));
        let img = opened.unwrap_or_else(|| Err("This picture is damaged.".into()))?;
        let size = Some((img.w as f32, img.h as f32));
        Self::start(1, size, move |sh| {
            draw(sh, &wake, |page, w, h| {
                (page == 0).then(|| scaled(&img, w, h)).flatten()
            });
        })
    }

    fn start(
        pages: usize,
        size: Option<(f32, f32)>,
        work: impl FnOnce(&Shared) + Send + 'static,
    ) -> Result<Self, String> {
        let aspect = size
            .map(|(w, h)| w / h)
            .filter(|a| a.is_finite() && *a > 0.01 && *a < 100.0)
            .unwrap_or(16.0 / 9.0);
        let shared = Arc::new(Shared {
            board: Mutex::default(),
            changed: Condvar::new(),
        });
        let sh = shared.clone();
        std::thread::Builder::new()
            .name("lantern-render".into())
            .spawn(move || work(&sh))
            .map_err(|e| e.to_string())?;
        Ok(Deck {
            pages,
            aspect,
            shared,
        })
    }

    /// The output pictures needed now, the most urgent first. What was asked for before and is
    /// not in the list is no longer needed.
    pub fn want(&self, jobs: &[(usize, u32, u32)]) {
        let mut b = self.shared.board();
        let mut list: Vec<Job> = Vec::new();
        for (p, w, h) in jobs {
            let j = (*p, (*w).max(16), (*h).max(16), Kind::Full);
            let there = b.busy == Some(j)
                || list.contains(&j)
                || b.done
                    .iter()
                    .any(|d| (d.page, d.image.w, d.image.h, d.kind) == j);
            if !there {
                list.push(j);
            }
        }
        let new = b.full != list;
        b.full = list;
        drop(b);
        if new {
            self.shared.changed.notify_all();
        }
    }

    /// A small picture for the list, when there is time.
    pub fn thumb(&self, page: usize, w: u32, h: u32) {
        let job = (page, w.max(16), h.max(16), Kind::Thumb);
        self.shared.board().thumbs.push_back(job);
        self.shared.changed.notify_all();
    }

    pub fn poll(&self) -> Vec<Rendered> {
        std::mem::take(&mut self.shared.board().done)
    }
}

/// `img` fitted into another size, with bars (until the slide is drawn in that size).
pub fn refit(img: &Image, w: u32, h: u32) -> Image {
    if (img.w, img.h) == (w, h) || img.w == 0 || img.h == 0 {
        return img.clone();
    }
    let (s, ox, oy) = fit(img.w as f32, img.h as f32, w, h);
    let mut out = (*Image::black(w, h).rgba).clone();
    for y in oy..h.saturating_sub(oy) {
        let sy = (((y - oy) as f32 / s) as u32).min(img.h - 1);
        for x in ox..w.saturating_sub(ox) {
            let sx = (((x - ox) as f32 / s) as u32).min(img.w - 1);
            let from = ((sy * img.w + sx) * 4) as usize;
            let to = ((y * w + x) * 4) as usize;
            if let (Some(a), Some(b)) = (out.get_mut(to..to + 4), img.rgba.get(from..from + 4)) {
                a.copy_from_slice(b);
            }
        }
    }
    Image {
        w,
        h,
        rgba: Arc::new(out),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn fits_with_bars() {
        // 4:3 into 16:9: bars left and right.
        let (s, ox, oy) = fit(400.0, 300.0, 1920, 1080);
        assert!((s - 3.6).abs() < 1e-4);
        assert_eq!((ox, oy), (240, 0));
    }

    #[test]
    fn renders_a_page_with_bars() {
        let pdf = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/demo.pdf");
        let Ok(bytes) = std::fs::read(pdf) else {
            return;
        };
        let deck = Deck::open(bytes, || {}).unwrap();
        assert_eq!(deck.pages, 3);
        deck.want(&[(1, 400, 400)]);
        let r = loop {
            if let Some(r) = deck.poll().pop() {
                break r;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!((r.image.w, r.image.h, r.page), (400, 400, 1));
        // Top row is a black bar, the middle is the slide.
        assert_eq!(&r.image.rgba[0..4], &[0, 0, 0, 255]);
        let mid = ((200 * 400 + 200) * 4) as usize;
        assert_ne!(&r.image.rgba[mid..mid + 4], &[0, 0, 0, 255]);
    }

    #[test]
    fn a_picture_is_a_deck_of_one_page() {
        // Red on the left, see-through on the right, 4:2.
        let img = image::RgbaImage::from_fn(400, 200, |x, _| {
            image::Rgba(if x < 200 {
                [255, 0, 0, 255]
            } else {
                [255; 4].map(|_| 0)
            })
        });
        for f in [image::ImageFormat::Png, image::ImageFormat::WebP] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            img.write_to(&mut bytes, f).unwrap();
            let bytes = bytes.into_inner();
            let deck = Deck::open_picture(&bytes, || {}).unwrap();
            assert_eq!((deck.pages, deck.aspect), (1, 2.0));
            deck.want(&[(0, 160, 160)]);
            let r = next(&deck).remove(0);
            let at = |x: usize, y: usize| &r.image.rgba[(y * 160 + x) * 4..][..4];
            assert!(!r.failed);
            assert_eq!(at(40, 80), [255, 0, 0, 255]);
            assert_eq!(at(120, 80), [0, 0, 0, 255], "see-through is black");
            assert_eq!(at(40, 10), [0, 0, 0, 255], "bar");
            assert!(Deck::open_picture(&bytes[..bytes.len() / 2], || {}).is_err());
        }
        assert!(Deck::open_picture(b"no picture", || {}).is_err());
    }

    /// The pictures drawn since the last call, at least one.
    fn next(deck: &Deck) -> Vec<Rendered> {
        let t0 = std::time::Instant::now();
        loop {
            let v = deck.poll();
            if !v.is_empty() {
                return v;
            }
            assert!(t0.elapsed().as_secs() < 20, "no picture");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The slide just jumped to is drawn before those that may come later, whatever was asked
    /// for before; nothing is drawn twice.
    #[test]
    fn the_first_picture_wanted_comes_first() {
        let bytes = crate::app::test_pdf(9);
        let deck = Deck::open(bytes, || {}).unwrap();
        deck.want(&[(0, 640, 360), (1, 640, 360), (2, 640, 360), (3, 640, 360)]);
        // Before those are done: somewhere else.
        for _ in 0..50 {
            deck.want(&[(7, 640, 360), (8, 640, 360)]);
        }
        let mut pages = Vec::new();
        while !pages.contains(&8) {
            pages.extend(next(&deck).iter().map(|r| r.page));
        }
        let at = pages.iter().position(|p| *p == 7).unwrap();
        assert!(
            at <= 1,
            "at most the one being drawn came before: {pages:?}"
        );
        assert!(pages.len() <= 3, "{pages:?}");
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(deck.poll().is_empty(), "nothing twice");
    }

    #[test]
    fn a_page_that_cannot_be_drawn_is_black_and_the_others_still_come() {
        let deck = Deck::open(crate::app::test_pdf(2), || {}).unwrap();
        deck.want(&[(5, 64, 36), (1, 64, 36)]);
        let mut r = next(&deck);
        while r.len() < 2 {
            r.extend(next(&deck));
        }
        assert!(r[0].failed && r[0].page == 5 && r[0].image.rgba[0] == 0);
        assert!(!r[1].failed && r[1].page == 1);
        assert_eq!(guarded(|| -> Option<u8> { panic!("damaged page") }), None);
    }

    #[test]
    fn damaged_pdfs_are_refused_or_drawn_as_far_as_they_go() {
        let good = crate::app::test_pdf(3);
        let mut n = 7usize;
        for round in 0..60 {
            let mut bytes = good.clone();
            for _ in 0..1 + round % 4 {
                n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345) % (1 << 31);
                let at = n % bytes.len();
                match round % 3 {
                    0 => bytes.truncate(at.max(9)),
                    1 => bytes[at] = b"<>/09[] x"[n % 9],
                    _ => {
                        bytes.drain(at..(at + 40).min(good.len()).min(bytes.len()));
                    }
                }
            }
            if let Ok(d) = Deck::open(bytes, || {}) {
                d.want(&[(0, 64, 36), (d.pages - 1, 64, 36)]);
                let _ = next(&d);
            }
        }
        assert!(Deck::open(Vec::new(), || {}).is_err());
        assert!(Deck::open(b"not a pdf".to_vec(), || {}).is_err());
    }

    #[test]
    fn fits_a_held_picture_into_another_size() {
        let i = Image {
            w: 2,
            h: 2,
            rgba: Arc::new(vec![200; 16]),
        };
        let o = refit(&i, 8, 4);
        assert_eq!((o.w, o.h), (8, 4));
        assert_eq!(o.rgba[0], 0, "bar on the left");
        assert_eq!(o.rgba[(4 + 8) * 4], 200);
        assert_eq!(o.rgba[7 * 4], 0, "bar on the right");
    }
}
