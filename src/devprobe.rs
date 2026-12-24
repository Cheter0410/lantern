//! What audio devices offer, read once per device.
//!
//! On macOS cpal 0.15 opens a device's *input* for every format query, which
//! lights the microphone indicator (and takes a while on Macs with many
//! devices). `output_devices()` / `input_devices()` query every device too.
//! Lantern lists devices again and again (settings page, LTC picker, waiting
//! for a lost output), so each device is read once; later lists only read
//! the names. A device that goes away is read again when it comes back.

use cpal::traits::{DeviceTrait, HostTrait};
use std::sync::Mutex;

/// Output side: most channels, (min, max) rate ranges, its own rate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub channels: u16,
    pub ranges: Vec<(u32, u32)>,
    pub default_rate: u32,
}

#[derive(Clone, Default)]
struct Probe {
    output: Option<Output>,
    input: bool,
}

static PROBED: Mutex<Vec<(String, Probe)>> = Mutex::new(Vec::new());

fn probe(d: &cpal::Device) -> Probe {
    let output = (|| {
        let ranges: Vec<_> = d.supported_output_configs().ok()?.collect();
        if ranges.is_empty() {
            return None;
        }
        Some(Output {
            channels: ranges.iter().map(|r| r.channels()).max().unwrap_or(2),
            ranges: ranges
                .iter()
                .map(|r| (r.min_sample_rate().0, r.max_sample_rate().0))
                .collect(),
            default_rate: d.default_output_config().ok()?.sample_rate().0,
        })
    })();
    let input = d
        .supported_input_configs()
        .is_ok_and(|mut c| c.next().is_some());
    Probe { output, input }
}

/// Every device of the default host with what it offers, first of each name.
fn all() -> Vec<(String, cpal::Device, Probe)> {
    // Asking a device can light the microphone indicator: only the test made for it does.
    #[cfg(test)]
    if !tests::REAL.load(std::sync::atomic::Ordering::Relaxed) {
        return Vec::new();
    }
    let Ok(devices) = cpal::default_host().devices() else {
        return Vec::new();
    };
    let mut cache = PROBED.lock().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<(String, cpal::Device, Probe)> = Vec::new();
    for d in devices {
        let Ok(name) = d.name() else { continue };
        if out.iter().any(|(n, _, _)| *n == name) {
            continue;
        }
        let p = match cache.iter().find(|(n, _)| *n == name) {
            Some((_, p)) => p.clone(),
            None => {
                let p = probe(&d);
                cache.push((name.clone(), p.clone()));
                p
            }
        };
        out.push((name, d, p));
    }
    cache.retain(|(n, _)| out.iter().any(|(m, _, _)| m == n));
    out
}

/// Output devices: name, device, what it offers.
pub fn outputs() -> Vec<(String, cpal::Device, Output)> {
    all()
        .into_iter()
        .filter_map(|(n, d, p)| Some((n, d, p.output?)))
        .collect()
}

/// Input devices: name and device.
pub fn inputs() -> Vec<(String, cpal::Device)> {
    all()
        .into_iter()
        .filter(|(_, _, p)| p.input)
        .map(|(n, d, _)| (n, d))
        .collect()
}

#[cfg(test)]
mod tests {
    pub(super) static REAL: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    /// Real devices: `cargo test devprobe -- --ignored --nocapture`. The first
    /// list reads every device, the next ones only the names.
    #[test]
    #[ignore]
    fn later_lists_only_read_names() {
        REAL.store(true, std::sync::atomic::Ordering::Relaxed);
        for round in 0..3 {
            let t = std::time::Instant::now();
            let (o, i) = (super::outputs().len(), super::inputs().len());
            println!(
                "round {round}: {o} outputs, {i} inputs in {:?}",
                t.elapsed()
            );
        }
    }
}
