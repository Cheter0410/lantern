//! Output health in the window: a look every half second, a badge in the
//! top bar while something is wrong, and the list of problems under it.

use super::*;
use crate::health::{self, Area, Facts, Level, Tc};

#[derive(Default)]
pub(super) struct HealthUi {
    pub(super) monitor: health::Monitor,
    pub(super) open: bool,
    at: Option<Instant>,
    /// Timecode: last seen running, and when a stand began.
    tc_running_at: Option<Instant>,
    tc_first: Option<Instant>,
}

impl App {
    pub(super) fn update_health(&mut self) {
        if self
            .health
            .at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
        {
            return;
        }
        self.health.at = Some(Instant::now());
        let tc = match (self.show.timecode.source, self.tc.reading()) {
            (TcSource::Off, _) => {
                self.health.tc_running_at = None;
                self.health.tc_first = None;
                Tc::Off
            }
            (_, None) => Tc::Never,
            (_, Some(r)) => {
                let first = *self.health.tc_first.get_or_insert_with(Instant::now);
                if r.running {
                    self.health.tc_running_at = Some(Instant::now());
                    Tc::Running
                } else {
                    let from = self.health.tc_running_at.unwrap_or(first);
                    Tc::Stopped {
                        at: r.secs,
                        fps: r.fps,
                        for_secs: from.elapsed().as_secs_f64(),
                    }
                }
            }
        };
        let o = &self.show.output;
        let facts = Facts {
            display: o.display,
            displays: self.displays.len(),
            gone: (0..self.displays.len())
                .filter(|d| self.display(*d).is_none())
                .collect(),
            display_is_here: o
                .display
                .and_then(|d| self.display(d))
                .is_some_and(|d| d.here),
            more: o.displays().into_iter().skip(1).collect(),
            here: self.displays.iter().position(|d| d.here),
            ndi: o.ndi,
            ndi_error: self.ndi_error.clone(),
            ndi_receivers: self.ndi.as_ref().and_then(|s| s.receivers()),
            tc,
            tc_slides: self
                .show
                .slides
                .iter()
                .any(|s| s.trigger == Trigger::Timecode),
            audio_enabled: self.show.audio.enabled,
            audio_ok: self.audio.ok || self.audio.is_opening(),
            audio_disconnected: self.audio.disconnected,
            audio_status: self.audio.status.clone(),
            sound_in_show: self
                .clips
                .values()
                .any(|c| c.as_ref().is_ok_and(|c| c.probe.audio)),
            stage_display: self.show.stage.display,
            preview_display: self.show.preview.display,
            preview_ndi_error: self.preview.error.clone().filter(|_| self.show.preview.ndi),
            web_error: self.web.error.as_ref().map(|(_, e)| e.clone()),
        };
        let fresh = self.health.monitor.update(health::check(&facts));
        if let Some(i) = fresh.iter().max_by_key(|i| i.level) {
            self.note(format!("Problem: {}", i.title));
        }
        self.tell_pulse();
    }

    /// How it looks here, for Pulse (see `suite_status`).
    fn tell_pulse(&self) {
        if !crate::suite_status::on() {
            return;
        }
        let of = |l: Level| {
            let m = &self.health.monitor.issues;
            m.iter()
                .filter(move |i| i.level == l)
                .map(|i| i.title.clone())
        };
        let mut clips: Vec<_> = self.clips.iter().collect();
        clips.sort_by_key(|(n, _)| **n);
        let videos = clips
            .into_iter()
            .filter_map(|(n, c)| Some(format!("slide {}: {}", n + 1, c.as_ref().err()?)));
        crate::suite_status::set(crate::suite_status::State {
            show: Some(self.show_name()).filter(|n| !n.is_empty()),
            live: self.live(),
            unsaved: self.save_again.is_some(),
            errors: of(Level::Error)
                .chain(self.load_error.clone())
                .chain(videos)
                .collect(),
            warnings: of(Level::Warn).collect(),
            files: self
                .show
                .files()
                .into_iter()
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
        });
    }

    /// The badge in the top bar (nothing while all is well).
    /// `keep`: the width to leave for the rest of the bar.
    pub(super) fn health_badge(&mut self, ui: &mut egui::Ui, keep: f32) {
        let m = &self.health.monitor;
        let Some(worst) = m.worst() else {
            self.health.open = false;
            return;
        };
        let n = m.issues.len();
        let color = match worst {
            Level::Error => DANGER,
            Level::Warn => WARN,
        };
        let text = if n == 1 {
            m.issues[0].title.clone()
        } else {
            format!("{n} problems")
        };
        let ink = ui_kit::c::TEXT_STRONG;
        let h = ui_buttons::H;
        let room = (ui.available_width() - keep - h - 20.0).clamp(40.0, 300.0);
        let mut job = egui::text::LayoutJob::single_section(
            text.clone(),
            egui::TextFormat::simple(egui::FontId::proportional(14.0), ink),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let g = ui.painter().layout_job(job);
        let w = g.size().x + h + 20.0;
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Health: {text}"))
        });
        // A new problem: the badge blinks for a few seconds.
        let lit = m.flashing() && {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            m.new_at
                .is_some_and(|t| t.elapsed().as_millis() / 400 % 2 == 0)
        };
        let p = ui.painter();
        p.rect_filled(r, 4.0, mix(PANEL, color, if lit { 0.5 } else { 0.2 }));
        let block = Rect::from_min_size(r.min, Vec2::splat(h));
        let left = CornerRadius {
            ne: 0,
            se: 0,
            ..CornerRadius::same(4)
        };
        p.rect_filled(block, left, color);
        ui_buttons::paint(p, block.shrink(h * 0.24), Icon::Warning, ui_kit::c::INK);
        p.galley(
            pos2(block.right() + 10.0, r.center().y - g.size().y / 2.0),
            g,
            ink,
        );
        if resp
            .on_hover_text(format!("{text} – click for details"))
            .clicked()
        {
            self.health.open = !self.health.open;
        }
        if self.health.open {
            self.health_list(ui.ctx(), r);
        }
    }

    fn health_list(&mut self, ctx: &egui::Context, under: Rect) {
        let mut goto: Option<Area> = None;
        let mut close = false;
        let area = egui::Area::new(egui::Id::unique("health-list"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2((under.right() - 420.0).max(8.0), under.bottom() + 8.0))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0, LINE))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(14))
                    .shadow(ui.visuals().popup_shadow)
                    .show(ui, |ui| {
                        ui.set_width(420.0);
                        ui.horizontal(|ui| {
                            heading(ui, "Output health");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(icon_only(Icon::Close, "Close").quiet().small())
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        for (n, i) in self.health.monitor.issues.iter().enumerate() {
                            if n > 0 {
                                ui.add_space(4.0);
                                ui.separator();
                                ui.add_space(4.0);
                            }
                            let color = match i.level {
                                Level::Error => DANGER,
                                Level::Warn => WARN,
                            };
                            ui.horizontal(|ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::hover());
                                ui_kit::status_mark(ui.painter(), r.shrink(2.0), status_of(color));
                                ui.label(RichText::new(&i.title).color(color));
                                if let Some(d) = self.health.monitor.since(i.key) {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(RichText::new(since_text(d)).small().color(MUTED));
                                    });
                                }
                            });
                            ui.label(RichText::new(&i.detail).color(TEXT));
                            let (icon, tab) = match i.area {
                                Area::Output => (Icon::Screen, "Output settings"),
                                Area::Audio => (Icon::Sound, "Audio settings"),
                                Area::Timecode => (Icon::Clock, "Timecode settings"),
                                Area::Stage => (Icon::User, "Stage settings"),
                                Area::Network => (Icon::Network, "Network settings"),
                            };
                            if ui.add(button(icon, tab).quiet().small()).clicked() {
                                goto = Some(i.area);
                            }
                        }
                    });
            });
        if let Some(a) = goto {
            self.settings_open = true;
            self.settings_tab = match a {
                Area::Output => SettingsTab::Output,
                Area::Audio => SettingsTab::Audio,
                Area::Timecode => SettingsTab::Timecode,
                Area::Stage => SettingsTab::Stage,
                Area::Network => SettingsTab::Network,
            };
            close = true;
        }
        // A click elsewhere (not on the badge) closes it.
        let outside = ctx.input(|i| i.pointer.any_click())
            && ctx
                .pointer_interact_pos()
                .is_some_and(|p| !area.response.rect.contains(p) && !under.contains(p));
        if close || outside || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.health.open = false;
        }
    }
}

fn since_text(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("for {s} s")
    } else {
        format!("for {} min", s / 60)
    }
}
