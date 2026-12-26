//! Gives memory back to Windows while nobody looks at the window.

use std::sync::atomic::{AtomicU32, Ordering};

/// Minimized updates since the window was last drawn.
static HIDDEN_TICKS: AtomicU32 = AtomicU32::new(0);
/// About five seconds of the usual minimized interval, so a quick look at the tray does not trim.
const SETTLE_TICKS: u32 = 12;

/// The window was drawn, so it is in use again.
pub fn shown() {
    HIDDEN_TICKS.store(0, Ordering::Relaxed);
}

/// The pictures and what frames are drawn with were let go, and less is used than at the last
/// trim. Once that has settled too, the working set is trimmed again.
pub fn released() {
    HIDDEN_TICKS.store(0, Ordering::Relaxed);
}

/// Called on every minimized update. Once the window has been away for a while, the pages that
/// nothing touches go back to Windows. What playback needs comes back as soon as it reads it,
/// mostly from the standby list without touching the disk.
pub fn hidden_tick() {
    if settled(&HIDDEN_TICKS) {
        trim();
    }
}

/// Counts one more tick, and says whether this is the one to trim at.
fn settled(ticks: &AtomicU32) -> bool {
    ticks.fetch_add(1, Ordering::Relaxed).saturating_add(1) == SETTLE_TICKS
}

#[cfg(windows)]
fn trim() {
    use windows::Win32::System::{ProcessStatus::K32EmptyWorkingSet, Threading::GetCurrentProcess};
    // SAFETY: the pseudo handle of the current process is always valid.
    let _ = unsafe { K32EmptyWorkingSet(GetCurrentProcess()) };
}

#[cfg(not(windows))]
fn trim() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_once_after_the_window_has_been_away_a_while() {
        let ticks = AtomicU32::new(0);
        let trims: Vec<u32> = (1..=SETTLE_TICKS * 3).filter(|_| settled(&ticks)).collect();
        assert_eq!(trims.len(), 1);
        ticks.store(0, Ordering::Relaxed);
        assert_eq!((1..=SETTLE_TICKS).filter(|_| settled(&ticks)).count(), 1);
    }
}
