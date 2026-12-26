//! Native platform services: folder picker and Canvas frame decoding.
//! Windows uses shell/Media Foundation; other desktops use desktop dialogs and
//! the cross-platform Canvas decoder (`canvas_codec`).
#[cfg(windows)]
use super::worker::{FPS, VH, VW};
#[cfg(windows)]
use super::Arc;
#[cfg(windows)]
use windows::{
    core::Interface,
    Win32::{Media::MediaFoundation::*, System::Com::*, UI::Shell::*},
};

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
#[cfg(not(windows))]
fn printed(out: &[u8]) -> Option<String> {
    let out = String::from_utf8_lossy(out);
    let path = out.strip_suffix('\n').unwrap_or(&out);
    (!path.is_empty()).then(|| path.to_owned())
}

#[cfg(all(not(windows), not(target_os = "macos")))]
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

#[cfg(all(not(windows), not(target_os = "macos")))]
pub fn pick_folder() -> Option<String> {
    dialog(&["--file-selection", "--directory"], &["--getexistingdirectory", "."])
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

#[cfg(not(windows))]
pub fn decode_canvas(bytes: Vec<u8>) -> Option<super::canvas_frame::Frames> {
    use super::worker::{FPS, VH, VW};
    super::canvas_codec::decode(&bytes, VW as usize, VH as usize, FPS)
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
struct Media;
#[cfg(windows)]
impl Drop for Media {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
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

#[cfg(all(not(windows), not(target_os = "macos")))]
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

#[cfg(windows)]
pub fn decode_canvas(bytes: Vec<u8>) -> Option<super::canvas_frame::Frames> {
    // The source is an in-memory Canvas MP4, never an episode video or URL.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _apt = Apartment;
        MFStartup(MF_VERSION, MFSTARTUP_FULL).ok()?;
        let _mf = Media;
        let mem = SHCreateMemStream(Some(&bytes))?;
        let stream = MFCreateMFByteStreamOnStream(&mem).ok()?;
        let reader = MFCreateSourceReaderFromByteStream(&stream, None).ok()?;
        let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mt = MFCreateMediaType().ok()?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok()?;
        mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).ok()?;
        reader.SetCurrentMediaType(video, None, &mt).ok()?;
        let dims = reader
            .GetCurrentMediaType(video)
            .ok()?
            .GetUINT64(&MF_MT_FRAME_SIZE)
            .ok()?;
        let (w, h) = ((dims >> 32) as usize, dims as u32 as usize);
        if !(2..=4096).contains(&w) || !(2..=4096).contains(&h) || w % 2 != 0 || h % 2 != 0 {
            return None;
        }
        let mut tmp = vec![0; w * h * 3 / 2];
        let mut frames = Vec::new();
        let mut origin = None;
        for _ in 0..900 {
            let (mut flags, mut ts, mut sample) = (0, 0, None);
            reader
                .ReadSample(
                    video,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut sample),
                )
                .ok()?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 || frames.len() >= 180 {
                break;
            }
            let Some(s) = sample else { continue };
            let elapsed = ts.saturating_sub(*origin.get_or_insert(ts)) as f64 / 10_000_000.;
            let index = (elapsed * FPS).round() as usize;
            if index < frames.len() {
                continue;
            }
            let buf = s.ConvertToContiguousBuffer().ok()?;
            let plane = buf.cast::<IMF2DBuffer>().ok();
            let len = match &plane {
                Some(p) => p.GetContiguousLength().ok()?,
                None => buf.GetCurrentLength().ok()?,
            } as usize;
            let (pitch, rows) = layout(w, h, len)?;
            tmp.resize(len, 0);
            if let Some(plane) = plane {
                plane.ContiguousCopyTo(&mut tmp).ok()?;
            } else {
                let mut ptr = std::ptr::null_mut();
                let mut size = 0;
                buf.Lock(&mut ptr, None, Some(&mut size)).ok()?;
                let valid = !ptr.is_null() && size as usize == len;
                if valid {
                    tmp.copy_from_slice(std::slice::from_raw_parts(ptr, len))
                }
                buf.Unlock().ok()?;
                if !valid {
                    return None;
                }
            }
            // Packed straight away, so the raw frames of a clip never pile up.
            let (dw, dh) = (VW as usize, VH as usize);
            let frame = Arc::new(super::canvas_frame::pack(&scale(&tmp, w, h, pitch, rows), dw, dh)?);
            while frames.len() < index.min(179) {
                frames.push(frames.last().cloned().unwrap_or_else(|| frame.clone()))
            }
            frames.push(frame);
        }
        Some(frames)
    }
}
// MF may expose coded macroblocks (e.g. 1088 wide) around a 1080px picture.
#[cfg(windows)]
fn layout(w: usize, h: usize, len: usize) -> Option<(usize, usize)> {
    for align in [1, 2, 4, 8, 16, 32, 64, 128, 256] {
        let pitch = w.next_multiple_of(align);
        for rows in [
            h,
            h.next_multiple_of(16),
            h.next_multiple_of(32),
            h.next_multiple_of(64),
        ] {
            if pitch * rows * 3 / 2 == len {
                return Some((pitch, rows));
            }
        }
    }
    None
}
#[cfg(windows)]
#[test]
fn padded_frames() {
    assert_eq!(layout(1080, 1920, 3133440), Some((1088, 1920)));
    assert_eq!(layout(1080, 1920, 42), None);
}
#[cfg(windows)]
fn scale(src: &[u8], w: usize, h: usize, pitch: usize, rows: usize) -> Vec<u8> {
    let (dw, dh) = (VW as usize, VH as usize);
    let (cw, ch) = (w.min(h * dw / dh) & !1, h.min(w * dh / dw) & !1);
    let (ox, oy) = (((w - cw) / 2) & !1, ((h - ch) / 2) & !1);
    let mut out = vec![0; dw * dh * 3 / 2];
    for y in 0..dh {
        let sy = oy + y * ch / dh;
        for x in 0..dw {
            let sx = ox + x * cw / dw;
            out[y * dw + x] = src[sy * pitch + sx];
            if (x | y) & 1 == 0 {
                let a = pitch * rows + (sy / 2) * pitch + (sx & !1);
                let b = dw * dh + (y / 2) * dw + x;
                out[b..b + 2].copy_from_slice(&src[a..a + 2])
            }
        }
    }
    out
}
