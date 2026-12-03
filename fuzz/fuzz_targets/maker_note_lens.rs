//! The lens a raw names only in its maker note: a TIFF raw's IFDs to
//! a Panasonic's note (in the file's Exif IFD or its embedded JPEG's)
//! and its LensType, or an Olympus's or an OM System's note to its
//! Equipment and LensModel. Never a panic, and a name found is one the
//! lens database can be asked for: printable ASCII, trimmed, with a
//! letter and a digit.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(Some(name)) = greycard_core::decode::maker_note_lens_bytes(data) {
        assert_eq!(name.trim(), name);
        assert!(name.bytes().all(|b| b == b' ' || b.is_ascii_graphic()));
        assert!(name.bytes().any(|b| b.is_ascii_alphabetic()));
        assert!(name.bytes().any(|b| b.is_ascii_digit()));
    }
});
