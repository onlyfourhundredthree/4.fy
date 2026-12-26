//! Settings files are written away from the window, one after the other in the order they were
//! saved. A virus scanner or a backup that holds a file for a moment would otherwise hold the
//! window too, while a song plays and its lyrics move.

use rustify_core::user_data;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Duration;

enum Job {
    Write(PathBuf, Vec<u8>),
    Done(mpsc::Sender<()>),
}

/// `None` when there is no thread for it, and the window writes itself.
static QUEUE: OnceLock<Option<mpsc::Sender<Job>>> = OnceLock::new();
/// Files whose last write failed.
static FAILED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn queue() -> Option<&'static mpsc::Sender<Job>> {
    QUEUE
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new().name("Settings".into()).spawn(move || {
                for job in rx {
                    match job {
                        Job::Write(path, bytes) => put(&path, &bytes),
                        Job::Done(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            });
            spawned.ok().map(|_| tx)
        })
        .as_ref()
}

fn put(path: &Path, bytes: &[u8]) {
    let ok = user_data::write_settings(path, bytes).is_ok();
    let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    failed.retain(|p| p != path);
    if !ok {
        failed.push(path.to_owned())
    }
}

/// Writes `bytes` to `path` soon, after what was saved before.
pub fn write(path: PathBuf, bytes: Vec<u8>) {
    match queue() {
        Some(q) => {
            if let Err(mpsc::SendError(Job::Write(path, bytes))) = q.send(Job::Write(path, bytes)) {
                put(&path, &bytes)
            }
        }
        None => put(&path, &bytes),
    }
}

/// Waits until everything saved so far is written, at most a few seconds.
pub fn flush() {
    let Some(q) = queue() else { return };
    let (tx, rx) = mpsc::channel();
    if q.send(Job::Done(tx)).is_ok() {
        let _ = rx.recv_timeout(Duration::from_secs(5));
    }
}

/// Whether the last write of `path` failed. Only what [`flush`] waited for is known.
pub fn failed(path: &Path) -> bool {
    FAILED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_come_in_order_and_flush_waits_for_them() {
        let dir = std::env::temp_dir().join(format!("fourify-saving-{}", std::process::id()));
        let path = dir.join("settings.json");
        for n in 0..20 {
            write(path.clone(), format!("{{\"n\":{n}}}").into_bytes());
        }
        flush();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"n\":19}");
        assert!(!failed(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_is_known() {
        // A folder cannot be replaced by a file.
        let dir = std::env::temp_dir().join(format!("fourify-saving-dir-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("taken.json")).unwrap();
        let path = dir.join("taken.json");
        write(path.clone(), b"{}".to_vec());
        flush();
        assert!(failed(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
