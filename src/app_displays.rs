//! The displays of this computer. The show file names them by number; while Lantern runs a
//! number stays with its display. Without that, unplugging the projector would move the stage
//! monitor to the projector's number, and the slides (or the notes) to the wrong screen.

use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Disp {
    pub name: String,
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub px: [u32; 2],
    pub here: bool,
    /// Highest refresh rate at its resolution (Hz), if known.
    pub hz: Option<u32>,
    /// Where it is in the system's own list now (none: unplugged).
    pub system: Option<usize>,
}

/// Line the displays there are now (`now`) up with the numbers they had.
pub(super) fn settle(old: &[Disp], now: Vec<Disp>) -> Vec<Disp> {
    if old.is_empty() {
        return now;
    }
    let mut now: Vec<Option<Disp>> = now.into_iter().map(Some).collect();
    let mut out: Vec<Option<Disp>> = vec![None; old.len()];
    // The same display in the same place, then the same one moved, then (the arrangement
    // changed, another resolution) by name alone.
    type Same = fn(&Disp, &Disp) -> bool;
    let same: [Same; 3] = [
        |a, b| a.name == b.name && a.px == b.px && a.pos == b.pos,
        |a, b| a.name == b.name && a.px == b.px,
        |a, b| a.name == b.name,
    ];
    for same in same {
        for (slot, o) in out.iter_mut().zip(old) {
            if slot.is_none() {
                *slot = now
                    .iter_mut()
                    .find(|n| n.as_ref().is_some_and(|n| same(o, n)))
                    .and_then(Option::take);
            }
        }
    }
    // New displays take the numbers that are free (another projector on the same cable).
    let mut fresh = now.into_iter().flatten();
    let mut list: Vec<Disp> = out
        .into_iter()
        .zip(old)
        .map(|(slot, o)| {
            slot.or_else(|| fresh.next()).unwrap_or(Disp {
                here: false,
                system: None,
                ..o.clone()
            })
        })
        .collect();
    list.extend(fresh);
    list
}

impl App {
    /// The display with this number, when it is connected.
    pub(super) fn display(&self, n: usize) -> Option<&Disp> {
        self.displays.get(n).filter(|d| d.system.is_some())
    }

    /// Look which displays there are.
    pub(super) fn look_at_displays(&mut self, frame: &eframe::Frame) {
        let Some(w) = frame.winit_window() else {
            return;
        };
        let current = w.current_monitor();
        let now = w
            .available_monitors()
            .enumerate()
            .map(|(i, m)| {
                let (size, pos, scale) = (m.size(), m.position(), m.scale_factor().max(0.1) as f32);
                let best = m
                    .video_modes()
                    .filter(|v| v.size() == size)
                    .map(|v| v.refresh_rate_millihertz())
                    .chain(m.refresh_rate_millihertz())
                    .max()
                    .filter(|mhz| *mhz > 0);
                Disp {
                    name: m.name().unwrap_or_else(|| "Display".into()),
                    pos: [pos.x as f32 / scale, pos.y as f32 / scale],
                    size: [size.width as f32 / scale, size.height as f32 / scale],
                    px: [size.width, size.height],
                    here: current.as_ref() == Some(&m),
                    hz: best.map(|mhz| (mhz + 500) / 1000),
                    system: Some(i),
                }
            })
            .collect();
        self.displays = settle(&self.displays, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(name: &str, x: f32, system: usize) -> Disp {
        Disp {
            name: name.into(),
            pos: [x, 0.0],
            size: [1920.0, 1080.0],
            px: [1920, 1080],
            here: false,
            hz: Some(60),
            system: Some(system),
        }
    }

    fn names(v: &[Disp]) -> Vec<(&str, Option<usize>)> {
        v.iter().map(|d| (d.name.as_str(), d.system)).collect()
    }

    #[test]
    fn a_display_keeps_its_number_when_another_goes() {
        let all = settle(
            &[],
            vec![d("Mac", 0.0, 0), d("Projector", 1.0, 1), d("Stage", 2.0, 2)],
        );
        // The projector is unplugged: the stage monitor is not display 2 now.
        let two = settle(&all, vec![d("Mac", 0.0, 0), d("Stage", 1.0, 1)]);
        assert_eq!(
            names(&two),
            [("Mac", Some(0)), ("Projector", None), ("Stage", Some(1))]
        );
        // Both gone, both back, in another order.
        let one = settle(&two, vec![d("Mac", 0.0, 0)]);
        assert_eq!(one.iter().filter(|d| d.system.is_some()).count(), 1);
        let back = settle(
            &one,
            vec![d("Stage", 1.0, 0), d("Mac", 0.0, 1), d("Projector", 2.0, 2)],
        );
        assert_eq!(
            names(&back),
            [("Mac", Some(1)), ("Projector", Some(2)), ("Stage", Some(0))]
        );
    }

    #[test]
    fn another_display_takes_the_free_number() {
        let all = settle(&[], vec![d("Mac", 0.0, 0), d("Projector", 1.0, 1)]);
        let gone = settle(&all, vec![d("Mac", 0.0, 0)]);
        let new = settle(&gone, vec![d("Mac", 0.0, 0), d("LED wall", 1.0, 1)]);
        assert_eq!(names(&new), [("Mac", Some(0)), ("LED wall", Some(1))]);
        // Two of the same kind are told apart by where they are.
        let twins = settle(
            &[],
            vec![d("Mac", 0.0, 0), d("Epson", 1.0, 1), d("Epson", 2.0, 2)],
        );
        let left = settle(&twins, vec![d("Mac", 0.0, 0), d("Epson", 2.0, 1)]);
        assert_eq!(
            names(&left),
            [("Mac", Some(0)), ("Epson", None), ("Epson", Some(1))]
        );
    }
}
