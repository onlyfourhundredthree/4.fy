use winit::event_loop::ActiveEventLoop;

pub(crate) enum Clipboard {
    #[cfg(not(target_os = "android"))]
    System(arboard::Clipboard),
    #[cfg(target_os = "linux")]
    Wayland(smithay_clipboard::Clipboard),
    /// The clipboard of Android, through Java.
    #[cfg(target_os = "android")]
    Android,
}

impl Clipboard {
    pub fn new(el: &ActiveEventLoop) -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
            if let Ok(RawDisplayHandle::Wayland(h)) = el.display_handle().map(|h| h.as_raw()) {
                return Some(Self::Wayland(unsafe { smithay_clipboard::Clipboard::new(h.display.as_ptr()) }));
            }
        }
        let _ = el;
        #[cfg(target_os = "android")]
        return Some(Self::Android);
        #[cfg(not(target_os = "android"))]
        arboard::Clipboard::new().ok().map(Self::System)
    }

    pub fn set_text(&mut self, text: String) {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::System(c) => {
                let _ = c.set_text(text);
            }
            #[cfg(target_os = "linux")]
            Self::Wayland(c) => c.store(text),
            #[cfg(target_os = "android")]
            Self::Android => crate::android::set_clipboard(&text),
        }
    }

    pub fn text(&mut self) -> Option<String> {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::System(c) => c.get_text().ok(),
            #[cfg(target_os = "linux")]
            Self::Wayland(c) => c.load().ok(),
            #[cfg(target_os = "android")]
            Self::Android => crate::android::clipboard_text(),
        }
    }
}
