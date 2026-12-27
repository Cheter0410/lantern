//! Settings › Picture: the picture fitted to each display – corners pulled into place, edges cut
//! off, brightness.

use super::*;
use crate::adjust::Quad;
use crate::show::Adjust;

impl App {
    pub(super) fn settings_picture(&mut self, ui: &mut egui::Ui) {
        let outs = self.show.output.displays();
        if outs.is_empty() {
            ui.label("Choose a display under Output first.");
            ui.label(
                RichText::new("NDI always gets the whole picture; it is fitted in the receiver.")
                    .small()
                    .color(MUTED),
            );
            return;
        }
        let d = self
            .adjusting
            .filter(|d| outs.contains(d))
            .unwrap_or(outs[0]);
        let name = |d: usize| match self.displays.get(d) {
            Some(x) => format!("{} – {}", d + 1, x.name),
            None => format!("Display {}", d + 1),
        };
        let mut pick = d;
        egui::ComboBox::from_id_salt("adjustdisplay")
            .width(320.0)
            .selected_text(name(d))
            .show_ui(ui, |ui| {
                for o in &outs {
                    ui.selectable_value(&mut pick, *o, name(*o));
                }
            });
        self.adjusting = Some(pick);
        let d = pick;
        let mut a = self.show.output.adjust_of(d).copied().unwrap_or(Adjust {
            display: d,
            ..Adjust::default()
        });
        let was = a;
        ui.add_space(8.0);
        let shape = self
            .display(d)
            .map(|x| x.px[0] as f32 / x.px[1].max(1) as f32);
        ui.horizontal_top(|ui| {
            corners(ui, &mut a, shape.unwrap_or(16.0 / 9.0));
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("Brightness").color(MUTED));
                graphicsui::percent(ui, &mut a.brightness, 0.05..=1.0);
                ui.add_space(6.0);
                if ui
                    .add_enabled(a.changes(), button(Icon::Undo, "Reset").quiet())
                    .clicked()
                {
                    a = Adjust {
                        display: d,
                        ..Adjust::default()
                    };
                }
            });
        });
        ui.label(
            RichText::new(
                "Pull a corner to where it belongs on the screen; pull the middle to move the \
                 whole picture. Hold Shift for small steps.",
            )
            .small()
            .color(MUTED),
        );
        section(ui, "Position of the corners");
        egui::Grid::new("corners")
            .num_columns(4)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                for (i, n) in [
                    (0, "Top left"),
                    (1, "Top right"),
                    (3, "Bottom left"),
                    (2, "Bottom right"),
                ] {
                    ui.label(RichText::new(n).color(MUTED));
                    ui.horizontal(|ui| {
                        let mut c = a.corners[i];
                        for v in &mut c {
                            number(ui, v, -0.5..=1.5);
                        }
                        set_corner(&mut a, i, c);
                    });
                    if i == 1 || i == 2 {
                        ui.end_row();
                    }
                }
            });
        section(ui, "Cut off");
        ui.horizontal_wrapped(|ui| {
            for (i, n) in ["Left", "Top", "Right", "Bottom"].iter().enumerate() {
                ui.label(RichText::new(*n).color(MUTED));
                number(ui, &mut a.crop[i], 0.0..=0.45);
            }
        });
        ui.label(
            RichText::new(
                "The rest of the picture fills the display. The test picture (Output) goes through \
                 this too and shows whether lines are straight. NDI is not changed.",
            )
            .small()
            .color(MUTED),
        );
        ui.add_space(6.0);
        ui.checkbox(&mut self.test.on, "Test picture on the outputs");
        if a != was {
            let list = &mut self.show.output.adjust;
            list.retain(|x| x.display != d);
            if a.changes() {
                list.push(a);
                list.sort_by_key(|x| x.display);
            }
        }
    }
}

/// A value in percent.
fn number(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>) {
    let mut p = *v * 100.0;
    let d = egui::DragValue::new(&mut p)
        .range(range.start() * 100.0..=range.end() * 100.0)
        .speed(0.05)
        .fixed_decimals(1)
        .suffix(" %");
    if ui.add(d).changed() {
        *v = p / 100.0;
    }
}

/// Move a corner unless the picture would fold over.
fn set_corner(a: &mut Adjust, i: usize, to: [f32; 2]) {
    let mut c = a.corners;
    c[i] = to.map(|v| v.clamp(-0.5, 1.5));
    if Quad::new(c).is_some() {
        a.corners = c;
    }
}

/// The display in small, with the corners to pull.
fn corners(ui: &mut egui::Ui, a: &mut Adjust, aspect: f32) {
    let w = 300.0;
    let (all, _) = ui.allocate_exact_size(Vec2::new(w, w / aspect + 20.0), Sense::hover());
    let r = Rect::from_center_size(all.center(), Vec2::new(w - 40.0, (w - 40.0) / aspect));
    let p = ui.painter().clone();
    p.rect_filled(all, 2.0, ui_kit::c::BG0);
    p.rect_filled(r, 0.0, Color32::BLACK);
    let at = |c: [f32; 2]| pos2(r.left() + c[0] * r.width(), r.top() + c[1] * r.height());
    let step = |ui: &egui::Ui, d: Vec2| {
        let k = if ui.input(|i| i.modifiers.shift) {
            0.1
        } else {
            1.0
        };
        [d.x / r.width() * k, d.y / r.height() * k]
    };
    let middle = ui.interact(r.shrink(14.0), ui.scope_id().with("whole"), Sense::drag());
    if middle.dragged() {
        let d = step(ui, middle.drag_delta());
        let new = a.corners.map(|c| [c[0] + d[0], c[1] + d[1]]);
        if new.iter().flatten().all(|v| (-0.5..=1.5).contains(v)) {
            a.corners = new;
        }
    }
    if let Some(q) = Quad::new(a.corners) {
        for k in 0..=4 {
            let t = k as f32 / 4.0;
            let strong = k == 0 || k == 4;
            let line = Stroke::new(
                if strong { 2.0 } else { 1.0 },
                if strong { AMBER } else { LINE },
            );
            p.line_segment([at(q.at(t, 0.0)), at(q.at(t, 1.0))], line);
            p.line_segment([at(q.at(0.0, t)), at(q.at(1.0, t))], line);
        }
    }
    p.rect_stroke(
        r,
        0.0,
        Stroke::new(1.0, ui_kit::c::LINE_STRONG),
        egui::StrokeKind::Outside,
    );
    for i in 0..4 {
        let here = at(a.corners[i]);
        let resp = ui.interact(
            Rect::from_center_size(here, Vec2::splat(22.0)),
            ui.scope_id().with(("corner", i)),
            Sense::drag(),
        );
        let on = resp.hovered() || resp.dragged();
        p.circle_filled(here, if on { 8.0 } else { 6.0 }, AMBER);
        if resp.dragged() {
            let d = step(ui, resp.drag_delta());
            let c = a.corners[i];
            set_corner(a, i, [c[0] + d[0], c[1] + d[1]]);
        }
    }
}
