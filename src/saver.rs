//! Writes the show file on a thread of its own: flushing to the disk can take a while (a slow or
//! network drive), and the window and the outputs must not wait for it.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

type Job = (PathBuf, String);

/// How writing a file went.
type Written = Result<(), String>;

#[derive(Default)]
pub struct Saver {
    thread: Option<(Sender<Job>, Receiver<Written>)>,
    /// Files handed over and not yet reported back.
    pending: usize,
}

fn write((file, text): &Job) -> Result<(), String> {
    crate::show::write_atomic(file, text.as_bytes()).map_err(|e| format!("{}: {e}", file.display()))
}

impl Saver {
    /// Hand over a file to write; files are written in this order.
    pub fn save(&mut self, file: PathBuf, text: String) {
        if self.thread.is_none() {
            let (tx, jobs) = channel::<Job>();
            let (done, rx) = channel();
            let started = std::thread::Builder::new()
                .name("lantern-save".into())
                .spawn(move || {
                    for job in jobs {
                        if done.send(write(&job)).is_err() {
                            return;
                        }
                    }
                });
            if started.is_ok() {
                self.thread = Some((tx, rx));
            }
        }
        if let Some((tx, _)) = &self.thread {
            if tx.send((file, text)).is_ok() {
                self.pending += 1;
            }
        }
    }

    pub fn busy(&self) -> bool {
        self.pending > 0
    }

    /// What became of the files written since the last call.
    pub fn results(&mut self) -> Vec<Result<(), String>> {
        let Some((_, rx)) = &self.thread else {
            return Vec::new();
        };
        let v: Vec<_> = rx.try_iter().collect();
        self.pending = self.pending.saturating_sub(v.len());
        v
    }

    /// Wait until everything is written (at most `max`); the last problem, if any.
    pub fn finish(&mut self, max: Duration) -> Result<(), String> {
        let until = Instant::now() + max;
        let mut last = Ok(());
        while self.pending > 0 {
            let Some((_, rx)) = &self.thread else { break };
            let left = until.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(r) => {
                    self.pending -= 1;
                    last = r;
                }
                Err(RecvTimeoutError::Timeout) => return Err("The disk does not answer".into()),
                Err(RecvTimeoutError::Disconnected) => {
                    self.pending = 0;
                    self.thread = None;
                }
            }
        }
        last
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn writes_in_order_and_says_what_failed() {
        let dir = std::env::temp_dir().join(format!("lantern-saver-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.lantern");
        let mut s = Saver::default();
        for i in 0..20 {
            s.save(f.clone(), i.to_string());
        }
        assert!(s.busy());
        s.finish(Duration::from_secs(10)).unwrap();
        assert!(!s.busy());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "19");
        s.save(dir.join("no/such/folder/a.lantern"), "x".into());
        assert!(s.finish(Duration::from_secs(10)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
