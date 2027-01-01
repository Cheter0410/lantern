//! The spoken words of the output test: recordings that are part of the program.

/// What is said, as 48 kHz mono WAV files of 16 bit.
const RECORDED: [(&str, &[u8]); 4] = [
    (
        "Lantern Output 1 Left",
        include_bytes!("../assets/speech/lantern-left.wav"),
    ),
    (
        "Lantern Output 2 Right",
        include_bytes!("../assets/speech/lantern-right.wav"),
    ),
    (
        "Lantern Output 1 Mono",
        include_bytes!("../assets/speech/lantern-mono.wav"),
    ),
    (
        "This is a subwoofer test",
        include_bytes!("../assets/speech/subwoofer-test.wav"),
    ),
];
const RATE: u32 = 48_000;
/// The head of these files; the sound follows.
const HEAD: usize = 44;

/// The recording of `text` as mono samples; nothing for a text that was not recorded.
pub fn clip(text: &str, sample_rate: u32) -> Vec<f32> {
    let file = RECORDED.iter().find(|(t, _)| *t == text);
    let sound = file.and_then(|(_, f)| f.get(HEAD..)).unwrap_or_default();
    let audio: Vec<f32> = sound
        .chunks_exact(2)
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0)
        .collect();
    resample(&audio, RATE, sample_rate)
}

fn resample(audio: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return audio.to_vec();
    }
    let step = f64::from(from) / f64::from(to.max(1));
    let n = (audio.len() as f64 / step) as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 * step;
            let (k, f) = (x as usize, x.fract() as f32);
            let a = audio.get(k).copied().unwrap_or(0.0);
            a + (audio.get(k + 1).copied().unwrap_or(0.0) - a) * f
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_recording_is_heard() {
        for (text, file) in RECORDED {
            // Mono, 48 kHz, 16 bit, and nothing between the head and the sound.
            assert_eq!(&file[20..24], [1, 0, 1, 0], "{text}");
            assert_eq!(&file[24..28], RATE.to_le_bytes(), "{text}");
            assert_eq!(&file[34..40], b"\x10\0data", "{text}");
            let a = clip(text, 48_000);
            assert!((24_000..120_000).contains(&a.len()), "{text}: {}", a.len());
            assert!(a.iter().any(|s| s.abs() > 0.2), "{text}");
            let b = clip(text, 96_000);
            assert_eq!(b.len(), a.len() * 2);
        }
        assert!(clip("Something else", 48_000).is_empty());
    }
}
