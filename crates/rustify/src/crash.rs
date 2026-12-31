//! A log of crashes, `crash.log` in the data folder. Android has a file of its own for them, see
//! `android.rs`.
use crate::model::civil_from_days;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// A longer log starts anew.
const LONGEST: u64 = 128 * 1024;

/// The log of crashes, open from the start: after some crashes nothing can be allocated any more.
static LOG: OnceLock<File> = OnceLock::new();

/// Writes down every panic from now on, and on Windows also a crash below Rust, such as one in the
/// driver of the graphics card. Not every panic ends the app: those over a damaged song are caught.
pub fn keep(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join("crash.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LONGEST) {
        let _ = std::fs::remove_file(&path);
    }
    let Ok(file) = File::options().create(true).append(true).open(path) else { return };
    let _ = LOG.set(file);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let place = info.location().map_or("?".into(), |l| format!("{}:{}", l.file(), l.line()));
        let why = info.payload_as_str().unwrap_or("?").replace(['\r', '\n'], " ");
        write(&format!("{} | {place} | {why}", thread.name().unwrap_or("?")));
        before(info)
    }));
    #[cfg(windows)]
    native::watch()
}

/// Adds a line that begins with the time and the version: `2026-12-31 15:08:03 UTC | 0.2.28 | …`.
/// Allocates nothing.
fn write(line: &str) {
    let Some(mut file) = LOG.get() else { return };
    let mut buffer = [0u8; 1024];
    let mut rest = &mut buffer[..];
    let _ = write!(rest, "{} | {} | {line}", Utc(SystemTime::now()), crate::updater::CURRENT_VERSION);
    // A long message loses its end, not the end of the line.
    let used = (1024 - rest.len()).min(1023);
    buffer[used] = b'\n';
    let _ = file.write_all(&buffer[..=used]);
}

struct Utc(SystemTime);

impl std::fmt::Display for Utc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let secs = self.0.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let ((y, m, d), t) = (civil_from_days((secs / 86_400) as i64), secs % 86_400);
        write!(f, "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", t / 3600, t / 60 % 60, t % 60)
    }
}

/// The last crash in the log below `dir`: when, in which version and where, without its message,
/// which may name files.
pub fn last(dir: &Path) -> Option<String> {
    let log = std::fs::read(dir.join("crash.log")).ok()?;
    let log = String::from_utf8_lossy(&log);
    let line = log.lines().rev().find(|l| l.matches(" | ").count() >= 3)?;
    let mut parts = line.split(" | ");
    let (time, version, thread, place) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    Some(format!("{time}, version {version}, thread {thread}, {}", short(place)))
}

/// A place in the code without the folders of the computer that built it.
fn short(place: &str) -> String {
    let place = format!("/{}", place.replace('\\', "/"));
    let start = ["/crates/", "/vendor/", "/library/"].iter().find_map(|d| place.find(d));
    // Another library: its folder is named after it and its version.
    let start = start.or_else(|| place.rfind("/src/").and_then(|i| place[..i].rfind('/')));
    place[start.unwrap_or(0) + 1..].into()
}

#[cfg(windows)]
mod native {
    use super::write;
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
    use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};
    use windows::Win32::System::Threading::GetCurrentThreadId;

    pub fn watch() {
        // SAFETY: the function stays for as long as the process does.
        unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
    }

    /// Windows calls it on the thread that crashed, before it ends the process. The heap may be
    /// broken or locked, so nothing here allocates.
    unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows hands over valid pointers, or none.
        if let Some(record) = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) } {
            let mut line = Line::default();
            describe(&mut line, record.ExceptionCode.0 as u32, record.ExceptionAddress);
            write(line.text())
        }
        // EXCEPTION_CONTINUE_SEARCH: Windows goes on as if nobody had looked.
        0
    }

    /// `12345 | nvoglv64.dll+0x1234 | exception 0xC0000005`
    pub fn describe(line: &mut Line, code: u32, address: *mut c_void) {
        use std::fmt::Write;
        let mut module = HMODULE::default();
        let mut path = [0u16; 512];
        // SAFETY: with this flag the name is any address in the module, and it is only looked up.
        let found = unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR(address as *const u16), &mut module) };
        // SAFETY: the buffer is as long as it says.
        let long = if found.is_ok() { unsafe { GetModuleFileNameW(Some(module), &mut path) as usize } } else { 0 };
        let path = &path[..long.min(path.len())];
        let file = path.rsplit(|c| *c == u16::from(b'\\')).next().unwrap_or_default();
        // SAFETY: only asks for a number.
        let _ = write!(line, "{} | ", unsafe { GetCurrentThreadId() });
        for c in char::decode_utf16(file.iter().copied()) {
            let _ = line.write_char(c.unwrap_or('?'));
        }
        let _ = write!(line, "+{:#x} | exception {code:#010X}", (address as usize).wrapping_sub(module.0 as usize));
    }

    /// Text without the heap. What does not fit is left out.
    pub struct Line([u8; 256], usize);

    impl Default for Line {
        fn default() -> Self {
            Self([0; 256], 0)
        }
    }

    impl Line {
        pub fn text(&self) -> &str {
            std::str::from_utf8(&self.0[..self.1]).unwrap_or("?")
        }
    }

    impl std::fmt::Write for Line {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            for c in s.chars() {
                if self.1 + c.len_utf8() > self.0.len() {
                    break;
                }
                self.1 += c.encode_utf8(&mut self.0[self.1..]).len()
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_crash_is_read_back_without_its_message() {
        let dir = std::env::temp_dir().join(format!("fourify-crash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(last(&dir), None);
        let log = "2026-12-30 10:00:00 UTC | 0.2.27 | main | crates\\rustify\\src\\pages.rs:12 | old\n\
                   2026-12-31 15:08:03 UTC | 0.2.28 | main | C:\\Users\\toji\\.cargo\\registry\\src\\index.crates.io-1949\\wgpu-27.0.1\\src\\api\\queue.rs:7 | C:\\Users\\toji\\Secret.flac | gone\n\
                   half a li";
        std::fs::write(dir.join("crash.log"), log).unwrap();
        assert_eq!(last(&dir).unwrap(), "2026-12-31 15:08:03 UTC, version 0.2.28, thread main, wgpu-27.0.1/src/api/queue.rs:7");
        assert_eq!(short("D:\\a\\4.fy\\4.fy\\vendor\\rust-glass\\src\\gpu.rs:3"), "vendor/rust-glass/src/gpu.rs:3");
        assert_eq!(short("crates\\rustify\\src\\lib.rs:3"), "crates/rustify/src/lib.rs:3");
        assert_eq!(short("nvoglv64.dll+0x1234"), "nvoglv64.dll+0x1234");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_time_reads_like_one() {
        assert_eq!(Utc(UNIX_EPOCH + Duration::from_secs(1_798_729_683)).to_string(), "2026-12-31 15:08:03 UTC");
    }

    /// Starts this test once more as a process of its own, which crashes.
    #[cfg(windows)]
    #[test]
    fn a_real_crash_is_written_down() {
        use windows::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_NOGPFAULTERRORBOX};
        const DIR: &str = "FOURIFY_TEST_CRASH";
        if let Some(dir) = std::env::var_os(DIR) {
            // SAFETY: only keeps Windows from reporting this crash.
            unsafe { SetErrorMode(SEM_NOGPFAULTERRORBOX) };
            keep(Path::new(&dir));
            let _ = std::thread::Builder::new().name("worker".into()).spawn(|| panic!("two\nlines")).unwrap().join();
            // SAFETY: none, nothing is there to write to.
            unsafe { std::ptr::without_provenance_mut::<u8>(16).write_volatile(1) };
            return;
        }
        let dir = std::env::temp_dir().join(format!("fourify-real-crash-{}", std::process::id()));
        let ended = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash::tests::a_real_crash_is_written_down"])
            .env(DIR, &dir)
            .output()
            .unwrap();
        let log = std::fs::read_to_string(dir.join("crash.log")).unwrap();
        let last = last(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(ended.status.code(), Some(0xC000_0005_u32 as i32), "it still ends as any crash does");
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 2, "{log}");
        assert!(lines[0].contains(" | worker | ") && lines[0].ends_with(" | two lines"), "{log}");
        assert!(lines[1].contains(".exe+0x") && lines[1].ends_with(" | exception 0xC0000005"), "{log}");
        assert!(last.contains(".exe+0x") && !last.contains('\\'), "{last}");
    }
    #[cfg(windows)]
    #[test]
    fn a_crash_below_rust_names_its_module() {
        let mut line = native::Line::default();
        native::describe(&mut line, 0xC000_0005, native::describe as *mut std::ffi::c_void);
        let text = line.text();
        assert!(text.contains(".exe+0x") && text.ends_with(" | exception 0xC0000005"), "{text}");
        let mut line = native::Line::default();
        native::describe(&mut line, 0xC000_0005, std::ptr::null_mut());
        assert!(line.text().ends_with(" | +0x0 | exception 0xC0000005"), "{}", line.text());
    }
}
