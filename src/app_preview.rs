//! The preview output: what the next GO brings, as a plain full picture on a display of its own,
//! as its own NDI source, or both. For the operator, a vision mixer or the speaker. Blackout and
//! the test picture are for the outputs; the preview goes on showing what comes next.

use super::*;

/// The preview's window title (the platform code finds the window by it).
const TITLE: &str = "Lantern Preview";
/// The picture stands still between two cues: 25 a second are plenty.
const FPS: u32 = 25;

#[derive(Default)]
pub(super) struct PreviewOut {
    /// The picture shown (none: black, there is nothing next).
    pub shown: Option<Full>,
    /// When the window was asked for, and on which display.
    pub started: Option<(usize, Instant)>,
    pub sender: Option<ndi::FrameSender>,
    closing: Option<ndi::Closing>,
    pub error: Option<String>,
}

impl App {
    /// The NDI name. One that the output or the stage display sends under already would come out
    /// as "name (2)", so it gets a word of its own.
    pub(super) fn preview_name(&self) -> String {
        let name = match self.show.preview.ndi_name.trim() {
            "" => TITLE,
            n => n,
        };
        let stage = &self.show.stage;
        let stage_name = match stage.ndi_name.trim() {
            "" => "Lantern Stage",
            n => n,
        };
        let taken =
            (self.show.output.ndi && name == self.ndi_name()) || (stage.ndi && name == stage_name);
        if taken {
            format!("{name} Preview")
        } else {
            name.to_string()
        }
    }

    /// The display for the preview: never one the audience sees, nor the stage display's.
    pub(super) fn preview_display(&self) -> Option<usize> {
        self.show.preview.display.filter(|d| {
            !self.show.output.displays().contains(d) && self.show.stage.display != Some(*d)
        })
    }

    /// Every frame, after the pictures came in.
    pub(super) fn update_preview(&mut self) {
        self.preview_picture();
        self.update_preview_ndi();
    }

    /// The picture before stays until the next one is drawn, so the preview never flashes black.
    fn preview_picture(&mut self) {
        let size = self.output_size();
        let cfg = &self.show.preview;
        let page = if cfg.display.is_some() || cfg.ndi {
            self.cue_page(self.next_cue())
        } else {
            None
        };
        let shown = &mut self.preview.shown;
        let Some(page) = page else {
            *shown = None;
            return;
        };
        if let Some(f) = self.fulls.get(&page) {
            if shown.as_ref().is_none_or(|s| s.id != f.id) {
                *shown = Some(f.clone());
            }
        }
        // The output has another size: NDI needs the picture in it right away.
        if let Some(f) = shown {
            if (f.image.w, f.image.h) != size {
                f.image = deck::refit(&f.image, size.0, size.1);
            }
        }
    }

    fn update_preview_ndi(&mut self) {
        if !self.show.preview.ndi {
            if let Some(s) = self.preview.sender.take() {
                self.preview.closing = s.close();
            }
            self.preview.error = None;
            return;
        }
        let size = self.output_size();
        let name = self.preview_name();
        let p = &mut self.preview;
        let fresh = p
            .sender
            .as_ref()
            .is_some_and(|s| s.name == name && s.size == size);
        if !fresh {
            if let Some(s) = p.sender.take() {
                p.closing = s.close();
            }
            let before = p.closing.take();
            match ndi::FrameSender::start(&name, size.0, size.1, FPS, false, before) {
                Ok(s) => {
                    p.sender = Some(s);
                    p.error = None;
                }
                Err(e) => {
                    p.error = Some(e);
                    return;
                }
            }
        }
        let Some(s) = &p.sender else { return };
        if s.failed() {
            p.error = Some(format!(
                "NDI could not make the source \"{name}\". Choose another name or restart Lantern."
            ));
        }
        match &p.shown {
            Some(f) => s.set(f.image.rgba.clone()),
            None => s.clear(),
        }
    }

    /// The preview on its display (when one is chosen and there).
    pub(super) fn preview_window(&mut self, ctx: &egui::Context) {
        let Some((m, d)) = self
            .preview_display()
            .and_then(|m| Some((m, self.display(m)?.clone())))
        else {
            self.preview.started = None;
            return;
        };
        // Give the display a moment after switching on (fullscreen on macOS).
        let since = match self.preview.started {
            Some((on, t)) if on == m => t,
            _ => {
                let t = Instant::now();
                self.preview.started = Some((m, t));
                t
            }
        };
        if since.elapsed() < Duration::from_millis(300) {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        let zoom = ctx.zoom_factor().max(0.1);
        let borderless =
            cfg!(target_os = "macos") || std::env::var_os("LANTERN_BORDERLESS").is_some();
        let mut b = egui::ViewportBuilder::default().with_title(TITLE);
        if borderless {
            b = b
                .with_decorations(false)
                .with_resizable(false)
                .with_position([d.pos[0] / zoom, d.pos[1] / zoom])
                .with_inner_size([d.size[0] / zoom, d.size[1] / zoom])
                .with_window_level(egui::WindowLevel::AlwaysOnTop);
        } else {
            b = b.with_fullscreen(true).with_monitor(d.system.unwrap_or(m));
        }
        let tex = self.preview.shown.as_ref().map(|f| f.tex.clone());
        let mut closed = false;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of(("lantern-preview", m)),
            b,
            |ui, _| {
                let rect = ui.ctx().content_rect();
                let painter = ui.ctx().layer_painter(egui::LayerId::background());
                paint_output(&painter, rect, None, tex.as_ref(), 1.0, 0.0, None, None);
                ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                if ui.ctx().input(|i| i.viewport().close_requested()) {
                    closed = true;
                }
            },
        );
        if borderless {
            crate::platform::raise_output_windows(
                TITLE,
                [d.pos[0], d.pos[1], d.size[0], d.size[1]],
            );
        }
        if closed {
            self.show.preview.display = None;
        }
    }

    /// Settings › Output: the part about the preview.
    pub(super) fn settings_preview(&mut self, ui: &mut egui::Ui) {
        section(ui, "Preview: the next slide");
        let label = |d: Option<usize>, ds: &[Disp]| match d {
            None => "Off".to_string(),
            Some(i) => match ds.get(i) {
                Some(x) if x.system.is_none() => {
                    format!("{} – {} (not connected)", i + 1, x.name)
                }
                Some(x) => format!("{} – {} ({}×{})", i + 1, x.name, x.px[0], x.px[1]),
                None => format!("{} (not connected)", i + 1),
            },
        };
        let outs = self.show.output.displays();
        let stage = self.show.stage.display;
        let c = &mut self.show.preview;
        egui::Grid::new("preview")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Preview on").color(MUTED));
                egui::ComboBox::from_id_salt("previewdisp")
                    .width(320.0)
                    .selected_text(label(c.display, &self.displays))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut c.display, None, "Off");
                        for i in 0..self.displays.len() {
                            let mut text = label(Some(i), &self.displays);
                            if outs.contains(&i) {
                                text.push_str(" · the output");
                            } else if stage == Some(i) {
                                text.push_str(" · the stage display");
                            } else if self.displays.get(i).is_some_and(|d| d.here) {
                                text.push_str(" · Lantern is here");
                            }
                            ui.selectable_value(&mut c.display, Some(i), text);
                        }
                    });
                ui.end_row();
                ui.label(RichText::new("Preview NDI").color(MUTED));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut c.ndi, "send preview as");
                    ui.add_enabled(
                        c.ndi,
                        egui::TextEdit::singleline(&mut c.ndi_name)
                            .hint_text(TITLE)
                            .desired_width(160.0),
                    );
                });
                ui.end_row();
            });
        if self.show.preview.ndi {
            if let Some(e) = &self.preview.error {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(e).color(DANGER));
                    ui.hyperlink_to("Get NDI Tools", ndi::WEBSITE);
                });
            } else if let Some(s) = &self.preview.sender {
                let who = match s.receivers() {
                    Some(0) => " · nobody watching".to_string(),
                    Some(1) => " · 1 receiver".to_string(),
                    Some(n) => format!(" · {n} receivers"),
                    None => String::new(),
                };
                let (w, h) = s.size;
                ui.label(
                    RichText::new(format!("NDI source \"{}\" sending {w}×{h}{who}", s.name))
                        .color(OK),
                );
            }
        }
        ui.label(
            RichText::new(
                "Shows what the next GO brings, full screen and apart from the output: the next \
                 build, else the next slide. A blackout does not touch it; after the last slide \
                 it is black.",
            )
            .small()
            .color(MUTED),
        );
    }
}
