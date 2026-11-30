// SPDX-License-Identifier: GPL-3.0-or-later
//! The rating a camera wrote into a raw, read from its head: a CR3's
//! boxes to its XMP box, a TIFF raw's first IFD to its packet and its
//! `Rating` tag, a RAF's header to its JPEG's XMP segment; and the
//! stars the packet or the tag gives. Never a panic, and the stars are
//! 1 to 5 or none.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let found = greycard_core::decode::camera_rating_bytes(data);
    if let Some(stars) = greycard_edit_io::xmp::camera_stars(&found) {
        assert!((1..=5).contains(&stars), "{stars} stars");
    }
});
