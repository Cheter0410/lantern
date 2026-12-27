//! What is really on the outputs. The show jumps at once; the picture follows when it is drawn:
//! until then the slide before stays, so the outputs never go through black.

use super::*;

/// A slide drawn for the output.
#[derive(Clone)]
pub(super) struct Full {
    /// Another number for each picture made (the web page asks for it by this).
    pub id: u64,
    pub image: Image,
    pub tex: TextureHandle,
}

#[derive(Default)]
pub(super) struct OnAir {
    /// The page shown (none: black).
    page: Option<usize>,
    pub cur: Option<Full>,
    pub prev: Option<Full>,
    /// The transition to `cur`.
    pub since: Option<Instant>,
    pub fade: f32,
    /// How `cur` comes (none: a fade).
    pub motion: Option<Moving>,
    /// The show is further on than the picture.
    pub waiting: bool,
    /// When the steps of the slide shown began: what moves without end keeps its beat.
    began: Vec<(usize, Instant)>,
}

impl OnAir {
    /// 0 = transition starts, 1 = done.
    pub fn mix(&self) -> f32 {
        match self.since {
            Some(t) if self.fade > 0.0 => (t.elapsed().as_secs_f32() / self.fade).clamp(0.0, 1.0),
            _ => 1.0,
        }
    }

    /// Like `mix`, but it goes on past 1 while something moves without end.
    pub fn time(&self) -> f32 {
        match self.since {
            Some(t) if self.endless() && self.fade > 0.0 => t.elapsed().as_secs_f32() / self.fade,
            _ => self.mix(),
        }
    }

    /// Something moves without end.
    pub fn endless(&self) -> bool {
        self.motion.as_ref().is_some_and(|m| m.motion.endless)
    }

    /// Seconds from the beginning of a step to `now`.
    pub fn runs(&self, step: usize, now: Instant) -> f32 {
        let at = self.began.iter().find(|(s, _)| *s == step);
        at.map_or(0.0, |(_, t)| {
            now.saturating_duration_since(*t).as_secs_f32()
        })
    }

    pub fn page_now(&self) -> Option<usize> {
        self.page
    }

    /// The page shown has another number now, its picture comes again.
    pub fn same_as(&mut self, page: Option<usize>) {
        self.page = page;
    }

    pub fn moving(&self) -> bool {
        self.waiting || self.mix() < 1.0
    }
}

impl App {
    /// Every frame, after the pictures came in.
    pub(super) fn update_on_air(&mut self, ctx: &egui::Context) {
        let page = self.live_page();
        let size = self.output_size();
        let motion = self.motion_now(page);
        // What moves without end stops where it is while the next picture comes over it.
        let goes = page != self.on_air.page && page.is_none_or(|p| self.fulls.contains_key(&p));
        if goes && self.on_air.endless() && !motion.as_ref().is_some_and(Moving::on_base) {
            self.on_air.cur = self.still(ctx).or(self.on_air.cur.take());
        }
        let step = self.player.step;
        let same_slide = self.player.previous == self.player.current;
        let p = &self.player;
        let a = &mut self.on_air;
        match page {
            None => {
                if a.page.is_some() || a.cur.is_some() {
                    a.prev = a.cur.take();
                    a.page = None;
                    a.since = Some(p.since);
                    a.fade = p.fade;
                    a.motion = None;
                    a.began.clear();
                }
                a.waiting = false;
            }
            Some(n) => match self.fulls.get(&n) {
                Some(f) if a.page == Some(n) => {
                    // The same slide, drawn again (another size, the file changed).
                    if a.cur.as_ref().is_none_or(|c| c.id != f.id) {
                        a.cur = Some(f.clone());
                        // Its shapes are drawn again too: it goes on with those.
                        if a.mix() >= 1.0 {
                            a.motion = None;
                        }
                    }
                    a.waiting = false;
                }
                Some(f) => {
                    a.prev = a.cur.take();
                    a.cur = Some(f.clone());
                    a.page = Some(n);
                    // It had to wait: the transition begins now.
                    let since = if a.waiting { Instant::now() } else { p.since };
                    a.since = Some(since);
                    // Steps back: those still there keep their beat.
                    a.began.retain(|(s, _)| same_slide && *s <= step);
                    if motion.is_some() {
                        a.began.retain(|(s, _)| *s != step);
                        a.began.push((step, since));
                    }
                    a.fade = motion.as_ref().map_or(p.fade, |m| m.motion.len);
                    a.motion = motion;
                    a.waiting = false;
                }
                None => a.waiting = true,
            },
        }
        if a.mix() >= 1.0 {
            a.prev = None;
            if !a.endless() {
                a.motion = None;
            }
        }
        if a.motion.is_none() && a.mix() >= 1.0 && !a.waiting && page.is_some() {
            self.keep_moving();
        }
        let a = &mut self.on_air;
        // The output has another size: NDI needs the picture in it right away.
        for f in [&mut a.cur, &mut a.prev].into_iter().flatten() {
            if (f.image.w, f.image.h) != size {
                f.image = deck::refit(&f.image, size.0, size.1);
            }
        }
    }

    /// The step on the outputs has something that moves without end: begin it (it came with a
    /// fade, or by a jump) once its pictures are there.
    fn keep_moving(&mut self) {
        let Some((plan, slide)) = self.endless_now() else {
            return;
        };
        let (len, step) = (plan.len, self.player.step);
        let now = Instant::now();
        // All else of the step is over.
        let over = Duration::from_secs_f32(len.max(0.05));
        let Some(over) = now.checked_sub(over) else {
            return;
        };
        let known = self.on_air.began.iter().find(|(s, _)| *s == step);
        let zero = known.map_or(over, |(_, t)| (*t).min(over));
        let moving = self.build_motion(plan, self.slide_area(slide), self.extra_of(slide), zero);
        let Some(m) = moving else { return };
        let a = &mut self.on_air;
        a.began.retain(|(s, _)| *s != step);
        for s in 1..=step {
            if !a.began.iter().any(|(b, _)| *b == s) {
                a.began.push((s, zero));
            }
        }
        a.fade = m.motion.len;
        a.since = Some(zero);
        a.motion = Some(m);
    }

    /// The picture on the outputs as it is at this moment (without the videos).
    fn still(&mut self, ctx: &egui::Context) -> Option<Full> {
        let (w, h) = self.output_size();
        let a = &self.on_air;
        let m = &a.motion.as_ref()?.motion;
        let mut rgba = Vec::new();
        crate::motion::draw(
            &m.frame(a.time(), w as f32 / h.max(1) as f32),
            m.area,
            |s| match s {
                crate::motion::Src::Prev => a.prev.as_ref().map(|f| &f.image),
                crate::motion::Src::Cur => a.cur.as_ref().map(|f| &f.image),
                crate::motion::Src::Pic(i) => m.pics.get(i).map(|p| &p.image),
                _ => None,
            },
            0.0,
            w,
            h,
            &mut rgba,
        );
        let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
        let tex = ctx.load_texture("still", ci, egui::TextureOptions::LINEAR);
        self.next_pic += 1;
        Some(Full {
            id: self.next_pic,
            image: Image {
                w,
                h,
                rgba: Arc::new(rgba),
            },
            tex,
        })
    }
}
