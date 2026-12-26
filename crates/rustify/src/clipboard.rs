//! A picture on the clipboard of Windows, for the cards to share. It goes there twice: as a PNG,
//! which browsers and chat apps take as it is, and as a bitmap without alpha for all the others.
use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

/// `CF_DIB`: a `BITMAPINFOHEADER` and the pixels after it.
const CF_DIB: u32 = 8;
/// Pixels in a meter at 96 dots an inch.
const PER_METER: i32 = 3780;

/// `rgba`, `w` by `h` pixels from the top, as a `CF_DIB`: 32 bits a pixel in BGRA order, the
/// bottom row first, on `under` where it is not opaque, as programs that read the fourth byte get
/// it wrong. Empty when the pixels are not that many.
pub fn dib(rgba: &[u8], w: u32, h: u32, under: [u8; 3]) -> Vec<u8> {
    let size = w as usize * h as usize * 4;
    if w == 0 || h == 0 || rgba.len() != size || i32::try_from(w).is_err() || i32::try_from(h).is_err() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(40 + size);
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    // Positive: the rows go from the bottom up.
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    // BI_RGB.
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&PER_METER.to_le_bytes());
    out.extend_from_slice(&PER_METER.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let mix = |c: u8, u: u8, a: u8| ((u32::from(c) * u32::from(a) + u32::from(u) * (255 - u32::from(a)) + 127) / 255) as u8;
    for row in rgba.chunks_exact(w as usize * 4).rev() {
        for p in row.chunks_exact(4) {
            out.extend_from_slice(&[mix(p[2], under[2], p[3]), mix(p[1], under[1], p[3]), mix(p[0], under[0], p[3]), 255]);
        }
    }
    out
}

/// Puts `png` and `dib` on the clipboard in place of what was there.
pub fn put_image(png: &[u8], dib: &[u8]) -> Result<(), String> {
    // SAFETY: the clipboard is opened on this thread and closed before it returns; each block
    // given to it was allocated here, and Windows owns it once SetClipboardData took it.
    unsafe {
        let format = RegisterClipboardFormatW(w!("PNG"));
        let mut open = OpenClipboard(None);
        // Another program may hold it for a moment.
        for _ in 0..10 {
            if open.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            open = OpenClipboard(None);
        }
        open.map_err(|e| e.to_string())?;
        let done = EmptyClipboard()
            .map_err(|e| e.to_string())
            .and_then(|()| if format == 0 { Ok(()) } else { set(format, png) })
            .and_then(|()| set(CF_DIB, dib));
        let _ = CloseClipboard();
        done
    }
}

/// # Safety
///
/// The clipboard has to be open on this thread.
unsafe fn set(format: u32, bytes: &[u8]) -> Result<(), String> {
    let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).map_err(|e| e.to_string())?;
    let at = GlobalLock(mem);
    if at.is_null() {
        let _ = GlobalFree(Some(mem));
        return Err("GlobalLock".into());
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len());
    // It says it failed once the block is no longer locked, which is what it is for.
    let _ = GlobalUnlock(mem);
    if let Err(e) = SetClipboardData(format, Some(HANDLE(mem.0))) {
        let _ = GlobalFree(Some(mem));
        return Err(e.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn a_bitmap_goes_from_the_bottom_up_in_bgra() {
        // Red and green on top, blue and a half transparent white below.
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128];
        let b = dib(&rgba, 2, 2, [0, 0, 0]);
        assert_eq!(b.len(), 40 + 16);
        assert_eq!(u32_at(&b, 0), 40, "the size of a BITMAPINFOHEADER");
        assert_eq!((u32_at(&b, 4) as i32, u32_at(&b, 8) as i32), (2, 2), "a positive height is bottom-up");
        assert_eq!((u16::from_le_bytes([b[12], b[13]]), u16::from_le_bytes([b[14], b[15]])), (1, 32));
        assert_eq!((u32_at(&b, 16), u32_at(&b, 20)), (0, 16), "BI_RGB, and the size of the pixels");
        assert_eq!(u32_at(&b, 24) as i32, PER_METER);
        let pixels = &b[40..];
        assert_eq!(&pixels[..4], &[255, 0, 0, 255], "blue first, from the lower row");
        assert_eq!(&pixels[4..8], &[128, 128, 128, 255], "white at half on black");
        assert_eq!(&pixels[8..12], &[0, 0, 255, 255], "red, from the upper row");
        assert_eq!(&pixels[12..], &[0, 255, 0, 255]);
        assert_eq!(&dib(&rgba, 2, 2, [255, 255, 255])[44..48], &[255, 255, 255, 255], "on white it stays white");
    }

    #[test]
    fn pixels_that_do_not_fit_make_no_bitmap() {
        assert!(dib(&[0; 12], 2, 2, [0, 0, 0]).is_empty());
        assert!(dib(&[], 0, 0, [0, 0, 0]).is_empty());
    }

    #[test]
    #[ignore = "puts a picture on the clipboard of this computer"]
    fn a_picture_goes_on_the_clipboard() {
        use image::ImageEncoder;
        let rgba: Vec<u8> = (0..64 * 64u32).flat_map(|i| [(i % 64 * 4) as u8, (i / 64 * 4) as u8, 160, 255]).collect();
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(&rgba, 64, 64, image::ExtendedColorType::Rgba8).unwrap();
        put_image(&png, &dib(&rgba, 64, 64, [0, 0, 0])).unwrap();
    }
}
