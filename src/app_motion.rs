//! What moves in the window: which pictures of shapes are needed for the next GO, putting a
//! motion together when a slide or a build comes, and drawing it on the displays.

use super::*;
use crate::layers::{BuildPlan, MorphPlan, ShapePlan, Side};
use crate::motion::{Fx, Kind as Moves, Motion, Pic, Spot, Src, Way, FULL};

/// A shape cut out of its slide.
pub(super) struct Shape {
    pub image: Image,
    pub tex: TextureHandle,
    /// Its box in parts of the output.
    pub rect: [f32; 4],
}

/// A motion with its pictures on the graphics card.
#[derive(Clone)]
pub(super) struct Moving {
    pub motion: Arc<Motion>,
    /// One for each of `motion.pics`.
    tex: Vec<TextureHandle>,
}

impl Moving {
    /// It has a slide of its own below what moves, and does not need the picture before.
    pub fn on_base(&self) -> bool {
        matches!(self.motion.kind, Moves::Build { base: Some(_), .. })
    }
}

/// More pixels than this in the shapes of one motion: a fade (it would fill the memory).
const MAX_PIXELS: u64 = 64_000_000;

/// The pages a motion needs.
#[derive(Default)]
pub(super) struct Ahead {
    /// Whole slides.
    pub pages: Vec<usize>,
    pub shapes: Vec<usize>,
}

/// The motion planned for a cue.
#[derive(Clone, Copy)]
enum Plan<'a> {
    Build(&'a BuildPlan),
    Morph(&'a MorphPlan),
}

impl App {
    /// The motion planned from what is on the outputs before a cue to the cue.
    fn plan_for(&self, (slide, step): (usize, usize)) -> Option<Plan<'_>> {
        let s = self.slides.get(slide)?;
        if step > 0 {
            return s.builds.get(step - 1)?.plan.as_ref().map(Plan::Build);
        }
        self.transition_of(slide).is_morph().then_some(())?;
        s.morph.as_ref().map(Plan::Morph)
    }

    fn ahead(&self, cue: Option<(usize, usize)>) -> Ahead {
        let mut a = Ahead::default();
        let from = cue.map_or(0, |(s, _)| self.extra_of(s));
        let at = |p: usize| from + p;
        match cue.and_then(|c| self.plan_for(c)) {
            Some(Plan::Build(b)) => {
                a.pages.extend(b.base.map(at));
                a.shapes.extend(b.movers.iter().map(|m| at(m.pic)));
            }
            Some(Plan::Morph(m)) => {
                a.pages.push(at(m.from));
                if m.to != m.from {
                    a.pages.push(at(m.to));
                }
                for s in &m.shapes {
                    match s {
                        ShapePlan::Both { old, new, .. } => {
                            a.shapes.extend([at(old.page), at(new.page)]);
                        }
                        ShapePlan::Goes(s) | ShapePlan::Comes(s) => a.shapes.push(at(s.page)),
                    }
                }
            }
            None => {}
        }
        a
    }

    /// What the step needs that the show is at, until it is on the outputs.
    pub(super) fn motion_pending(&self) -> Ahead {
        if self.live_page() == self.on_air.page_now() {
            return Ahead::default();
        }
        self.ahead(self.player.current.map(|c| (c, self.player.step)))
    }

    /// The plan of the step shown when something in it moves without end, and its slide.
    pub(super) fn endless_now(&self) -> Option<(&BuildPlan, usize)> {
        let (slide, step) = (self.player.current?, self.player.step);
        if step == 0 || self.live_page() != self.on_air.page_now() {
            return None;
        }
        match self.plan_for((slide, step))? {
            Plan::Build(b) if b.endless() => Some((b, slide)),
            _ => None,
        }
    }

    /// What it needs, until it moves.
    pub(super) fn endless_pending(&self) -> Ahead {
        if self.on_air.motion.is_some() || self.endless_now().is_none() {
            return Ahead::default();
        }
        self.ahead(self.player.current.map(|c| (c, self.player.step)))
    }

    /// What the next GO needs, and the one after it.
    pub(super) fn motions_ahead(&self) -> (Ahead, Ahead) {
        let next = self.coming_cue();
        let later = next.and_then(|(s, k)| {
            if k < self.steps_of(s) {
                Some((s, k + 1))
            } else {
                self.after(s).map(|n| (n, 0))
            }
        });
        (self.ahead(next), self.ahead(later))
    }

    /// The motion with which the page comes that the show is at. None: a fade, also when the
    /// pictures for it are not drawn yet (GO never waits for them).
    pub(super) fn motion_now(&self, page: Option<usize>) -> Option<Moving> {
        let page = page?;
        if self.on_air.page_now() == Some(page) || !self.fulls.contains_key(&page) {
            return None;
        }
        let p = &self.player;
        let cue = (p.current?, p.step);
        // Only from the step before, and only when that is what the outputs show.
        let before = match cue {
            (s, 0) => s.checked_sub(1).map(|b| (b, self.steps_of(b))),
            (s, k) => Some((s, k - 1)),
        };
        let follows = p.previous.map(|b| (b, p.prev_step)) == before
            && self.cue_page(before) == self.on_air.page_now()
            && before.is_some();
        if follows {
            let (area, len) = (self.slide_area(cue.0), p.fade);
            let extra = self.extra_of(cue.0);
            match self.plan_for(cue) {
                Some(Plan::Build(b)) => {
                    let zero = if self.on_air.waiting {
                        Instant::now()
                    } else {
                        p.since
                    };
                    return self.build_motion(b, area, extra, zero);
                }
                Some(Plan::Morph(m)) => {
                    if let Some(m) = self.morph_motion(m, area, len, extra) {
                        return Some(m);
                    }
                }
                None => {}
            }
        }
        let fx = p.fx.filter(|f| *f != Fx::Morph && p.fade > 0.0)?;
        Some(Moving {
            motion: Arc::new(Motion {
                kind: Moves::Slide(fx),
                pics: Vec::new(),
                len: p.fade,
                area: FULL,
                endless: false,
            }),
            tex: Vec::new(),
        })
    }

    /// Where the slide is on the output, in parts of it (bars beside it).
    pub(super) fn slide_area(&self, slide: usize) -> [f32; 4] {
        let (w, h) = self.output_size();
        let aspect = self.aspect_of(slide);
        let (_, ox, oy) = deck::fit(aspect * 1000.0, 1000.0, w, h);
        let (x, y) = (ox as f32 / w as f32, oy as f32 / h as f32);
        [x, y, 1.0 - x, 1.0 - y]
    }

    /// `zero`: when the click came.
    pub(super) fn build_motion(
        &self,
        b: &BuildPlan,
        area: [f32; 4],
        extra: usize,
        zero: Instant,
    ) -> Option<Moving> {
        let mut c = Collect::new(self, extra);
        let base = match b.base {
            Some(p) => Some(c.slide(p)?),
            None => None,
        };
        let mut movers = b.movers.clone();
        for m in &mut movers {
            m.pic = c.shape(m.pic)?.0;
            // What moves since an earlier step goes on where it is.
            for a in m.acts.iter_mut().filter(|a| a.from > 0) {
                a.start -= self.on_air.runs(a.from, zero);
            }
        }
        let mut m = c.moving(Moves::Build { base, movers }, b.len, area)?;
        if b.endless() {
            Arc::make_mut(&mut m.motion).endless = true;
        }
        Some(m)
    }

    fn morph_motion(
        &self,
        m: &MorphPlan,
        area: [f32; 4],
        len: f32,
        extra: usize,
    ) -> Option<Moving> {
        let mut c = Collect::new(self, extra);
        let from = c.slide(m.from)?;
        let to = if m.to == m.from { from } else { c.slide(m.to)? };
        let mut ways = Vec::new();
        for s in &m.shapes {
            match s {
                ShapePlan::Goes(s) => ways.push(stays(&mut c, s, area, [1.0, -1.0])?),
                ShapePlan::Comes(s) => ways.push(stays(&mut c, s, area, [-1.0, 1.0])?),
                ShapePlan::Both { old, new, same } => {
                    let (a, ra) = c.shape(old.page)?;
                    let (b, rb) = c.shape(new.page)?;
                    // Without a place in the file (it comes from the layout): the picture's box.
                    let (fa, fb) = match (old.frame, new.frame) {
                        (Some(x), Some(y)) => (on_output(x, area), on_output(y, area)),
                        _ => (ra, rb),
                    };
                    let ends = [(fa, old.turn), (fb, new.turn)];
                    let old_way = |alpha| way(a, ra, moved(fa, old.shift, area), ends, alpha);
                    let new_way = |alpha| way(b, rb, moved(fb, new.shift, area), ends, alpha);
                    if !same {
                        ways.extend([old_way([2.0, 0.0]), new_way([0.0, 2.0])]);
                    } else if old.cut_off || new.cut_off {
                        // Zoomed past the slide: the whole one moves, the sharp part comes over
                        // it (or goes from it).
                        if new.cut_off {
                            ways.extend([old_way([1.0, 1.0]), new_way([0.0, 1.0])]);
                        } else {
                            ways.extend([new_way([1.0, 1.0]), old_way([1.0, 0.0])]);
                        }
                    } else {
                        // The larger picture has more detail.
                        let size = |r: [f32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
                        ways.push(if size(ra) > size(rb) {
                            old_way([1.0, 1.0])
                        } else {
                            new_way([1.0, 1.0])
                        });
                    }
                }
            }
        }
        c.moving(Moves::Morph { from, to, ways }, len.max(0.05), area)
    }
}

/// A box on the slide as one on the output.
fn on_output(r: [f32; 4], area: [f32; 4]) -> [f32; 4] {
    let (w, h) = (area[2] - area[0], area[3] - area[1]);
    [
        area[0] + r[0] * w,
        area[1] + r[1] * h,
        area[0] + r[2] * w,
        area[1] + r[3] * h,
    ]
}

/// Where the shape's page has it: `shift` (parts of the slide) back from its place.
fn moved(r: [f32; 4], shift: [f32; 2], area: [f32; 4]) -> [f32; 4] {
    let x = shift[0] * (area[2] - area[0]);
    let y = shift[1] * (area[3] - area[1]);
    [r[0] - x, r[1] - y, r[2] - x, r[3] - y]
}

/// A picture that takes part: its box `pic`, the shape's box `page` on its page, and where the
/// shape begins and ends. (The picture reaches past the shape: shadow, outline.)
fn way(
    n: usize,
    pic: [f32; 4],
    page: [f32; 4],
    ends: [([f32; 4], f32); 2],
    alpha: [f32; 2],
) -> Way {
    let spot = |(to, turn): ([f32; 4], f32)| {
        let one = |v: f32, axis: usize| {
            let (a, b) = (page[axis], page[axis + 2]);
            let (c, d) = (to[axis], to[axis + 2]);
            // A line has no height.
            let scale = if (b - a).abs() > 1e-5 {
                (d - c) / (b - a)
            } else {
                1.0
            };
            c + (v - a) * scale
        };
        Spot {
            rect: [
                one(pic[0], 0),
                one(pic[1], 1),
                one(pic[2], 0),
                one(pic[3], 1),
            ],
            turn,
            about: [(to[0] + to[2]) / 2.0, (to[1] + to[3]) / 2.0],
        }
    };
    Way {
        pic: n,
        from: spot(ends[0]),
        to: spot(ends[1]),
        alpha,
    }
}

/// A shape on only one of the slides.
fn stays(c: &mut Collect, s: &Side, area: [f32; 4], alpha: [f32; 2]) -> Option<Way> {
    let (n, r) = c.shape(s.page)?;
    let to = s.frame.map_or(r, |f| on_output(f, area));
    let page = if s.frame.is_some() {
        moved(to, s.shift, area)
    } else {
        r
    };
    Some(way(n, r, page, [(to, 0.0), (to, 0.0)], alpha))
}

/// The pictures of a motion while it is put together.
struct Collect<'a> {
    app: &'a App,
    /// Where its pages begin.
    extra: usize,
    pics: Vec<Pic>,
    tex: Vec<TextureHandle>,
    pixels: u64,
}

impl<'a> Collect<'a> {
    fn new(app: &'a App, extra: usize) -> Self {
        Collect {
            app,
            extra,
            pics: Vec::new(),
            tex: Vec::new(),
            pixels: 0,
        }
    }

    fn add(&mut self, image: &Image, tex: &TextureHandle, rect: [f32; 4]) -> usize {
        self.pixels += u64::from(image.w) * u64::from(image.h);
        self.pics.push(Pic {
            image: image.clone(),
            rect,
        });
        self.tex.push(tex.clone());
        self.pics.len() - 1
    }

    /// A whole slide.
    fn slide(&mut self, page: usize) -> Option<usize> {
        let f = self.app.fulls.get(&(self.extra + page))?;
        Some(self.add(&f.image, &f.tex, FULL))
    }

    /// A shape, and the box of its picture.
    fn shape(&mut self, page: usize) -> Option<(usize, [f32; 4])> {
        let s = self.app.shapes.get(&(self.extra + page))?;
        let s = s.as_ref()?;
        Some((self.add(&s.image, &s.tex, s.rect), s.rect))
    }

    fn moving(self, kind: Moves, len: f32, area: [f32; 4]) -> Option<Moving> {
        (self.pixels <= MAX_PIXELS).then(|| Moving {
            motion: Arc::new(Motion {
                kind,
                pics: self.pics,
                len,
                area,
                endless: false,
            }),
            tex: self.tex,
        })
    }
}

/// [`paint_output`], or the motion that is running.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_on_air(
    p: &egui::Painter,
    rect: Rect,
    moving: Option<&Moving>,
    prev: Option<&TextureHandle>,
    cur: Option<&TextureHandle>,
    mix: f32,
    black: f32,
    prev_video: Option<&video::Overlay>,
    cur_video: Option<&video::Overlay>,
) {
    let (Some(m), Some(shown)) = (moving.filter(|m| mix < 1.0 || m.motion.endless), cur) else {
        paint_output(
            p,
            rect,
            prev,
            cur,
            mix.min(1.0),
            black,
            prev_video,
            cur_video,
        );
        return;
    };
    p.rect_filled(rect, 0.0, Color32::BLACK);
    let [w, h] = shown.size();
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let (s, ox, oy) = deck::fit(
        w,
        h,
        rect.width().round() as u32,
        rect.height().round() as u32,
    );
    let r = Rect::from_min_size(
        rect.min + Vec2::new(ox as f32, oy as f32),
        Vec2::new(w * s, h * s),
    );
    let place = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    let area = m.motion.area;
    let clip = Rect::from_min_max(place(area[0], area[1]), place(area[2], area[3]));
    let painter = p.with_clip_rect(p.clip_rect().intersect(clip));
    let part = |v: Option<&video::Overlay>| {
        v.map(|v| {
            let (w, h) = (v.of.0.max(1) as f32, v.of.1.max(1) as f32);
            let (x, y) = (v.at.0 as f32, v.at.1 as f32);
            let (vw, vh) = (v.size.0 as f32, v.size.1 as f32);
            [x / w, y / h, (x + vw) / w, (y + vh) / h]
        })
    };
    let parts = m
        .motion
        .frame_with(mix, w / h, part(prev_video), part(cur_video));
    for q in parts {
        let tex = match q.src {
            Src::Prev => prev.map(|t| t.id()),
            Src::Cur => Some(shown.id()),
            Src::Pic(i) => m.tex.get(i).map(|t| t.id()),
            Src::PrevVideo => prev_video.map(|v| v.tex.id()),
            Src::CurVideo => cur_video.map(|v| v.tex.id()),
        };
        let Some(tex) = tex else { continue };
        let mut mesh = egui::Mesh::with_texture(tex);
        for c in &q.corners {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: place(c.p[0], c.p[1]),
                uv: pos2(c.uv[0], c.uv[1]),
                color: Color32::from_white_alpha((c.a.clamp(0.0, 1.0) * 255.0).round() as u8),
            });
        }
        mesh.indices.extend(q.tris.iter().flatten());
        painter.add(egui::Shape::mesh(mesh));
    }
    if black > 0.0 {
        p.rect_filled(
            rect,
            0.0,
            Color32::from_black_alpha((black.clamp(0.0, 1.0) * 255.0).round() as u8),
        );
    }
}
