//! Slides that go on by themselves: after the time from PowerPoint or one set here, and round
//! again within their presentation.

use super::*;
use crate::show::Auto;

/// The time on the slide, standing still during a blackout, the pause picture and a stop.
pub(super) struct AutoRun {
    /// Timed slides run (the button).
    pub on: bool,
    slide: Option<usize>,
    spent: f32,
    seen: Instant,
}

impl Default for AutoRun {
    fn default() -> Self {
        AutoRun {
            on: true,
            slide: None,
            spent: 0.0,
            seen: Instant::now(),
        }
    }
}

/// "8 s", "2.5 s", "2:30".
pub(super) fn seconds(s: f32) -> String {
    if s >= 60.0 {
        crate::stage::fmt_countdown(s.into())
    } else if s.fract() < 0.05 {
        format!("{s:.0} s")
    } else {
        format!("{s:.1} s")
    }
}

impl App {
    /// Seconds a slide is shown before the next one comes by itself.
    pub(super) fn auto_secs(&self, slide: usize) -> Option<f32> {
        match self.show.slides.get(slide)?.auto {
            Auto::Off => None,
            Auto::FromFile => self.slides.get(slide)?.advance,
            Auto::After(s) => Some(s),
        }
        .map(|s| s.clamp(0.5, 86_400.0))
    }

    /// What comes after a slide by itself: the next one, or at the end of a presentation that
    /// goes round its first one.
    pub(super) fn auto_next(&self, slide: usize) -> Option<usize> {
        let part = self.part_of(slide);
        let next = self.after(slide);
        let round = self.show.part(part).is_some_and(|p| p.looped)
            && next.is_none_or(|n| self.part_of(n) != part);
        if round {
            return self.start_of(part).filter(|s| *s != slide);
        }
        next
    }

    /// Seconds until the slide on the outputs goes on by itself.
    pub(super) fn auto_left(&self) -> Option<f32> {
        let c = self.player.current?;
        let secs = self.auto_secs(c).filter(|_| self.auto.on)?;
        self.auto_next(c)?;
        let spent = if self.auto.slide == Some(c) {
            self.auto.spent
        } else {
            0.0
        };
        Some((secs - spent).max(0.0))
    }

    pub(super) fn update_auto(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let dt = now.duration_since(self.auto.seen).as_secs_f32();
        self.auto.seen = now;
        let cur = self.player.current;
        if self.auto.slide != cur {
            self.auto.slide = cur;
            // From when it came, also when this is called rarely.
            self.auto.spent = self.player.on_slide.elapsed().as_secs_f32().min(1.0);
        } else if self.auto.on && !self.player.blackout && !self.graphics.pause.on {
            self.auto.spent += dt;
        }
        let (Some(c), true) = (cur, self.auto.on) else {
            return;
        };
        let Some(secs) = self.auto_secs(c) else {
            return;
        };
        if self.player.blackout || self.graphics.pause.on {
            return;
        }
        // Build steps share the time.
        let steps = self.clicks_of(c);
        let step = self.click_now();
        let due = secs * (step + 1) as f32 / (steps + 1) as f32;
        let left = due - self.auto.spent;
        if left > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f32(left.min(0.25)));
            return;
        }
        if step < steps {
            self.build_step(step + 1 + self.auto_steps(c), logui::Why::Timed);
        } else if let Some(n) = self.auto_next(c) {
            self.goto_by(Some(n), logui::Why::Timed);
        }
        ctx.request_repaint();
    }

    /// Stop and go on with timed slides (when the show has some).
    pub(super) fn auto_button(&mut self, ui: &mut egui::Ui) {
        let any = (0..self.slides.len()).any(|i| self.auto_secs(i).is_some());
        if !any {
            return;
        }
        let on = self.auto.on;
        let words = match self.auto_left() {
            _ if !on => "Timed slides stopped".to_string(),
            Some(l) => format!("Next in {}", crate::stage::fmt_countdown(l.ceil().into())),
            None => "Timed slides".to_string(),
        };
        let icon = if on { Icon::Pause } else { Icon::Play };
        let b = button(icon, words).selected(on).quiet();
        let hover = if on {
            "Stops the time: slides only change with GO"
        } else {
            "Timed slides go on by themselves again"
        };
        if ui.add(b).on_hover_text(hover).clicked() {
            self.auto.on = !on;
        }
    }

    /// In the slide settings: when the slide goes on.
    pub(super) fn auto_choice(&mut self, ui: &mut egui::Ui, i: usize) {
        section(ui, "Goes on");
        let file = self.slides.get(i).and_then(|s| s.advance);
        let part = self.part_of(i);
        let Some(cfg) = self.show.slides.get_mut(i) else {
            return;
        };
        #[derive(Clone, Copy, PartialEq)]
        enum K {
            Off,
            File,
            Own,
        }
        let mut k = match cfg.auto {
            Auto::Off => K::Off,
            Auto::FromFile => K::File,
            Auto::After(_) => K::Own,
        };
        let was = k;
        segmented(
            ui,
            &mut k,
            &[
                (K::Off, Icon::Next, "With GO"),
                (K::Own, Icon::Clock, "After a time"),
                (K::File, Icon::File, "As in file"),
            ],
        );
        if k != was {
            cfg.auto = match k {
                K::Off => Auto::Off,
                K::File => Auto::FromFile,
                K::Own => Auto::After(file.unwrap_or(10.0)),
            };
        }
        match &mut cfg.auto {
            Auto::Off => {}
            Auto::After(s) => {
                ui.add(
                    egui::DragValue::new(s)
                        .range(0.5..=86_400.0)
                        .speed(0.1)
                        .max_decimals(1)
                        .suffix(" s"),
                );
            }
            Auto::FromFile => {
                let text = match file {
                    Some(s) => format!("In the file: after {s:.1} s"),
                    None => "No time in the file: with GO".into(),
                };
                ui.label(RichText::new(text).small().color(MUTED));
            }
        }
        let auto = cfg.auto;
        let slides = &self.slides;
        let own = |n: usize| slides.get(n).is_some_and(|s| s.part == part);
        let cfgs = self.show.slides.iter_mut().enumerate();
        let mut others: Vec<_> = cfgs.filter(|(n, _)| own(*n)).map(|(_, c)| c).collect();
        if others.iter().any(|c| c.auto != auto)
            && ui
                .add(button(Icon::Duplicate, "For all slides").quiet().small())
                .on_hover_text("Every slide of this presentation goes on like this one")
                .clicked()
        {
            for c in &mut others {
                c.auto = auto;
            }
        }
        if let Some(p) = self
            .show
            .part_mut(part)
            .filter(|p| p.looped || auto != Auto::Off)
        {
            ui.checkbox(&mut p.looped, "Go round").on_hover_text(
                "After the last slide of this presentation, timed slides begin again with its \
                 first one. GO goes on to what follows",
            );
        }
    }
}
