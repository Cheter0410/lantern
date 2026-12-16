//! How this program is doing, for Pulse: a small file that Pulse Agent on
//! this computer reads (`Showtime Suite/status/<program>.json` in the user's
//! data folder). The window only leaves its latest state here; a thread of its
//! own writes the file every two seconds and looks whether the show's files
//! are still there, so the disk never holds up the window. Nothing is
//! written before `start`, so tests leave nothing behind.
//!
//! The same file in Lantern, Maestro and Beamweave: change all together.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const EVERY: Duration = Duration::from_secs(2);
/// More problems than this are only counted.
const MOST: usize = 8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The open show's name, if one is open.
    pub show: Option<String>,
    /// Running the show (not editing).
    pub live: bool,
    /// Something is not saved.
    pub unsaved: bool,
    /// Something does not work at all.
    pub errors: Vec<String>,
    /// Worth a look.
    pub warnings: Vec<String>,
    /// Files the show needs: missing ones become errors.
    pub files: Vec<PathBuf>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

/// Begin writing (once, from `main`).
pub fn start(app: &'static str, version: &'static str) {
    let Some(file) = folder().map(|d| d.join(format!("{}.json", app.to_lowercase()))) else {
        return;
    };
    if STATE.set(Mutex::new(State::default())).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("suite-status".into())
        .spawn(move || loop {
            if let Some(m) = STATE.get() {
                let s = m.lock().unwrap_or_else(PoisonError::into_inner).clone();
                // A full disk or the like: the next round tries again.
                let _ = write(&file, &json(app, version, now_ms(), &s));
            }
            std::thread::sleep(EVERY);
        });
}

/// The latest state, at most as often as the caller likes. Cheap.
pub fn set(s: State) {
    if let Some(m) = STATE.get() {
        *m.lock().unwrap_or_else(PoisonError::into_inner) = s;
    }
}

/// Whether anybody wants to know (so the state need not be put together).
pub fn on() -> bool {
    STATE.get().is_some()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The same folder in Pulse Agent.
fn folder() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let data = if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        env("LOCALAPPDATA")?
    } else {
        env("XDG_DATA_HOME").or_else(|| Some(env("HOME")?.join(".local/share")))?
    };
    Some(data.join("Showtime Suite").join("status"))
}

fn json(app: &str, version: &str, at: u64, s: &State) -> String {
    let mut errors = s.errors.clone();
    for f in s.files.iter().filter(|f| !f.is_file()) {
        let name = f.file_name().unwrap_or(f.as_os_str()).to_string_lossy();
        errors.push(format!("file missing: {name}"));
    }
    errors.dedup();
    let some = |v: &[String]| v.iter().take(MOST).cloned().collect::<Vec<_>>();
    serde_json::json!({
        "app": app,
        "version": version,
        "at": at,
        "show": s.show,
        "live": s.live,
        "unsaved": s.unsaved,
        "errors": some(&errors),
        "error_count": errors.len(),
        "warnings": some(&s.warnings),
    })
    .to_string()
}

/// Whole or not at all: the agent never reads half a file.
fn write(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_is_missing() {
        let dir = std::env::temp_dir().join(format!("suite-status-{}", std::process::id()));
        let there = dir.join("a.mov");
        write(&there, "x").unwrap();
        let s = State {
            show: Some("Hall".into()),
            files: vec![there, dir.join("gone.mov")],
            ..State::default()
        };
        let file = dir.join("app.json");
        write(&file, &json("Test", "1.0.0", 5, &s)).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["show"], "Hall");
        assert_eq!(v["at"], 5);
        assert_eq!(v["errors"], serde_json::json!(["file missing: gone.mov"]));
        std::fs::remove_dir_all(dir).unwrap();
        // Not started: nothing happens.
        set(s);
        assert!(!on());
    }
}
