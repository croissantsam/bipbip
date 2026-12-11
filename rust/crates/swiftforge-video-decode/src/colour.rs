//! Pixel formats the platform decoder hands back, and the one we paint.
//!
//! The decoder is asked for BGRA and gives it for H.264; the three newer codecs
//! answer with the decoder's own bi-planar YUV (`420v` video range, `420f` full
//! range) whatever was asked. Both are read here, so the rest of the engine
//! only ever sees RGBA.

use crate::Frame;

/// A decoded buffer as the platform described it.
pub enum Layout<'a> {
    /// Straight BGRA rows, `stride` bytes apart.
    Bgra {
        width: usize,
        height: usize,
        stride: usize,
        data: &'a [u8],
    },
    /// Bi-planar 4:2:0: a luma plane, then interleaved CbCr, at half size.
    Planar420 {
        width: usize,
        height: usize,
        luma_stride: usize,
        luma: &'a [u8],
        chroma_stride: usize,
        chroma: &'a [u8],
        /// The samples cover the full 0..=255 range instead of 16..=235.
        full_range: bool,
    },
}

impl Layout<'_> {
    /// Read the buffer into straight RGBA.
    pub fn to_rgba(&self) -> Frame {
        match self {
            Layout::Bgra {
                width,
                height,
                stride,
                data,
            } => {
                let mut rgba = Vec::with_capacity(width * height * 4);
                for y in 0..*height {
                    let start = match y.checked_mul(*stride) {
                        Some(start) => start,
                        None => break,
                    };
                    let Some(row) = data.get(start..start + width * 4) else {
                        break;
                    };
                    for px in row.chunks_exact(4) {
                        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                    }
                }
                Frame {
                    width: *width as u32,
                    height: *height as u32,
                    rgba,
                }
            }
            Layout::Planar420 {
                width,
                height,
                luma_stride,
                luma,
                chroma_stride,
                chroma,
                full_range,
            } => {
                let mut rgba = Vec::with_capacity(width * height * 4);
                // BT.709 is the matrix for the sizes sites send today; BT.601 is
                // what an SD stream was mastered with. The split at 576 lines is
                // the standard's own boundary.
                let hd = *height > 576;
                for y in 0..*height {
                    let c_row = (y / 2) * chroma_stride;
                    for x in 0..*width {
                        let c_at = c_row + (x / 2) * 2;
                        let luma_at = y * luma_stride + x;
                        let (Some(&yv), Some(&cb), Some(&cr)) = (
                            luma.get(luma_at),
                            chroma.get(c_at),
                            chroma.get(c_at + 1),
                        ) else {
                            continue;
                        };
                        let [r, g, b] = yuv_to_rgb(yv, cb, cr, *full_range, hd);
                        rgba.extend_from_slice(&[r, g, b, 255]);
                    }
                }
                Frame {
                    width: *width as u32,
                    height: *height as u32,
                    rgba,
                }
            }
        }
    }
}

/// One YUV triple to RGB, with the platform's range and the stream's matrix.
fn yuv_to_rgb(y: u8, cb: u8, cr: u8, full: bool, hd: bool) -> [u8; 3] {
    let (y, cb, cr) = (f32::from(y), f32::from(cb), f32::from(cr));
    let (y, cb, cr) = if full {
        (y, cb - 128.0, cr - 128.0)
    } else {
        // Video range: luma 16..=235 and chroma 16..=240, so both planes are
        // expanded to 0..=255 before the matrix: a chroma difference left at
        // its raw scale paints every saturated colour too dark.
        (
            (y - 16.0) * 255.0 / 219.0,
            (cb - 128.0) * 255.0 / 224.0,
            (cr - 128.0) * 255.0 / 224.0,
        )
    };
    let (kr, kb) = if hd { (0.2126, 0.0722) } else { (0.299, 0.114) };
    let kg = 1.0 - kr - kb;
    let r = y + 2.0 * (1.0 - kr) * cr;
    let b = y + 2.0 * (1.0 - kb) * cb;
    let g = y - (2.0 * kb * (1.0 - kb) / kg) * cb - (2.0 * kr * (1.0 - kr) / kg) * cr;
    let clamp = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    [clamp(r), clamp(g), clamp(b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_range_red_triple_becomes_red() {
        // A 64x64 red frame in 4:2:0 video range: Y=81, Cb=90, Cr=240 is what an
        // encoder writes for pure red, and the decoder must paint red.
        let luma = vec![81u8; 64 * 64];
        let chroma = vec![90u8, 240u8].repeat(32 * 32);
        let layout = Layout::Planar420 {
            width: 64,
            height: 64,
            luma_stride: 64,
            luma: &luma,
            chroma_stride: 64,
            chroma: &chroma,
            full_range: false,
        };
        let frame = layout.to_rgba();
        // The matrix rounds: one level of red is a decoder's own error, and a
        // green or blue channel is not.
        let near_red = |p: Option<[u8; 4]>| {
            let p = p.expect("a pixel");
            p[0] >= 250 && p[1] <= 5 && p[2] <= 5 && p[3] == 255
        };
        assert!(near_red(frame.pixel(0, 0)), "top left: {:?}", frame.pixel(0, 0));
        assert!(near_red(frame.pixel(63, 63)), "bottom right: {:?}", frame.pixel(63, 63));
    }

    #[test]
    fn bg_ra_rows_are_swapped_into_rgba() {
        let data = vec![0u8, 0, 255, 255, 0, 255, 0, 255];
        let layout = Layout::Bgra {
            width: 2,
            height: 1,
            stride: 8,
            data: &data,
        };
        let frame = layout.to_rgba();
        assert_eq!(frame.pixel(0, 0), Some([255, 0, 0, 255]));
        assert_eq!(frame.pixel(1, 0), Some([0, 255, 0, 255]));
    }
}
