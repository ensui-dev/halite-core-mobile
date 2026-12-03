//! Camera frames are whatever the camera sees, including codes made to break decoders:
//! reading one must never crash. The first two bytes pick the width; the rest is pixels.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(
    init: {
        // libFuzzer's panic hook aborts on every panic, even one find_otpauth catches (rqrr
        // panics on some frames; a caught panic is "no code"). The default hook only prints:
        // a panic that escapes find_otpauth still aborts, through libfuzzer-sys's catch_unwind.
        drop(std::panic::take_hook());
    },
    |data: &[u8]| {
    let Some((&[w, pad], luma)) = data.split_first_chunk::<2>() else { return };
    let width = usize::from(w).max(1);
    let row_stride = width + usize::from(pad % 8);
    let height = luma.len() / row_stride;
    if height == 0 {
        return;
    }
    let frame = halite_mobile::qr::Frame { width, height, row_stride, luma };
    let _ = halite_mobile::qr::find_otpauth(&frame);
    }
);
