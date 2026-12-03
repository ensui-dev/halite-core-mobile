//! Reading a setup QR code from a camera frame (rqrr, pure Rust).
//!
//! The camera hands over its frames' brightness plane (the Y of YUV): one byte per pixel,
//! rows `row_stride` bytes apart. [`find_otpauth`] looks for QR codes in it and returns the
//! first `otpauth://` link, which [`crate::otpauth::parse`] then checks like a pasted one.
//! Anything else (a web link, a Wi-Fi code) is ignored, so the scanner keeps looking.

use zeroize::Zeroizing;

/// Largest side accepted, in pixels: camera frames are smaller, and it bounds the work an
/// odd frame can cause.
pub const MAX_SIDE: usize = 4096;

/// A camera frame's brightness plane.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// Bytes from one row's start to the next's (at least `width`; cameras pad rows).
    pub row_stride: usize,
    /// The pixels, row after row.
    pub luma: &'a [u8],
}

impl Frame<'_> {
    /// Whether the sizes describe the buffer (and are within [`MAX_SIDE`]).
    fn is_valid(&self) -> bool {
        if !(1..=MAX_SIDE).contains(&self.width) || !(1..=MAX_SIDE).contains(&self.height) {
            return false;
        }
        let needed = self.row_stride.checked_mul(self.height - 1).and_then(|n| n.checked_add(self.width));
        self.row_stride >= self.width && needed.is_some_and(|n| n <= self.luma.len())
    }
}

/// The first `otpauth://` link in the frame's QR codes, if any. The link holds the secret,
/// so it's wiped from memory when dropped.
///
/// The camera sees whatever is put in front of it, and rqrr can panic on some frames (its
/// perspective maths asserts, found by fuzzing): a frame that breaks the decoder is a frame
/// with no code, never a crash. This needs the unwinding panics of the release profile.
#[must_use]
pub fn find_otpauth(frame: &Frame<'_>) -> Option<Zeroizing<String>> {
    if !frame.is_valid() {
        return None;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode(frame))).ok().flatten()
}

fn decode(frame: &Frame<'_>) -> Option<Zeroizing<String>> {
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(frame.width, frame.height, |x, y| {
        frame.luma[y * frame.row_stride + x]
    });
    image.detect_grids().into_iter().find_map(|grid| {
        let (_, text) = grid.decode().ok()?;
        let text = Zeroizing::new(text);
        let scheme = text.get(..10)?;
        scheme.eq_ignore_ascii_case("otpauth://").then_some(text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "otpauth://totp/GitHub:me@example.net?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";

    /// `text` as a QR code, drawn black on white with a quiet zone, `scale` pixels per
    /// module, at (`left`, `top`) in a frame `height` rows tall whose rows are `stride` apart.
    fn draw(text: &str, scale: usize, left: usize, top: usize, height: usize, stride: usize) -> Vec<u8> {
        let code = qrcode::QrCode::new(text.as_bytes()).unwrap();
        let side = code.width();
        let colors = code.to_colors();
        let mut luma = vec![255u8; stride * height];
        for my in 0..side {
            for mx in 0..side {
                if colors[my * side + mx] == qrcode::Color::Dark {
                    for dy in 0..scale {
                        let row = (top + (my + 4) * scale + dy) * stride;
                        let col = left + (mx + 4) * scale;
                        luma[row + col..row + col + scale].fill(0);
                    }
                }
            }
        }
        luma
    }

    fn frame(luma: &[u8], width: usize, height: usize, row_stride: usize) -> Frame<'_> {
        Frame { width, height, row_stride, luma }
    }

    #[test]
    fn reads_the_setup_link() {
        let luma = draw(LINK, 4, 20, 30, 300, 400);
        let found = find_otpauth(&frame(&luma, 400, 300, 400)).expect("found");
        assert_eq!(found.as_str(), LINK);
        assert!(crate::otpauth::parse(&found).is_ok(), "and it parses like a pasted link");
    }

    #[test]
    fn padded_rows_are_read_as_rows() {
        // Cameras often pad each row (stride > width); the padding is garbage, not image.
        let mut luma = draw(LINK, 3, 10, 10, 240, 384);
        for row in 0..240 {
            luma[row * 384 + 320..(row + 1) * 384].fill(0);
        }
        assert_eq!(find_otpauth(&frame(&luma, 320, 240, 384)).as_deref().map(String::as_str), Some(LINK));
    }

    #[test]
    fn other_codes_are_ignored() {
        for text in
            ["https://example.net/otpauth://totp/x", "WIFI:S:home;T:WPA;P:secret;;", "otpauth:/missing"]
        {
            let luma = draw(text, 4, 0, 0, 400, 400);
            assert!(find_otpauth(&frame(&luma, 400, 400, 400)).is_none(), "{text}");
        }
    }

    #[test]
    fn the_scheme_is_not_case_sensitive() {
        let link = LINK.replacen("otpauth", "OTPAUTH", 1);
        let luma = draw(&link, 4, 0, 0, 400, 400);
        assert!(find_otpauth(&frame(&luma, 400, 400, 400)).is_some());
    }

    #[test]
    fn blank_and_mismatched_frames_find_nothing() {
        let white = vec![255u8; 200 * 200];
        assert!(find_otpauth(&frame(&white, 200, 200, 200)).is_none());
        // Sizes that don't fit the buffer, or are out of range, are refused, not read past.
        assert!(find_otpauth(&frame(&white, 200, 201, 200)).is_none());
        assert!(find_otpauth(&frame(&white, 201, 200, 200)).is_none(), "stride below width");
        assert!(find_otpauth(&frame(&white, 0, 200, 200)).is_none());
        assert!(find_otpauth(&frame(&[], 0, 0, 0)).is_none());
        assert!(find_otpauth(&frame(&white, 1, MAX_SIDE + 1, 1)).is_none());
        assert!(find_otpauth(&frame(&white, 10, 10, usize::MAX)).is_none(), "overflowing sizes");
    }

    /// A frame the fuzzer found (CI, 2026-12-03) that makes rqrr 0.11 panic in its
    /// perspective maths (`x <= i32::MAX as f64`). Framed as the `qr_frame` fuzz target frames
    /// its input: the first byte is the width, the second pads the rows.
    #[test]
    fn a_frame_that_breaks_the_decoder_is_no_code() {
        let data = include_bytes!("../testdata/qr-frame-rqrr-overflow.bin");
        let (&[w, pad], luma) = data.split_first_chunk::<2>().unwrap();
        let width = usize::from(w).max(1);
        let row_stride = width + usize::from(pad % 8);
        let height = luma.len() / row_stride;
        assert_eq!(find_otpauth(&frame(luma, width, height, row_stride)), None);
    }
}
