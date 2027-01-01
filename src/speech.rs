//! Spoken words for the output test, by the computer's own voice (offline). As in Show Master.
//! Each text is spoken once and kept as a WAV file for every show. A man's voice where there is
//! one, a little deeper and with clear consonants, and a pause after each word: it has to be
//! understood in an echoing hall.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Played this much slower, which makes the voice a little deeper.
const DEEPER: f64 = 0.94;
/// How much is added above `CLEAR_FROM` Hz, where the consonants are.
const CLEARER: f32 = 0.7;
const CLEAR_FROM: f32 = 1_800.0;

/// `text` as mono samples, spoken now if it never was before.
pub fn clip(dir: &Path, text: &str, sample_rate: u32) -> Result<Vec<f32>, String> {
    let file = file_for(dir, text);
    if let Ok(audio) = read(&file, sample_rate) {
        return Ok(audio);
    }
    // Missing or damaged.
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    speak(&file, text)?;
    read(&file, sample_rate)
}

/// The name shows the text; the number keeps texts apart that look the same as a file name.
fn file_for(dir: &Path, text: &str) -> PathBuf {
    let clean: String = text
        .chars()
        .take(40)
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    let hash = text.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    // Another voice, another name: files of the one before are not used.
    dir.join(format!("{clean}-{hash:08x}-clear.wav"))
}

fn read(file: &Path, sample_rate: u32) -> Result<Vec<f32>, String> {
    let data = std::fs::read(file).map_err(|e| e.to_string())?;
    let (audio, rate) = wav(&data).ok_or("the speech file cannot be read")?;
    if audio.is_empty() {
        return Err("the speech file is empty".into());
    }
    let slower = (f64::from(rate) * DEEPER).round() as u32;
    Ok(resample(&clearer(audio, rate), slower, sample_rate))
}

/// The first channel of a 16 bit WAV file and its rate: what the voices write.
fn wav(data: &[u8]) -> Option<(Vec<f32>, u32)> {
    let u16_at = |b: &[u8], i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    if data.get(..4)? != b"RIFF" || data.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut at, mut format) = (12, None);
    loop {
        let id = data.get(at..at + 4)?;
        let len = u32_at(data, at + 4)? as usize;
        // A voice that writes to a pipe leaves the length open.
        let body = &data[at + 8..data.len().min(at.checked_add(8)?.checked_add(len)?)];
        if id == b"fmt " {
            format = Some((u16_at(body, 2)?, u32_at(body, 4)?, u16_at(body, 14)?));
        } else if id == b"data" {
            let (channels, rate, bits) = format?;
            if bits != 16 || channels == 0 || rate == 0 {
                return None;
            }
            // A name takes a second or two; never more than half a minute.
            let most = rate as usize * 30;
            let audio = body
                .chunks_exact(usize::from(channels) * 2)
                .take(most)
                .map(|f| f32::from(i16::from_le_bytes([f[0], f[1]])) / 32_768.0)
                .collect();
            return Some((audio, rate));
        }
        at = at.checked_add(8 + len + len % 2)?;
    }
}

/// More of the high part of the voice. The loudest sample stays as loud as it was.
fn clearer(mut audio: Vec<f32>, rate: u32) -> Vec<f32> {
    let peak = |a: &[f32]| a.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let before = peak(&audio);
    let k = 1.0 - (-std::f32::consts::TAU * CLEAR_FROM / rate.max(1) as f32).exp();
    let mut low = 0.0;
    for s in &mut audio {
        low += k * (*s - low);
        *s += CLEARER * (*s - low);
    }
    let after = peak(&audio);
    if after > 1e-4 {
        audio.iter_mut().for_each(|s| *s *= before / after);
    }
    audio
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

/// The text with a pause after each word, where the voice takes that in the text.
fn paced(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let pause = if cfg!(target_os = "macos") {
        " [[slnc 220]] "
    } else {
        " "
    };
    words.join(pause)
}

/// Speak into `to`, which appears only once it is whole.
fn speak(to: &Path, text: &str) -> Result<(), String> {
    // The text goes through a file: it never becomes part of a command.
    let input = to.with_extension("txt");
    let part = to.with_extension("part.wav");
    std::fs::write(&input, paced(text)).map_err(|e| e.to_string())?;
    let made = run(&input, &part);
    let _ = std::fs::remove_file(&input);
    let made = made.and_then(|()| std::fs::rename(&part, to).map_err(|e| e.to_string()));
    if made.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    made
}

fn finish(c: &mut Command) -> Result<Vec<u8>, String> {
    let name = c.get_program().to_string_lossy().to_string();
    let o = c.output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{name} is not installed"),
        _ => format!("{name}: {e}"),
    })?;
    if o.status.success() {
        Ok(o.stdout)
    } else {
        let err = String::from_utf8_lossy(&o.stderr);
        Err(format!("{name}: {}", err.trim()))
    }
}

/// An English voice from the list of `say -v ?`.
#[cfg(any(target_os = "macos", test))]
fn pick_voice(list: &str) -> Option<String> {
    let english: Vec<(&str, &str)> = list
        .lines()
        .filter_map(|l| {
            let (name, locale) = l
                .split('#')
                .next()?
                .trim()
                .rsplit_once(char::is_whitespace)?;
            locale.starts_with("en").then_some((name.trim(), locale))
        })
        .collect();
    // Names of some voices go on with the language: "Reed (English (US))".
    [
        "Daniel", "Alex", "Reed", "Rocko", "Ralph", "Fred", "Samantha",
    ]
    .iter()
    .find_map(|n| (english.iter()).find(|(f, _)| f.split(" (").next() == Some(*n)))
    .or_else(|| english.iter().find(|(_, l)| *l == "en_US"))
    .or(english.first())
    .map(|(n, _)| n.to_string())
}

#[cfg(target_os = "macos")]
fn run(input: &Path, to: &Path) -> Result<(), String> {
    // The list takes `say` as long as a whole text: ask once.
    static VOICE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let voice = match VOICE.get() {
        Some(v) => v,
        None => {
            let list = finish(Command::new("say").args(["-v", "?"]))?;
            let v = pick_voice(&String::from_utf8_lossy(&list))
                .ok_or("this Mac has no English voice")?;
            VOICE.get_or_init(|| v)
        }
    };
    let args: [&OsStr; 10] = [
        "-v".as_ref(),
        voice.as_ref(),
        "-r".as_ref(),
        "150".as_ref(),
        "-f".as_ref(),
        input.as_ref(),
        "-o".as_ref(),
        to.as_ref(),
        "--file-format=WAVE".as_ref(),
        "--data-format=LEI16@22050".as_ref(),
    ];
    finish(Command::new("say").args(args)).map(drop)
}

#[cfg(target_os = "windows")]
fn run(input: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; \
        Add-Type -AssemblyName System.Speech; \
        $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
        $v = $s.GetInstalledVoices() | Where-Object { $_.Enabled } | \
            Sort-Object { $_.VoiceInfo.Culture.TwoLetterISOLanguageName -ne 'en' }, \
                { $_.VoiceInfo.Gender -ne 'Male' } | \
            Select-Object -First 1; \
        if (-not $v) { throw 'no voice is installed' }; \
        $s.SelectVoice($v.VoiceInfo.Name); \
        $s.Rate = -2; \
        $s.SetOutputToWaveFile($env:SM_OUT); \
        $p = New-Object System.Speech.Synthesis.PromptBuilder($v.VoiceInfo.Culture); \
        foreach ($w in [IO.File]::ReadAllText($env:SM_IN).Split(' ')) { \
            $p.AppendText($w); $p.AppendBreak([TimeSpan]::FromMilliseconds(220)) }; \
        $s.Speak($p); \
        $s.Dispose()";
    let args = [
        OsStr::new("-NoProfile"),
        "-Command".as_ref(),
        SCRIPT.as_ref(),
    ];
    finish(
        Command::new("powershell")
            .args(args)
            .env("SM_IN", input)
            .env("SM_OUT", to)
            .creation_flags(NO_WINDOW),
    )
    .map(drop)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn run(input: &Path, to: &Path) -> Result<(), String> {
    let args: [&OsStr; 10] = [
        "-v".as_ref(),
        "en".as_ref(),
        "-s".as_ref(),
        "145".as_ref(),
        // Between words, in 10 ms.
        "-g".as_ref(),
        "20".as_ref(),
        "-w".as_ref(),
        to.as_ref(),
        "-f".as_ref(),
        input.as_ref(),
    ];
    finish(Command::new("espeak-ng").args(args)).map(drop)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lantern-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_spoken_text_is_taken_from_its_file() {
        let d = folder("speech");
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        w.extend(24_000u32.to_le_bytes());
        w.extend(48_000u32.to_le_bytes());
        w.extend([2, 0, 16, 0]);
        // An odd chunk before the sound, as `say` writes it.
        w.extend(b"FLLR\x03\0\0\0abc\0data");
        w.extend(960u32.to_le_bytes());
        (0..480).for_each(|_| w.extend(8_192i16.to_le_bytes()));
        std::fs::write(file_for(&d, "Front Left"), &w).unwrap();
        // No voice needed: the file is there.
        let audio = clip(&d, "Front Left", 48_000).unwrap();
        // Deeper: a little longer than the file.
        assert_eq!(audio.len(), (960.0 / DEEPER) as usize);
        let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.25).abs() < 1e-2, "{peak}");
        assert!(audio[900] > 0.1);
        for n in 0..w.len() {
            let _ = wav(&w[..n]);
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn texts_do_not_share_a_file() {
        let d = Path::new("x");
        assert_ne!(file_for(d, "A/B"), file_for(d, "A_B"));
        assert_eq!(file_for(d, "../../x").parent(), Some(d));
    }

    #[test]
    fn an_english_voice_is_picked() {
        let list = "Anna                de_DE    # Hallo\n\
                    Bad News            en_US    # Hi\n\
                    Samantha            en_US    # Hi\n";
        // No man's voice here.
        assert_eq!(pick_voice(list).as_deref(), Some("Samantha"));
        let more = format!("{list}Reed (Englisch (USA)) en_US # Hi\n");
        assert_eq!(pick_voice(&more).as_deref(), Some("Reed (Englisch (USA))"));
        let all = format!("{more}Daniel  en_GB  # Hi\n");
        assert_eq!(pick_voice(&all).as_deref(), Some("Daniel"));
        assert_eq!(pick_voice("Anna  de_DE  # Hallo"), None);
    }

    /// Speaks for real: run by hand (`cargo test speaks -- --ignored`).
    #[test]
    #[ignore]
    fn this_computer_speaks() {
        let d = folder("speaks");
        let a = clip(&d, "Lantern Output 1 Left", 48_000).unwrap();
        if let Some(f) = std::env::var_os("LANTERN_VOICE") {
            let raw: Vec<u8> = a.iter().flat_map(|s| s.to_le_bytes()).collect();
            std::fs::write(f, raw).unwrap();
        }
        assert!(a.len() > 10_000 && a.iter().any(|s| s.abs() > 0.05));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(d);
    }
}
