//! One running player per desktop session. A second launch brings the open
//! window forward instead of creating another copy.
use std::time::{Duration, Instant};

/// Installed copies are called `Fourify.exe`, downloaded ones carry the version
/// and platform in their name.
#[cfg(any(windows, test))]
fn player_file(path: &std::path::Path) -> bool {
    let name = path.to_string_lossy().to_ascii_lowercase();
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    name.strip_suffix(".exe")
        .and_then(|name| name.strip_prefix("fourify"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', ' ', '(', '_', '.']))
        && !name.starts_with("rustify-cli")
}

#[cfg(windows)]
pub use imp::{close_running, hand_over, mark, receive};
pub use imp::Guard;

/// Longer is no link of ours.
const LINK_LEN: usize = 256;

/// Windows starts Fourify as `Fourify.exe --link <link>` for a `fourify://` link. Gives the link of
/// such a start. It takes no other options, whatever else is on the line.
pub fn link_arg(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<String> {
    if args.next()? != "--link" {
        return None;
    }
    let link = args.next().and_then(|a| a.into_string().ok()).unwrap_or_default();
    Some(link.chars().take(LINK_LEN).collect())
}

/// A link this copy was given, until the window takes it.
static LINK: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn keep_link(link: String) {
    *LINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(link);
    crate::tray::wake();
}

pub fn take_link() -> Option<String> {
    LINK.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Whether `link` is one of Spotify's: a `spotify:` link, a page of open.spotify.com, or a short
/// link of the phone app. Its page opens here.
pub fn is_spotify(link: &str) -> bool {
    let link = link.trim();
    link.starts_with("spotify:")
        || link.starts_with("https://open.spotify.com/")
        || rustify_core::short_link::is_short(link)
}

/// Whether `link` is for a Jam: a `fourify:` link, or an invite.
pub fn is_jam(link: &str) -> bool {
    let link = link.trim();
    link.get(..8).is_some_and(|head| head.eq_ignore_ascii_case("fourify:")) || crate::jam::parse_invite(link).is_some()
}

/// Whether `link` is one of stats to compare with, which is also a `fourify:` link.
pub fn is_compare(link: &str) -> bool {
    crate::compare::parse_link(link).is_some()
}

/// The link in what an app shared with Fourify on Android. The Spotify app shares a link alone,
/// a chat may put words, quotes or a dot around it. None when there is no link of Spotify, of
/// stats to compare or of a Jam in it.
#[cfg(any(target_os = "android", test))]
pub fn shared_link(text: &str) -> Option<String> {
    let words = text.split_whitespace().map(|word| word.trim_matches(|c: char| "\"'()<>[]{}“”‘’«».,;!?".contains(c)));
    // An invite is a link only to Fourify, and may also be shared as its code alone.
    let link = words.clone().find(|w| is_spotify(w)).or_else(|| words.clone().find(|w| is_compare(w))).or_else(|| words.clone().find(|w| is_jam(w)));
    let link = link.or_else(|| is_jam(text).then_some(text.trim()))?;
    Some(link.chars().take(LINK_LEN).collect())
}

pub enum Start {
    First(Guard),
    Existing,
}

pub fn acquire(handoff: bool, background: bool) -> Start {
    let deadline = Instant::now() + Duration::from_secs(if handoff { 15 } else { 4 });
    let mut last_focus = None;
    loop {
        if let Some(guard) = imp::try_acquire() {
            return Start::First(guard);
        }
        if background {
            return Start::Existing;
        }
        if !handoff
            && last_focus.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(250))
        {
            last_focus = Some(Instant::now());
            if imp::focus_existing() {
                return Start::Existing;
            }
        }
        if Instant::now() >= deadline {
            return Start::Existing;
        }
        std::thread::sleep(Duration::from_millis(45));
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::{
        ffi::OsString,
        path::{Path, PathBuf},
    };
    use windows::{
        core::{w, BOOL, HSTRING, PCWSTR, PWSTR},
        Win32::{
            Foundation::{
                CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM,
                WAIT_TIMEOUT, WPARAM,
            },
            System::DataExchange::COPYDATASTRUCT,
            System::Threading::{
                AttachThreadInput, CreateMutexW, GetCurrentThreadId, OpenProcess,
                QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                PROCESS_TERMINATE,
            },
            UI::WindowsAndMessaging::{
                BringWindowToTop, EnumWindows, GetForegroundWindow, GetPropW, GetWindowTextW,
                GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW,
                SendMessageTimeoutW, SetForegroundWindow, SetPropW, ShowWindow,
                SwitchToThisWindow, SMTO_ABORTIFHUNG, SW_RESTORE, SW_SHOW, WM_CLOSE, WM_COPYDATA,
            },
        },
    };

    const MUTEX: &str = "Local\\Fourify.Player.v1";
    /// Set on the window of the player, whatever its file is called.
    const MARK: PCWSTR = w!("Fourify.Player.v1");

    pub struct Guard(Option<HANDLE>);

    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(handle) = self.0.take() {
                unsafe {
                    let _ = CloseHandle(handle);
                }
            }
        }
    }

    pub fn try_acquire() -> Option<Guard> {
        let name = HSTRING::from(MUTEX);
        unsafe {
            match CreateMutexW(None, false, &name) {
                Ok(handle) => {
                    if GetLastError() == ERROR_ALREADY_EXISTS {
                        let _ = CloseHandle(handle);
                        None
                    } else {
                        Some(Guard(Some(handle)))
                    }
                }
                Err(_) => Some(Guard(None)),
            }
        }
    }

    /// Lets other copies know the window of this one.
    pub fn mark(hwnd: isize) {
        let _ = unsafe { SetPropW(HWND(hwnd as _), MARK, Some(HANDLE(1 as _))) };
    }

    struct Search {
        visible: bool,
        found: Vec<HWND>,
    }

    /// Whether a program is a copy of Fourify. A window title is not enough: a
    /// folder or a web page called "Fourify" has the same one.
    fn is_player(pid: u32) -> bool {
        // Copies older than the mark. One may have been given any name, but starts from the same file.
        let same = |path: &Path| {
            std::env::current_exe().is_ok_and(|own| normalized(&own) == normalized(path))
        };
        pid == std::process::id()
            || process_path(pid).is_some_and(|path| super::player_file(&path) || same(&path))
    }

    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
        let search = &mut *(lp.0 as *mut Search);
        if search.visible && !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut text = [0u16; 64];
        let len = GetWindowTextW(hwnd, &mut text);
        if len > 0
            && String::from_utf16_lossy(&text[..len as usize]) == "Fourify"
            && (!GetPropW(hwnd, MARK).is_invalid() || is_player(window_pid(hwnd)))
            && !search.found.contains(&hwnd)
        {
            search.found.push(hwnd);
        }
        BOOL(1)
    }

    fn player_windows(visible: bool) -> Vec<HWND> {
        let mut search = Search {
            visible,
            found: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(
                Some(collect),
                LPARAM((&mut search as *mut Search).cast::<std::ffi::c_void>() as isize),
            );
        }
        search.found
    }

    fn window_pid(hwnd: HWND) -> u32 {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        pid
    }

    pub fn focus_existing() -> bool {
        player_windows(false).into_iter().any(bring_to_front)
    }

    /// Tells the window of another copy that what it is given is a link.
    const LINK_DATA: usize = 0x4C4E_4B31;

    /// Gives a link to the open copy. Its window may not be there yet, so it is asked for a while.
    pub fn hand_over(link: &str) {
        let data = COPYDATASTRUCT {
            dwData: LINK_DATA,
            cbData: link.len() as u32,
            lpData: link.as_ptr() as *mut _,
        };
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            for hwnd in player_windows(false) {
                let mut taken = 0;
                unsafe {
                    SendMessageTimeoutW(
                        hwnd,
                        WM_COPYDATA,
                        WPARAM(0),
                        LPARAM(&data as *const COPYDATASTRUCT as isize),
                        SMTO_ABORTIFHUNG,
                        1000,
                        Some(&mut taken),
                    );
                }
                if taken == 1 {
                    return;
                }
            }
            if Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Keeps the link another copy gave, and tells whether it was one.
    ///
    /// # Safety
    /// `lp` is that of a `WM_COPYDATA` the window is handling.
    pub unsafe fn receive(lp: isize) -> bool {
        let data = &*(lp as *const COPYDATASTRUCT);
        let len = data.cbData as usize;
        if data.dwData != LINK_DATA || len > 4 * super::LINK_LEN || len > 0 && data.lpData.is_null() {
            return false;
        }
        let bytes = if len == 0 { &[][..] } else { std::slice::from_raw_parts(data.lpData as *const u8, len) };
        let Ok(link) = std::str::from_utf8(bytes) else { return false };
        super::keep_link(link.chars().take(super::LINK_LEN).collect());
        true
    }

    fn bring_to_front(hwnd: HWND) -> bool {
        unsafe {
            // Only the open copy can bring its window back from the tray. If we show
            // it from here, winit still counts it as hidden and hides it again on the
            // next change of the window state.
            if !IsWindowVisible(hwnd).as_bool() && crate::tray::request_show(hwnd.0 as isize) {
                // Shown by the open copy.
            } else if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let foreground = GetForegroundWindow();
            let current = GetCurrentThreadId();
            let foreground_thread = if foreground.0.is_null() {
                0
            } else {
                GetWindowThreadProcessId(foreground, None)
            };
            let attached = foreground_thread != 0
                && foreground_thread != current
                && AttachThreadInput(current, foreground_thread, true).as_bool();
            let _ = BringWindowToTop(hwnd);
            let raised = SetForegroundWindow(hwnd).as_bool();
            if attached {
                let _ = AttachThreadInput(current, foreground_thread, false);
            }
            if !raised {
                SwitchToThisWindow(hwnd, true);
            }
            raised || GetForegroundWindow() == hwnd
        }
    }

    fn process_path(pid: u32) -> Option<PathBuf> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let mut buffer = [0u16; 32768];
        let mut len = buffer.len() as u32;
        let result = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut len,
            )
        };
        unsafe {
            let _ = CloseHandle(handle);
        }
        result.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &buffer[..len as usize],
        )))
    }

    fn normalized(path: &Path) -> String {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut text: OsString = path.into_os_string();
        let value = text.to_string_lossy();
        let value = value.strip_prefix(r"\\?\").unwrap_or(&value).to_string();
        text = OsString::from(value);
        text.to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase()
    }

    /// Closes running Fourify windows gracefully so they save playback first.
    /// `target` limits the gesture to processes started from that executable.
    pub fn close_running(target: Option<&Path>) -> Result<usize, String> {
        let windows = player_windows(false);
        let own = std::process::id();
        let mut selected: Vec<u32> = Vec::new();
        for &hwnd in &windows {
            let pid = window_pid(hwnd);
            if pid == 0 || pid == own || selected.contains(&pid) {
                continue;
            }
            if let Some(target) = target {
                if !process_path(pid).is_some_and(|path| normalized(&path) == normalized(target)) {
                    continue;
                }
            }
            selected.push(pid);
        }
        if selected.is_empty() {
            return Ok(0);
        }
        let mut processes = Vec::new();
        for &pid in &selected {
            if let Ok(handle) = unsafe {
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid,
                )
            } {
                processes.push((pid, handle));
            }
        }
        for &hwnd in &windows {
            if selected.contains(&window_pid(hwnd)) {
                crate::tray::request_quit(hwnd.0 as isize);
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
        let alive = |handle: HANDLE| unsafe { WaitForSingleObject(handle, 0) == WAIT_TIMEOUT };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if processes.iter().all(|(_, handle)| !alive(*handle)) {
                break;
            }
            if Instant::now() >= deadline {
                for (_, handle) in &processes {
                    if alive(*handle) {
                        unsafe {
                            let _ = TerminateProcess(*handle, 1);
                        }
                    }
                }
                let until = Instant::now() + Duration::from_secs(2);
                while Instant::now() < until && processes.iter().any(|(_, handle)| alive(*handle)) {
                    std::thread::sleep(Duration::from_millis(30));
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let failed = processes.iter().any(|(_, handle)| alive(*handle))
            || player_windows(false)
                .into_iter()
                .any(|hwnd| selected.contains(&window_pid(hwnd)));
        for (_, handle) in processes {
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
        if failed {
            Err(crate::i18n::tr("Couldn’t close the open Fourify window.").into())
        } else {
            Ok(selected.len())
        }
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::{
        fs::{File, OpenOptions, TryLockError},
        path::PathBuf,
        process::Command,
    };

    pub struct Guard {
        _file: Option<File>,
    }

    fn lock_path() -> PathBuf {
        crate::user_data::data_dir().join("instance.lock")
    }

    pub fn try_acquire() -> Option<Guard> {
        let path = lock_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = match OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(e) => {
                // Without the file nobody can hold the lock. Starting beats
                // waiting for a player that may not exist and then giving up.
                eprintln!("cannot open {}: {e}", path.display());
                return Some(Guard { _file: None });
            }
        };
        match file.try_lock() {
            Ok(()) | Err(TryLockError::Error(_)) => Some(Guard { _file: Some(file) }),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    pub fn focus_existing() -> bool {
        #[cfg(target_os = "macos")]
        {
            return Command::new("osascript")
                .args(["-e", r#"tell application "Fourify" to activate"#])
                .output()
                .is_ok_and(|out| out.status.success());
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            #[cfg(target_os = "linux")]
            if crate::tray::raise_running() {
                return true;
            }
            for (bin, args) in [
                ("wmctrl", vec!["-a", "Fourify"]),
                (
                    "xdotool",
                    vec![
                        "search",
                        "--onlyvisible",
                        "--name",
                        "^Fourify$",
                        "windowactivate",
                        "--sync",
                    ],
                ),
            ] {
                if Command::new(bin)
                    .args(args)
                    .output()
                    .is_ok_and(|out| out.status.success())
                {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use super::*;

    pub struct Guard;

    pub fn try_acquire() -> Option<Guard> {
        Some(Guard)
    }

    pub fn focus_existing() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{is_compare, is_jam, is_spotify, link_arg, player_file, shared_link};
    use std::path::Path;

    #[test]
    fn links_go_where_they_belong() {
        for link in [
            "spotify:track:4uLU6hMCjMI75M1A2tKUQC",
            "spotify:",
            "https://open.spotify.com/album/1A2GTWGtFfWp7KSQTwWOyo?si=abc",
            "https://spotify.link/ZbDXcOK1oDb",
            " spotify.link/ZbDXcOK1oDb ",
        ] {
            assert!(is_spotify(link) && !is_jam(link), "{link}");
        }
        let code = crate::jam::code(iroh::SecretKey::generate().public());
        for link in [format!("fourify://jam/{code}/"), "FOURIFY://jam/x".into(), crate::jam::link(&code), code.clone()] {
            assert!(is_jam(&link) && !is_spotify(&link), "{link}");
        }
        for link in ["", "hello", "https://example.com/track/1", "http://open.spotify.com.evil.example/track/1"] {
            assert!(!is_spotify(link) && !is_jam(link) && !is_compare(link), "{link}");
        }
        // Stats to compare, which the window looks for before a Jam.
        let compare = crate::compare::link("AAAAAAAAAAAAAAAA", &[7; 32]);
        let opened = format!("fourify://compare/{}", &compare["https://jam.4cord.com/#vs.".len()..]);
        for link in [&compare, &opened] {
            assert!(is_compare(link) && !is_spotify(link), "{link}");
        }
        assert!(!is_compare(&crate::jam::link(&code)));
    }

    #[test]
    fn a_shared_text_gives_its_link() {
        let track = "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC?si=1f2e";
        assert_eq!(shared_link(track).as_deref(), Some(track), "what the Spotify app shares");
        assert_eq!(shared_link(&format!("Bunu dinle: {track}")).as_deref(), Some(track));
        assert_eq!(shared_link(&format!("Dinle ({track}).")).as_deref(), Some(track), "in a sentence");
        assert_eq!(shared_link(&format!("“{track}”, harika!")).as_deref(), Some(track));
        assert_eq!(
            shared_link("Check this out https://spotify.link/ZbDXcOK1oDb\nnice").as_deref(),
            Some("https://spotify.link/ZbDXcOK1oDb"),
            "a short link"
        );
        assert_eq!(shared_link("spotify:album:1A2GTWGtFfWp7KSQTwWOyo").as_deref(), Some("spotify:album:1A2GTWGtFfWp7KSQTwWOyo"));
        // A Spotify link wins over a word that only looks like an invite.
        let code = crate::jam::code(iroh::SecretKey::generate().public());
        assert_eq!(shared_link(&format!("{code} {track}")).as_deref(), Some(track));
        let invite = crate::jam::link(&code);
        assert_eq!(shared_link(&format!("Jam'e gel: {invite}")).as_deref(), Some(invite.as_str()));
        assert_eq!(shared_link(&format!("{} {}", &code[..20], &code[20..])).as_deref(), Some(&*format!("{} {}", &code[..20], &code[20..])), "a code split over lines");
        for text in ["", "   ", "merhaba nasılsın", "https://example.com/a", "https://www.youtube.com/watch?v=dQw4w9WgXcQ"] {
            assert_eq!(shared_link(text), None, "{text}");
        }
        // A link of stats to compare, as Fourify shares it from a phone, in a sentence.
        let compare = crate::compare::link("AbC-_dEfGhIjKlMn", &[200; 32]);
        assert_eq!(shared_link(&format!("Fourify'da ne dinlediğimizi karşılaştıralım: {compare}")).as_deref(), Some(compare.as_str()));
        assert_eq!(shared_link(&format!("({compare}).")).as_deref(), Some(compare.as_str()));
        assert_eq!(shared_link(&format!("{track}{}", "a".repeat(1000))).map(|l| l.chars().count()), Some(256));
    }

    #[test]
    fn a_link_start_takes_nothing_else() {
        let args = |a: &[&str]| a.iter().map(std::ffi::OsString::from).collect::<Vec<_>>().into_iter();
        assert_eq!(link_arg(args(&["--link", "fourify://jam/abc/"])).as_deref(), Some("fourify://jam/abc/"));
        // What a link that broke out of its quotes would pass.
        assert_eq!(link_arg(args(&["--link", "fourify://jam/x", "--replace-instance"])).as_deref(), Some("fourify://jam/x"));
        assert_eq!(link_arg(args(&["--link"])).as_deref(), Some(""));
        assert_eq!(link_arg(args(&["--autostart", "--link", "fourify://jam/x"])), None);
        assert_eq!(link_arg(args(&[])), None);
        assert_eq!(link_arg(args(&["--link", &"a".repeat(1000)])).map(|l| l.len()), Some(256));
    }

    #[test]
    fn only_rustify_programs_count_as_the_player() {
        for path in [
            r"C:\Users\a\AppData\Local\Programs\Fourify\Fourify.exe",
            r"C:\Users\a\Downloads\Fourify-0.1.7-windows-x86_64.exe",
            r"C:\Users\a\Downloads\Fourify-0.1.7-windows-x86_64 (1).exe",
        ] {
            assert!(player_file(Path::new(path)), "{path}");
        }
        for path in [
            r"C:\Windows\explorer.exe",
            r"C:\Program Files\Fourify\chrome.exe",
            r"C:\tools\rustify-cli.exe",
            r"C:\tools\Fourifying.exe",
            r"C:\tools\Rustify.exe",
            r"C:\tools\Fourify",
        ] {
            assert!(!player_file(Path::new(path)), "{path}");
        }
    }
}
