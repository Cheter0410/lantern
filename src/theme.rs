//! Lantern's colours: the Showtime Suite's shared tokens (`ui_kit`) under the names Lantern uses,
//! plus the colours of its live view (next, on air, GO, blackout), which stay as they were.
//! Amber is Lantern's own colour; warnings use the suite's warning colour.

use crate::ui_kit::{self, c};
use egui::Color32;

pub const BG: Color32 = c::BG0;
pub const PANEL: Color32 = c::BG1;
pub const CARD: Color32 = c::BG2;
pub const LINE: Color32 = c::LINE;
pub const TEXT: Color32 = c::TEXT;
pub const MUTED: Color32 = c::TEXT2;
// Colour meaning as in Show Master: next = green, on air / running = blue,
// Live mode = red, Edit mode = blue, error = red.
/// Good / connected (status dots).
pub const OK: Color32 = c::OK;
/// Attention: something is missing or stopped.
pub const WARN: Color32 = c::WARN;
/// The next slide.
pub const NEXT: Color32 = Color32::from_rgb(34, 197, 94);
pub const NEXT_BG: Color32 = Color32::from_rgb(20, 60, 36);
/// The slide on the output.
pub const CURRENT: Color32 = c::ACTIVE;
pub const CURRENT_BG: Color32 = c::SELECT;
pub const GO: Color32 = Color32::from_rgb(22, 163, 74);
pub const MODE_LIVE: Color32 = c::LIVE;
pub const MODE_EDIT: Color32 = c::ACTIVE;
pub const TC: Color32 = Color32::from_rgb(96, 165, 250);
pub const DANGER: Color32 = c::ERROR;
/// Blackout and Reset: each with its own tint, so they can't be mixed up.
pub const BLACKOUT_BG: Color32 = Color32::from_rgb(58, 20, 22);
pub const RESET_BG: Color32 = Color32::from_rgb(52, 40, 18);
/// Lantern's own colour (title, main buttons, selection).
pub const AMBER: Color32 = Color32::from_rgb(255, 196, 92);
/// Ink on amber.
pub const ON_AMBER: Color32 = Color32::from_rgb(30, 20, 4);
pub const HOVER: Color32 = c::BG3;
/// Background of the clock cells.
pub const CLOCK_BG: Color32 = Color32::from_rgb(10, 11, 14);

/// The suite style with amber as Lantern's colour.
pub fn apply(ctx: &egui::Context) {
    ui_kit::apply(
        ctx,
        ui_kit::Brand {
            color: AMBER,
            on: ON_AMBER,
        },
    );
    // Lantern's buttons have no outline: nothing changes size or shifts on hover during a show.
    ctx.all_styles_mut(|style| {
        let w = &mut style.visuals.widgets;
        for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            state.bg_stroke = egui::Stroke::NONE;
        }
    });
}
