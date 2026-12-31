//! What a bug report needs to know about the build and the machine.
//!
//! The text ends up in public issues, so every field is listed here by hand: no account, paths,
//! host, device or song names, and no raw error texts.
use crate::{check::Check, model::*, trouble, updater::CURRENT_VERSION, Desk};
use rust_glass::{prelude::*, winit::{raw_window_handle::{HasWindowHandle, RawWindowHandle}, window::Window}, FrameTimes};
use rustify_player::PlayerState;
use std::collections::VecDeque;

/// How far back [`Frames`] looks, in seconds.
const RECENT: f64 = 10.;

/// The frames of the last ten seconds, for the debug info: how long they took while something
/// moved, the page under a finger for one.
#[derive(Default)]
pub struct Frames {
    seen: VecDeque<(f64, FrameTimes)>,
    /// The time of the frame last taken. The UI runs again within one frame, at the same time.
    at: f64,
}

impl Frames {
    /// Takes the frame before the one at `time`, once a frame.
    pub fn add(&mut self, time: f64, frame: &FrameInfo) {
        if time == self.at {
            return;
        }
        self.at = time;
        self.seen.push_back((time, frame.last));
        while self.seen.front().is_some_and(|(at, _)| time - at > RECENT) {
            self.seen.pop_front();
        }
    }

    /// Half the frames took less, nine in ten took less, and the slowest, of those that came one
    /// after the other.
    fn summary(&self) -> String {
        let moving: Vec<&FrameTimes> = self.seen.iter().map(|(_, t)| t).filter(|t| t.interval_ms > 0.).collect();
        if moving.is_empty() {
            return "nothing moved".into();
        }
        let spread = |of: &dyn Fn(&FrameTimes) -> Option<f32>| {
            let mut all: Vec<f32> = moving.iter().filter_map(|t| of(t)).collect();
            if all.is_empty() {
                return "unknown".to_owned();
            }
            all.sort_by(f32::total_cmp);
            let at = |share: f32| all[((all.len() - 1) as f32 * share).round() as usize];
            format!("{:.1} / {:.1} / {:.1} ms", at(0.5), at(0.9), all[all.len() - 1])
        };
        let runs = moving.iter().map(|t| t.runs).max().unwrap_or(0);
        format!(
            "{} frames one after the other; median / 9 in 10 / slowest: between frames {}, UI {}, encode {}, GPU {}; UI ran up to {runs} times a frame",
            moving.len(),
            spread(&|t| Some(t.interval_ms)),
            spread(&|t| Some(t.ui_ms)),
            spread(&|t| Some(t.encode_ms)),
            spread(&|t| t.gpu_ms),
        )
    }
}

/// What each system has its own way to tell. `None` could not be read.
struct System {
    os: Option<String>,
    cpu: Option<String>,
    /// Memory in bytes: of the machine, free for new programs, and taken by Fourify.
    ram: Option<u64>,
    ram_available: Option<u64>,
    ram_used: Option<u64>,
    processes: Option<usize>,
}

/// `main (955ec14) 0.1.7 x86_64`
pub fn build() -> String {
    format!("{} {CURRENT_VERSION} {}", env!("RUSTIFY_BUILD"), std::env::consts::ARCH).trim_start().into()
}

fn known(fact: Option<impl ToString>) -> String {
    fact.map(|f| f.to_string()).filter(|f| !f.is_empty()).unwrap_or_else(|| "unknown".into())
}

/// Everything a bug report needs, as a Markdown list. Reads the system, so call it on a click only.
pub fn text(ctx: &Context, window: Option<&Window>, frame: &FrameInfo, frames: &Frames, extra: &Extras, audio: &PlayerState, check: &Check) -> String {
    let s = system();
    let gib = |bytes: Option<u64>| known(bytes.map(|b| format!("{:.1} GiB", b as f64 / (1u64 << 30) as f64)));
    let ms = |t: f32| format!("{t:.1} ms");
    let mut out = format!("**Fourify** {}\n\n", build());
    let mut line = |name: &str, value: String| out += &format!("- {name}: {value}\n");
    line("OS", known(s.os));
    if cfg!(target_os = "linux") {
        // The window knows better than XDG_SESSION_TYPE, which says Wayland for XWayland too.
        let session = match window.and_then(|w| w.window_handle().ok()).map(|h| h.as_raw()) {
            Some(RawWindowHandle::Wayland(_)) => Some("Wayland"),
            Some(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => Some("X11"),
            _ => None,
        };
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok().map(|d| d.chars().filter(|c| !c.is_control()).take(40).collect::<String>());
        line("Session", format!("{}, desktop {}", known(session), known(desktop)));
    }
    line("CPU", format!("{}, {} threads", known(s.cpu), known(std::thread::available_parallelism().ok())));
    let used = known(s.ram_used.map(|b| format!("{} MiB", b >> 20)));
    line("RAM", format!("{} total, {} available, {used} used by Fourify", gib(s.ram), gib(s.ram_available)));
    line("Processes", known(s.processes));
    line("GPU", known(Some(&ctx.graphics)));
    let monitor = window.and_then(|w| w.current_monitor()).map(|m| {
        let hz = m.refresh_rate_millihertz().map(|r| format!("{:.2} Hz", r as f64 / 1000.));
        format!("{}x{}, {}", m.size().width, m.size().height, known(hz))
    });
    line("Screen", format!("{}, system scale {}", known(monitor), known(window.map(|w| format!("{:.0}%", w.scale_factor() * 100.)))));
    line("Window", known(window.map(|w| {
        let state = if w.fullscreen().is_some() { "full screen" } else if w.is_maximized() { "maximized" } else { "windowed" };
        format!("{}x{}, {state}", w.inner_size().width, w.inner_size().height)
    })));
    line("App zoom", format!("{:.0}%, {:.2} pixels per point in effect", zoom(extra.zoom) * 100., ctx.pixels_per_point));
    let g = &frame.gpu;
    line("Last frame", format!(
        "UI {}, encode {}, GPU {} (of it into the window {})",
        ms(frame.last.ui_ms), ms(frame.last.encode_ms), known(frame.last.gpu_ms.map(ms)), known(g.present_ms_last.map(ms)),
    ));
    line("Last 10 s", frames.summary());
    line("Drawn", format!(
        "{}x{} pixels, {} passes, {} shapes, {} glass, {} kpx redrawn, quality {:?}",
        frame.drawn.0, frame.drawn.1, g.passes, g.shapes, g.glasses, g.redrawn_px / 1000, g.quality,
    ));
    // Each pixel once for every shape over it: how many layers the GPU fills.
    let kpx = |px: u64| px / 1000;
    line("Shaded", format!(
        "{} kpx, of them {} under a mask, {} soft, {} images, {} lean; {} draws; {} kpx of background kept",
        kpx(g.shaded_px), kpx(g.masked_px), kpx(g.soft_px), kpx(g.image_px), kpx(g.lean_px), g.draws, kpx(g.kept_px),
    ));
    let backend = if audio.audio_backend.is_empty() { "nothing played yet" } else { audio.audio_backend };
    let device = if extra.output.is_some() { "chosen" } else { "default" };
    line("Audio", format!("{backend}, {device} device, quality {}", extra.audio_quality.label()));
    let minutes = ctx.time as u64 / 60;
    line("Uptime", format!("{} h {} min", minutes / 60, minutes % 60));
    line("Playback errors", format!("{} since the start, now {}", audio.error_serial, audio.error.as_deref().map_or("none", friendly)));
    let last = trouble::last();
    line("Last errors", if last.is_empty() { "none".into() } else { last.join("; ") });
    #[cfg(not(target_os = "android"))]
    line("Last crash", crate::crash::last(&rustify_core::user_data::data_dir()).unwrap_or_else(|| "none".into()));
    line("Songs come from", rustify_core::access_point::host());
    line("Connection", match check {
        Check::Not => "not checked".into(),
        Check::Running(_) => "being checked".into(),
        Check::Done(report) => format!("checked, proxy {:?}\n{}", report.proxy, report.text().trim_end()),
    });
    out
}

/// The system, the processor and the memory for Settings. Reads the system, so ask once.
pub fn machine() -> Vec<(&'static str, String)> {
    let s = system();
    let ram = s.ram.map(|b| format!("{:.1} GB", b as f64 / (1u64 << 30) as f64));
    [("System", s.os), ("Processor", s.cpu), ("Memory", ram)].into_iter().filter_map(|(name, fact)| Some((name, fact?))).collect()
}

impl Desk {
    /// Copies the text when Settings asked for it, with the facts of this moment.
    /// Takes the timings of the frame too, every frame.
    pub fn copy_debug_info(&mut self, ctx: &mut Context, window: Option<&Window>, frame: &FrameInfo) {
        self.v.frames.add(ctx.time, frame);
        if let Some(said) = self.v.copy_debug_info.take() {
            let text = text(ctx, window, frame, &self.v.frames, &self.extra, &self.local, &self.v.check);
            ctx.copy_text(text);
            ctx.toast(Some(Icon::Copy), crate::i18n::tr(said))
        }
    }
}

/// Android runs on Linux, and has its `/proc` too.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn system() -> System {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let field = |text: &str, key: &str| Some(text.lines().find_map(|l| l.strip_prefix(key))?.trim_matches([' ', '\t', ':', '"', '\'']).to_owned());
    let bytes = |text: &str, key: &str| Some(field(text, key)?.strip_suffix(" kB")?.parse::<u64>().ok()? * 1024);
    let memory = read("/proc/meminfo");
    let name = if cfg!(target_os = "android") { Some("Android".to_owned()) } else { field(&read("/etc/os-release"), "PRETTY_NAME=") };
    System {
        os: Some(format!("{}, kernel {}", known(name), known(Some(read("/proc/sys/kernel/osrelease").trim())))),
        cpu: field(&read("/proc/cpuinfo"), "model name"),
        ram: bytes(&memory, "MemTotal"),
        ram_available: bytes(&memory, "MemAvailable"),
        ram_used: bytes(&read("/proc/self/status"), "VmRSS"),
        processes: std::fs::read_dir("/proc").ok().map(|d| d.flatten().filter(|e| e.file_name().as_encoded_bytes().iter().all(u8::is_ascii_digit)).count()),
    }
}

#[cfg(windows)]
fn system() -> System {
    use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
    let key = |path: &str| windows_registry::LOCAL_MACHINE.open(path).ok();
    let os = key(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").and_then(|k| {
        let build = k.get_string("CurrentBuildNumber").ok()?;
        // The product name in the registry still says 10 on Windows 11.
        let name = if build.parse::<u32>().ok()? >= 22000 { 11 } else { 10 };
        Some(format!("Windows {name} {}, build {build}.{}", known(k.get_string("DisplayVersion").ok()), known(k.get_u32("UBR").ok())))
    });
    let cpu = key(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.get_string("ProcessorNameString").ok());
    let mut all = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
    let mut own = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: both structs are as large as their `cb` says.
    let (all_read, own_read) = unsafe { (K32GetPerformanceInfo(&mut all, all.cb).as_bool(), K32GetProcessMemoryInfo(GetCurrentProcess(), &mut own, own.cb).as_bool()) };
    let pages = |n: usize| all_read.then_some(n as u64 * all.PageSize as u64);
    System {
        os,
        cpu: cpu.map(|c| c.trim().to_owned()),
        ram: pages(all.PhysicalTotal),
        ram_available: pages(all.PhysicalAvailable),
        ram_used: own_read.then_some(own.WorkingSetSize as u64),
        processes: all_read.then_some(all.ProcessCount as usize),
    }
}

#[cfg(target_os = "macos")]
fn system() -> System {
    use std::{ffi::CStr, ptr::null_mut};
    let sysctl = |name: &CStr| {
        let mut value = vec![0u8; 256];
        let mut len = value.len();
        // SAFETY: `len` is the size of the buffer, and the call puts the size of the value there.
        let read = unsafe { libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut len, null_mut(), 0) } == 0;
        value.truncate(len);
        read.then_some(value)
    };
    let text = |name: &CStr| Some(CStr::from_bytes_until_nul(&sysctl(name)?).ok()?.to_str().ok()?.to_owned());
    let mut pids = vec![0i32; 1 << 15];
    // SAFETY: the size is that of the buffer. Without one the call only gives an estimate.
    let processes = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size_of_val(&pids[..]) as i32) };
    // SAFETY: the struct is plain numbers and the one that belongs to V0.
    let own = unsafe {
        let mut own: libc::rusage_info_v0 = std::mem::zeroed();
        (libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V0, (&raw mut own).cast()) == 0).then_some(own.ri_phys_footprint)
    };
    System {
        os: Some(format!("macOS {} ({})", known(text(c"kern.osproductversion")), known(text(c"kern.osversion")))),
        cpu: text(c"machdep.cpu.brand_string"),
        ram: sysctl(c"hw.memsize").and_then(|v| Some(u64::from_ne_bytes(v.try_into().ok()?))),
        // macOS has no such number, only page counts that everyone adds up differently.
        ram_available: None,
        ram_used: own,
        processes: usize::try_from(processes).ok().filter(|n| *n > 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn debug_info_names_nobody() {
        let extra = Extras { output: Some("pulseaudio:Zebediah's AirPods".into()), ..Default::default() };
        let audio = PlayerState { error: Some("local file /home/zebediah/Music/Secret.flac: not found".into()), error_serial: 1, ..Default::default() };
        let check = Check::Done(crate::check::tests::report(&[("spclient.wg.spotify.com", rustify_core::reach::Reason::Filtered)]));
        let text = text(&Context::new(), None, &FrameInfo::default(), &Frames::default(), &extra, &audio, &check);
        println!("{text}");
        for private in ["zebediah", "airpods", "/home", "secret"] {
            assert!(!text.to_lowercase().contains(private), "{private} in\n{text}");
        }
        assert!(text.contains("chosen device") && text.contains(friendly("local file")), "{text}");
        assert!(text.contains("- Songs come from: spclient.wg.spotify.com\n- Connection: checked, proxy Auto\n  - api-partner.spotify.com: answers (403)"), "{text}");
        assert!(text.contains("  - spclient.wg.spotify.com: its address answers, but the secure connection is cut off"), "{text}");
    }

    #[test]
    fn the_frames_of_the_last_ten_seconds_count_once_each() {
        let mut frames = Frames::default();
        assert_eq!(frames.summary(), "nothing moved");
        let took = |ui_ms: f32| FrameInfo { last: FrameTimes { ui_ms, interval_ms: 16.7, runs: 1, ..Default::default() }, ..Default::default() };
        frames.add(1., &took(2.));
        // The UI runs again within the frame, and its time stays.
        frames.add(1., &took(50.));
        for i in 0..9 {
            frames.add(2. + i as f64 * 0.016, &took(4.));
        }
        let s = frames.summary();
        assert!(s.starts_with("10 frames") && s.contains("UI 4.0 / 4.0 / 4.0 ms") && s.contains("GPU unknown"), "{s}");
        frames.add(20., &took(9.));
        assert!(frames.summary().starts_with("1 frames"), "the rest is older than ten seconds");
    }
}
