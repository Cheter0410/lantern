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
}

impl OnAir {
    /// 0 = transition starts, 1 = done.
    pub fn mix(&self) -> f32 {
        match self.since {
            Some(t) if self.fade > 0.0 => (t.elapsed().as_secs_f32() / self.fade).clamp(0.0, 1.0),
            _ => 1.0,
        }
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
    pub(super) fn update_on_air(&mut self) {
        let page = self.live_page();
        let size = self.output_size();
        let motion = self.motion_now(page);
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
                }
                a.waiting = false;
            }
            Some(n) => match self.fulls.get(&n) {
                Some(f) if a.page == Some(n) => {
                    // The same slide, drawn again (another size, the file changed).
                    if a.cur.as_ref().is_none_or(|c| c.id != f.id) {
                        a.cur = Some(f.clone());
                    }
                    a.waiting = false;
                }
                Some(f) => {
                    a.prev = a.cur.take();
                    a.cur = Some(f.clone());
                    a.page = Some(n);
                    // It had to wait: the transition begins now.
                    a.since = Some(if a.waiting { Instant::now() } else { p.since });
                    a.fade = motion.as_ref().map_or(p.fade, |m| m.motion.len);
                    a.motion = motion;
                    a.waiting = false;
                }
                None => a.waiting = true,
            },
        }
        if a.mix() >= 1.0 {
            a.prev = None;
            a.motion = None;
        }
        // The output has another size: NDI needs the picture in it right away.
        for f in [&mut a.cur, &mut a.prev].into_iter().flatten() {
            if (f.image.w, f.image.h) != size {
                f.image = deck::refit(&f.image, size.0, size.1);
            }
        }
    }
}
