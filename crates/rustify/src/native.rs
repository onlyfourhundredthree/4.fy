//! Native platform services: the folder and image pickers.
//! Windows uses the shell dialog; other desktops use their own dialogs, Android its chooser.
#[cfg(windows)]
use windows::Win32::{System::Com::*, UI::Shell::*};

/// Every track needs a few short-lived buffers of many megabytes. After the
/// first ones glibc raises its mmap threshold and serves the rest from
/// per-thread arenas, which rarely shrink. A fixed threshold keeps large
/// buffers in their own mappings, returned to the system when freed.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn tune_allocator() {
    extern "C" {
        fn mallopt(param: i32, value: i32) -> i32;
    }
    const M_MMAP_THRESHOLD: i32 = -3;
    unsafe {
        mallopt(M_MMAP_THRESHOLD, 1 << 20);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn tune_allocator() {}

/// Whether there is a program that shows a file dialog. Only Linux has none of its own.
pub fn can_pick() -> bool {
    !cfg!(target_os = "linux")
        || std::env::var_os("PATH").is_some_and(|dirs| {
            std::env::split_paths(&dirs).any(|d| d.join("zenity").is_file() || d.join("kdialog").is_file())
        })
}

/// The path a file dialog has printed. A name can end with a space, or even with an empty line.
#[cfg(not(any(windows, target_os = "android")))]
fn printed(out: &[u8]) -> Option<String> {
    let out = String::from_utf8_lossy(out);
    let path = out.strip_suffix('\n').unwrap_or(&out);
    (!path.is_empty()).then(|| path.to_owned())
}

/// Android's own chooser, which hands over copies of the songs: it gives no paths.
#[cfg(target_os = "android")]
pub fn pick_songs() -> Vec<String> {
    crate::android::pick(crate::android::Pick::Songs)
}

#[cfg(target_os = "android")]
pub fn pick_image() -> Option<String> {
    crate::android::pick(crate::android::Pick::Image).into_iter().next()
}

/// Android saves downloaded songs in one folder, `offline::PHONE_FOLDER`, so nothing asks for one.
#[cfg(target_os = "android")]
pub fn pick_folder() -> Option<String> {
    None
}

#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
fn dialog(zenity: &[&str], kdialog: &[&str]) -> Option<String> {
    for (bin, args) in [("zenity", zenity), ("kdialog", kdialog)] {
        let Ok(out) = std::process::Command::new(bin).args(args).output() else {
            continue;
        };
        match out.status.code() {
            Some(0) => return printed(&out.stdout),
            // Closed without a choice, so the other one has nothing to ask.
            Some(1) => return None,
            _ => {}
        }
    }
    None
}

#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
pub fn pick_folder() -> Option<String> {
    dialog(&["--file-selection", "--directory"], &["--getexistingdirectory", "."])
}

/// The patterns of the audio files Fourify plays, for the file dialogs.
#[cfg(not(any(windows, target_os = "android")))]
fn audio_patterns() -> String {
    ["mp3", "m4a", "aac", "flac", "ogg", "oga", "wav"].map(|e| format!("*.{e} *.{}", e.to_uppercase())).join(" ")
}

/// The paths a dialog printed one to a line.
#[cfg(not(any(windows, target_os = "android")))]
fn lines(out: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(out).lines().filter(|l| !l.is_empty()).map(str::to_owned).collect()
}

#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
pub fn pick_songs() -> Vec<String> {
    let (filter, patterns) = (format!("--file-filter={} | {}", crate::i18n::tr("Audio files"), audio_patterns()), audio_patterns());
    let zenity: [&str; 4] = ["--file-selection", "--multiple", "--separator=\n", filter.as_str()];
    let kdialog: [&str; 5] = ["--getopenfilename", ".", patterns.as_str(), "--multiple", "--separate-output"];
    for (bin, args) in [("zenity", &zenity[..]), ("kdialog", &kdialog[..])] {
        let Ok(out) = std::process::Command::new(bin).args(args).output() else {
            continue;
        };
        match out.status.code() {
            Some(0) => return lines(&out.stdout),
            Some(1) => return Vec::new(),
            _ => {}
        }
    }
    Vec::new()
}

#[cfg(target_os = "macos")]
pub fn pick_songs() -> Vec<String> {
    use std::process::Command;
    let script = format!(
        r#"set picked to choose file with prompt "{}" of type {{"public.audio"}} with multiple selections allowed
set out to ""
repeat with f in picked
set out to out & POSIX path of f & linefeed
end repeat
return out"#,
        crate::i18n::tr("Choose songs")
    );
    let Ok(out) = Command::new("osascript").args(["-e", script.as_str()]).output() else {
        return Vec::new();
    };
    if out.status.success() { lines(&out.stdout) } else { Vec::new() }
}

/// Asks for audio files, as many as wanted. Nothing when the dialog was closed.
#[cfg(windows)]
pub fn pick_songs() -> Vec<String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    std::thread::spawn(|| unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apt = Apartment;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST)
            .ok()?;
        let (audio, all) = (HSTRING::from(crate::i18n::tr("Audio files")), HSTRING::from(crate::i18n::tr("All files")));
        let (audio_spec, all_spec) = (HSTRING::from("*.mp3;*.m4a;*.aac;*.flac;*.ogg;*.oga;*.wav"), HSTRING::from("*.*"));
        let types = [
            COMDLG_FILTERSPEC { pszName: PCWSTR(audio.as_ptr()), pszSpec: PCWSTR(audio_spec.as_ptr()) },
            COMDLG_FILTERSPEC { pszName: PCWSTR(all.as_ptr()), pszSpec: PCWSTR(all_spec.as_ptr()) },
        ];
        dialog.SetFileTypes(&types).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(crate::i18n::tr("Choose songs")));
        dialog.Show(None).ok()?;
        let items = dialog.GetResults().ok()?;
        let mut paths = Vec::new();
        for i in 0..items.GetCount().ok()? {
            let Ok(path) = items.GetItemAt(i).and_then(|item| item.GetDisplayName(SIGDN_FILESYSPATH)) else {
                continue;
            };
            if let Ok(text) = path.to_string() {
                paths.push(text)
            }
            CoTaskMemFree(Some(path.0.cast()));
        }
        Some(paths)
    })
    .join()
    .ok()
    .flatten()
    .unwrap_or_default()
}

#[cfg(target_os = "macos")]
pub fn pick_folder() -> Option<String> {
    use std::process::Command;
    let script = format!(
        r#"POSIX path of (choose folder with prompt "{}")"#,
        crate::i18n::tr("Choose a music folder")
    );
    let out = Command::new("osascript")
        .args(["-e", script.as_str()])
        .output()
        .ok()?;
    out.status.success().then(|| printed(&out.stdout))?
}

/// IANA name of the time zone set in Windows.
#[cfg(windows)]
pub fn time_zone() -> Option<String> {
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    // `load_home` runs on a worker thread, which WinRT needs initialized.
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let calendar = windows::Globalization::Calendar::new().ok()?;
    Some(calendar.GetTimeZone().ok()?.to_string())
}

#[cfg(windows)]
struct Apartment;
#[cfg(windows)]
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

#[cfg(windows)]
pub fn pick_folder() -> Option<String> {
    pick_folder_over(0)
}

/// Shows the dialog above the window `owner`, which has to keep handling messages meanwhile.
#[cfg(windows)]
pub fn pick_folder_over(owner: isize) -> Option<String> {
    // A fresh STA avoids inheriting a media worker's MTA.
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apt = Apartment;
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
            .ok()?;
        let owner = windows::Win32::Foundation::HWND(owner as _);
        dialog.Show((!owner.is_invalid()).then_some(owner)).ok()?;
        let path = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        text
    })
    .join()
    .ok()
    .flatten()
}

#[cfg(windows)]
pub fn pick_image() -> Option<String> {
    std::thread::spawn(|| unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apt = Apartment;
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST)
            .ok()?;
        dialog.Show(None).ok()?;
        let path = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        text
    })
    .join()
    .ok()
    .flatten()
}

#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
pub fn pick_image() -> Option<String> {
    dialog(
        &["--file-selection", "--file-filter=Images | *.png *.jpg *.jpeg"],
        &["--getopenfilename", ".", "*.png *.jpg *.jpeg"],
    )
}

#[cfg(target_os = "macos")]
pub fn pick_image() -> Option<String> {
    use std::process::Command;
    let script = r#"POSIX path of (choose file with prompt "Choose cover image")"#;
    let out = Command::new("osascript")
        .args(["-e", script])
        .output()
        .ok()?;
    out.status.success().then(|| printed(&out.stdout))?
}

#[cfg(all(test, not(windows)))]
#[test]
fn a_picked_path_keeps_its_spaces() {
    assert_eq!(printed(b"/music/Album \n").as_deref(), Some("/music/Album "));
    assert_eq!(printed(b"\n"), None);
}
