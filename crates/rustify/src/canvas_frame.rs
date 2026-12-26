//! Canvas frames between their uploads. A clip is decoded once, but a raw
//! 288x512 NV12 frame takes 221 KB and a clip has up to 180 of them, 40 MB
//! while the Canvas shows. Each plane is kept as a grayscale JPEG instead, a
//! few dozen KB, and a frame is opened again only when it comes on screen.

use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::{ColorType, ExtendedColorType, ImageDecoder};
use std::io::Cursor;
use std::sync::Arc;

/// Planes at this quality look like the decoded clip at Canvas size, where
/// the picture is scaled up, and still pack to a sixth of the raw size or less.
const QUALITY: u8 = 88;

/// The frames of a clip. A frame shown for longer is the same frame again.
pub type Frames = Vec<Arc<Packed>>;

/// One NV12 frame, each plane a grayscale JPEG.
#[derive(Debug, PartialEq, Eq)]
pub struct Packed {
    w: u32,
    h: u32,
    y: Box<[u8]>,
    u: Box<[u8]>,
    v: Box<[u8]>,
}

impl Packed {
    /// Bytes the frame keeps.
    pub fn bytes(&self) -> usize {
        self.y.len() + self.u.len() + self.v.len()
    }
}

fn jpeg(plane: &[u8], w: u32, h: u32) -> Option<Box<[u8]>> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, QUALITY)
        .encode(plane, w, h, ExtendedColorType::L8)
        .ok()?;
    Some(out.into_boxed_slice())
}

/// Packs a `w`x`h` NV12 frame: the luma plane, then the interleaved chroma pairs.
pub fn pack(nv12: &[u8], w: usize, h: usize) -> Option<Packed> {
    if w < 2 || h < 2 || w % 2 != 0 || h % 2 != 0 || w > 4096 || h > 4096 || nv12.len() != w * h * 3 / 2 {
        return None;
    }
    let (luma, chroma) = nv12.split_at(w * h);
    let (u, v): (Vec<u8>, Vec<u8>) = chroma.chunks_exact(2).map(|p| (p[0], p[1])).unzip();
    let (w, h) = (w as u32, h as u32);
    Some(Packed {
        w,
        h,
        y: jpeg(luma, w, h)?,
        u: jpeg(&u, w / 2, h / 2)?,
        v: jpeg(&v, w / 2, h / 2)?,
    })
}

fn plane(data: &[u8], w: u32, h: u32, out: &mut [u8]) -> Option<()> {
    let decoder = JpegDecoder::new(Cursor::new(data)).ok()?;
    if decoder.dimensions() != (w, h) || decoder.color_type() != ColorType::L8 {
        return None;
    }
    decoder.read_image(out).ok()
}

/// Opens a frame into `out` as NV12, resizing it to fit.
pub fn unpack(frame: &Packed, out: &mut Vec<u8>) -> Option<()> {
    let (w, h) = (frame.w, frame.h);
    let luma = (w * h) as usize;
    let chroma = luma / 4;
    out.resize(luma * 3 / 2, 0);
    let (y, uv) = out.split_at_mut(luma);
    plane(&frame.y, w, h, y)?;
    let mut split = vec![0; chroma * 2];
    let (u, v) = split.split_at_mut(chroma);
    plane(&frame.u, w / 2, h / 2, u)?;
    plane(&frame.v, w / 2, h / 2, v)?;
    for ((pair, u), v) in uv.chunks_exact_mut(2).zip(u.iter()).zip(v.iter()) {
        pair[0] = *u;
        pair[1] = *v;
    }
    Some(())
}

/// The mean difference between two pictures, per byte.
#[cfg(test)]
pub fn mean_error(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() as f64 / a.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with smooth areas, edges and fine grain, as a video frame has.
    fn frame(w: usize, h: usize) -> Vec<u8> {
        let mut out = vec![0; w * h * 3 / 2];
        let noise = |i: usize| ((i.wrapping_mul(2_654_435_761) >> 13) % 9) as u8;
        for y in 0..h {
            for x in 0..w {
                let edge = if (x / 48 + y / 64) % 2 == 0 { 40 } else { 0 };
                out[y * w + x] = (x * 120 / w + y * 80 / h) as u8 + edge + noise(y * w + x);
            }
        }
        for (i, p) in out[w * h..].chunks_exact_mut(2).enumerate() {
            p[0] = 100 + (i % (w / 2) * 50 / (w / 2)) as u8;
            p[1] = 160 - (i / (w / 2) * 60 / (h / 2)) as u8;
        }
        out
    }

    #[test]
    fn a_packed_frame_is_small_and_opens_close_to_the_original() {
        let raw = frame(288, 512);
        let packed = pack(&raw, 288, 512).unwrap();
        assert!(packed.bytes() * 4 < raw.len(), "{} of {}", packed.bytes(), raw.len());
        let mut out = vec![7; 3];
        unpack(&packed, &mut out).unwrap();
        assert_eq!(out.len(), raw.len());
        let error = mean_error(&raw, &out);
        eprintln!("{} bytes packed of {}, mean error {error:.2}", packed.bytes(), raw.len());
        assert!(error < 3., "{error}");
        // The chroma pairs stay in their order.
        assert!(mean_error(&raw[288 * 512..], &out[288 * 512..]) < 2.);
    }

    #[test]
    fn only_whole_nv12_frames_pack() {
        assert!(pack(&[0; 12], 4, 2).is_some());
        assert!(pack(&[0; 11], 4, 2).is_none());
        assert!(pack(&[0; 12], 3, 2).is_none());
        assert!(pack(&[], 0, 0).is_none());
    }

    #[test]
    fn a_reused_buffer_takes_the_size_of_the_frame() {
        let packed = pack(&frame(64, 32), 64, 32).unwrap();
        let mut out = vec![0; 1 << 20];
        unpack(&packed, &mut out).unwrap();
        assert_eq!(out.len(), 64 * 32 * 3 / 2);
    }
}
