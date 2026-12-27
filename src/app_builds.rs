//! Build steps in the window: which page of the PDF a slide shows at a step,
//! what GO brings next (the next build or the next slide), and going
//! through the steps.

use super::*;

impl App {
    /// Build steps of a slide (0: none).
    pub(super) fn steps_of(&self, slide: usize) -> usize {
        self.slides.get(slide).map_or(0, |s| s.builds.len())
    }

    /// Steps at the beginning that run by themselves (0 or 1).
    pub(super) fn auto_steps(&self, slide: usize) -> usize {
        let first = self.slides.get(slide).and_then(|s| s.builds.first());
        usize::from(first.is_some_and(|b| b.auto))
    }

    /// Steps of a slide that come with GO.
    pub(super) fn clicks_of(&self, slide: usize) -> usize {
        self.steps_of(slide) - self.auto_steps(slide)
    }

    /// The step the show is at, counted in GOs.
    pub(super) fn click_now(&self) -> usize {
        let auto = self.player.current.map_or(0, |c| self.auto_steps(c));
        self.player.step.saturating_sub(auto)
    }

    /// The slide is there and what runs by itself has not begun.
    fn auto_waits(&self) -> Option<usize> {
        let c = self.player.current?;
        (self.player.step < self.auto_steps(c)).then_some(c)
    }

    /// What comes next: by itself, or with GO.
    pub(super) fn coming_cue(&self) -> Option<(usize, usize)> {
        match self.auto_waits() {
            Some(c) => Some((c, 1)),
            None => self.next_cue(),
        }
    }

    /// Every frame: the animations that begin by themselves, once the slide is on the outputs.
    pub(super) fn update_auto_builds(&mut self, ctx: &egui::Context) {
        let Some(c) = self.auto_waits() else {
            return;
        };
        ctx.request_repaint();
        if self.live_page() != self.on_air.page_now() || self.on_air.moving() {
            self.auto_since = None;
            return;
        }
        let since = *self.auto_since.get_or_insert_with(Instant::now);
        let ready = self.fulls.contains_key(&self.page_at(c, 1)) && {
            let (next, _) = self.motions_ahead();
            next.pages.iter().all(|p| self.fulls.contains_key(p))
                && next.shapes.iter().all(|p| self.shapes.contains_key(p))
        };
        // Not for ever: then it fades.
        if ready || since.elapsed() > Duration::from_secs(2) {
            self.auto_since = None;
            self.build_step(1, logui::Why::Timed);
        }
    }

    /// The page (in the PDF) of a slide at a step.
    pub(super) fn page_at(&self, slide: usize, step: usize) -> usize {
        self.first_page.get(slide).copied().unwrap_or(slide) + step.min(self.steps_of(slide))
    }

    /// The finished slide (for the list).
    pub(super) fn full_page(&self, slide: usize) -> usize {
        self.page_at(slide, self.steps_of(slide))
    }

    pub(super) fn live_page(&self) -> Option<usize> {
        self.player
            .current
            .map(|c| self.page_at(c, self.player.step))
    }

    pub(super) fn prev_page(&self) -> Option<usize> {
        self.player
            .previous
            .map(|p| self.page_at(p, self.player.prev_step))
    }

    /// What GO brings: the next build of this slide, else the next slide.
    pub(super) fn next_cue(&self) -> Option<(usize, usize)> {
        if let Some(c) = self.player.current {
            // GO before the animations that run by themselves: past them.
            let step = self.player.step.max(self.auto_steps(c));
            if step < self.steps_of(c) {
                return Some((c, step + 1));
            }
        }
        self.next_index().map(|n| (n, 0))
    }

    pub(super) fn cue_page(&self, cue: Option<(usize, usize)>) -> Option<usize> {
        cue.map(|(s, k)| self.page_at(s, k))
    }

    /// "Slide 4", or "Build 2/3" for a step of the slide on air.
    pub(super) fn cue_label(&self, (slide, step): (usize, usize)) -> String {
        if step == 0 {
            format!("Slide {}", slide + 1)
        } else {
            let step = step.saturating_sub(self.auto_steps(slide));
            format!("Build {step}/{}", self.clicks_of(slide))
        }
    }

    /// The first of the pages for what moves on a slide.
    pub(super) fn extra_of(&self, slide: usize) -> usize {
        let part = self.part_of(slide);
        self.extras.get(part).copied().unwrap_or(usize::MAX / 2)
    }

    /// Go to a build step of the slide on air.
    pub(super) fn build_step(&mut self, step: usize, why: logui::Why) {
        let Some(c) = self.player.current else { return };
        let step = step.min(self.steps_of(c));
        let fade = if step > self.player.step {
            self.slides
                .get(c)
                .and_then(|s| s.builds.get(step - 1))
                .map_or(0.0, |b| b.fade)
        } else {
            0.0
        };
        let t = if fade > 0.0 {
            Transition::Fade(fade)
        } else {
            Transition::Cut
        };
        self.log.why = Some(why);
        self.player.show_at(Some(c), step, t);
    }

    /// A slide at a step (GO− to the slide before shows it finished).
    pub(super) fn goto_step(&mut self, slide: usize, step: usize, why: logui::Why) {
        if slide >= self.slides.len() {
            return;
        }
        let t = self.transition_of(slide);
        self.log.why = Some(why);
        self.player
            .show_at(Some(slide), step.min(self.steps_of(slide)), t);
        self.scroll_to_live = true;
    }
}
