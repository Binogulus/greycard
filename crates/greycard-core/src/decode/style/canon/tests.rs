use super::*;
use std::io::Cursor;

use ::rawler::formats::tiff::GenericTiffReader;

use super::super::tests::{SSHORT, canon_note, i16s, tiff};

#[test]
fn canon_faithful_with_alo_off_is_fixed() {
    let s = canon_note(133, 3, 0, 0, Some(1));
    assert_eq!(s.maker, Maker::Canon);
    assert_eq!(s.style.as_deref(), Some("Faithful"));
    assert_eq!(
        s.adaptive,
        vec![
            Adaptive::known("Auto Lighting Optimizer", false),
            Adaptive::known("Highlight Tone Priority", false),
        ]
    );
    assert_eq!(s.peripheral_correction, Some(true));
    assert!(s.is_fixed());
    assert_eq!(s.group_key().as_deref(), Some("Canon Faithful"));
}

#[test]
fn canon_alo_standard_or_htp_is_not_fixed() {
    let alo = canon_note(129, 0, 0, 0, None);
    assert_eq!(alo.style.as_deref(), Some("Standard"));
    assert!(alo.adaptive[0].on);
    assert!(!alo.is_fixed());
    assert_eq!(alo.group_key().as_deref(), Some("Canon Standard"));

    let htp = canon_note(129, 3, 1, 0, None);
    assert!(htp.adaptive[1].on);
    assert!(!htp.is_fixed());
}

#[test]
fn canon_values_it_cannot_name_are_not_fixed() {
    let alo = canon_note(133, 7, 0, 0, None);
    assert_eq!(
        alo.adaptive[0],
        Adaptive::unknown("Auto Lighting Optimizer")
    );
    assert!(!alo.is_fixed());
    let htp = canon_note(133, 3, 2, 0, None);
    assert_eq!(
        htp.adaptive[1],
        Adaptive::unknown("Highlight Tone Priority")
    );
    assert!(!htp.is_fixed());
}

#[test]
fn canon_without_lighting_opt_is_not_fixed() {
    let mut processing = vec![0i16; 14];
    processing[CANON_PICTURE_STYLE] = 133;
    let bytes = tiff(&[(CANON_PROCESSING_INFO, SSHORT, 14, i16s(&processing))]);
    let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
    let s = canon_from_note(&reader);
    // Not known, so of no group: never sampled for Faithful's fit.
    assert_eq!(s.style.as_deref(), Some("Faithful"));
    assert_eq!(s.group_key(), None);
    assert_eq!(
        s.adaptive,
        vec![
            Adaptive::unknown("Auto Lighting Optimizer"),
            Adaptive::unknown("Highlight Tone Priority"),
        ]
    );
    assert!(!s.is_fixed());
    assert_eq!(s.peripheral_correction, None);
}

#[test]
fn canon_auto_has_no_group() {
    let s = canon_note(135, 3, 0, 0, None);
    assert_eq!(s.style.as_deref(), Some("Auto"));
    assert_eq!(s.group_key(), None);
    assert!(!s.is_fixed());
}

#[test]
fn canon_user_style_takes_its_base() {
    let one = canon_note(0x21, 3, 0, 0, None);
    assert_eq!(one.style.as_deref(), Some("User Def. 1"));
    assert_eq!(one.base.as_deref(), Some("Standard"));
    assert!(one.is_fixed());
    let two = canon_note(0x22, 3, 0, 0, None);
    assert_eq!(two.base.as_deref(), Some("Auto"));
    assert_eq!(two.group_key(), None);
}

#[test]
fn canon_unknown_style_is_named_by_code_and_not_fitted() {
    let s = canon_note(0x99, 3, 0, 0, None);
    assert_eq!(s.style.as_deref(), Some("Unknown (153)"));
    assert_eq!(s.group_key(), None);
}

#[test]
fn canon_peripheral_prefers_vignetting_corr2() {
    assert_eq!(
        canon_note(133, 3, 0, 0, Some(1)).peripheral_correction,
        Some(true)
    );
    assert_eq!(
        canon_note(133, 3, 0, 1, Some(0)).peripheral_correction,
        Some(false)
    );
    assert_eq!(
        canon_note(133, 3, 0, 1, None).peripheral_correction,
        Some(true)
    );
    assert_eq!(
        canon_note(133, 3, 0, 0, None).peripheral_correction,
        Some(false)
    );
}

#[test]
fn canon_names_follow_exiv2() {
    let names: Vec<_> = (0x81..=0x88).map(|c| canon_style_name(c).0).collect();
    assert_eq!(
        names,
        [
            "Standard",
            "Portrait",
            "Landscape",
            "Neutral",
            "Faithful",
            "Monochrome",
            "Auto",
            "Fine Detail"
        ]
    );
}

/// A CMT3 box's TIFF holding the four records the capture modes
/// are read from, each value at the index exiv2's tables give it
/// and every other element a marker that is never the answer.
pub(crate) fn mode_note(shutter: i16, htp: i32, lenr: i32, dpr: i32, hdr: i32) -> Vec<u8> {
    mode_note_as(true, [shutter, 0], [htp, lenr, dpr, hdr], None, false)
}

/// [`mode_note`] in either byte order (`modes` HTP, LENR, DPR, and
/// HDR), with an `extra` entry of the tag and type given, count 1,
/// whose value is the offset of a one-entry directory after the data,
/// and with the next-directory word pointing to that one when
/// `next`. Every offset in it lies inside the note.
fn mode_note_as(
    le: bool,
    [shutter, _]: [i16; 2],
    [htp, lenr, dpr, hdr]: [i32; 4],
    extra: Option<(u16, u16)>,
    next: bool,
) -> Vec<u8> {
    let u16b = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let u32b = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let i16b = |v: i16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let i32b = |v: i32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    // (tag, type, count, bytes)
    let mut file_info = [-7i16; 24];
    file_info[3] = 1;
    file_info[23] = shutter;
    let mut lighting = [-7i32; 12];
    lighting[3] = htp;
    lighting[4] = lenr;
    lighting[11] = dpr;
    let entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
        (
            0x0093,
            8,
            24,
            file_info.iter().flat_map(|&v| i16b(v)).collect(),
        ),
        (
            0x009a,
            4,
            5,
            [0u32, 6000, 4000, 0, 0]
                .iter()
                .flat_map(|&v| u32b(v))
                .collect(),
        ),
        (
            0x4018,
            9,
            12,
            lighting.iter().flat_map(|&v| i32b(v)).collect(),
        ),
        (
            0x4025,
            9,
            2,
            [-7i32, hdr].iter().flat_map(|&v| i32b(v)).collect(),
        ),
    ];
    let n = entries.len() + usize::from(extra.is_some());
    let ifd_len = 2 + n * 12 + 4;
    let empty_at = (8 + ifd_len + entries.iter().map(|e| e.3.len()).sum::<usize>()) as u32;
    let mut out = if le { b"II*\0" } else { b"MM\0*" }.to_vec();
    out.extend_from_slice(&u32b(8));
    let mut data_at = 8 + ifd_len;
    let mut data = Vec::new();
    out.extend_from_slice(&u16b(n as u16));
    for (tag, typ, count, bytes) in &entries {
        out.extend_from_slice(&u16b(*tag));
        out.extend_from_slice(&u16b(*typ));
        out.extend_from_slice(&u32b(*count));
        out.extend_from_slice(&u32b(data_at as u32));
        data_at += bytes.len();
        data.extend_from_slice(bytes);
    }
    if let Some((tag, typ)) = extra {
        out.extend_from_slice(&u16b(tag));
        out.extend_from_slice(&u16b(typ));
        out.extend_from_slice(&u32b(1));
        out.extend_from_slice(&u32b(empty_at));
    }
    out.extend_from_slice(&u32b(if next { empty_at } else { 0 }));
    out.extend_from_slice(&data);
    assert_eq!(out.len(), empty_at as usize);
    if extra.is_none() && !next {
        return out;
    }
    // The directory pointed to: one short (rawler wants an entry),
    // no next.
    out.extend_from_slice(&u16b(1));
    out.extend_from_slice(&u16b(0x0001));
    out.extend_from_slice(&u16b(3));
    out.extend_from_slice(&u32b(1));
    out.extend_from_slice(&u32b(0));
    out.extend_from_slice(&u32b(0));
    out
}

/// A note rawler reads but [`note_fits`] refuses has no modes, so a
/// note pointing anywhere but its own values is never walked; one
/// in big-endian order is read as the little-endian one. Without
/// the check each refused note here would be read.
#[test]
fn a_note_pointing_past_its_values_is_refused() {
    let read = |note: &[u8]| {
        let tiff = GenericTiffReader::new_with_buffer(note, 0, 0, None).unwrap();
        modes_of(&tiff)
    };
    let on = ([2, 0], [1, 2, 1, 1]);
    let want = canon_modes_of_note(&mode_note(2, 1, 2, 1, 1)).unwrap();
    let big = mode_note_as(false, on.0, on.1, None, false);
    assert_eq!(read(&big), want);
    assert_eq!(canon_modes_of_note(&big), Some(want));
    for (what, extra, next) in [
        ("a next directory", None, true),
        ("SubIFDs", Some((0x014a, 4)), false),
        ("the Exif pointer", Some((0x8769, 4)), false),
        ("a directory value", Some((0x7777, 13)), false),
    ] {
        for le in [true, false] {
            let note = mode_note_as(le, on.0, on.1, extra, next);
            assert_eq!(read(&note), want, "{what}: rawler reads it");
            assert_eq!(canon_modes_of_note(&note), None, "{what}");
        }
    }
}

/// Each mode is read at its own index, as exiv2's tables have it:
/// a value moved to a neighbor is read as the marker, never as off.
#[test]
fn the_capture_modes_are_read_at_their_indexes() {
    let modes = canon_modes_of_note(&mode_note(2, 1, 2, 1, 1)).unwrap();
    assert_eq!(
        modes,
        CanonModes {
            shutter: Some(2),
            highlight_tone_priority: Some(1),
            long_exposure_nr: Some(2),
            dual_pixel_raw: Some(1),
            hdr: Some(1),
            bracket: Some(1),
            aspect: Some((0, 6000, 4000)),
        }
    );
    // The exposure's and the ISO's brackets, and no other.
    for (bracket, want) in [
        (Some(1), Some(true)),
        (Some(3), Some(true)),
        (Some(0), Some(false)),
        (Some(2), Some(false)),
        (Some(4), Some(false)),
        (Some(-7), None),
        (None, None),
    ] {
        assert_eq!(brackets_of(&CanonModes { bracket, ..modes }), want);
    }
    let off = canon_modes_of_note(&mode_note(0, 0, 0, 0, 0)).unwrap();
    assert_eq!(off.highlight_tone_priority, Some(0));
    assert_eq!(off.hdr, Some(0));
    // Not a TIFF, no modes; a TIFF with none of the records, none said.
    assert_eq!(canon_modes_of_note(b"not a tiff"), None);
    let empty = canon_modes_of_note(&mode_note(0, 0, 0, 0, 0)[..8]);
    assert!(empty.is_none_or(|m| m.shutter.is_none() && m.aspect.is_none()));
}

/// The fuzz target's checks on its seed cut short at every length
/// and with every byte flipped: never a panic, the same answer twice.
#[test]
fn mutated_notes_never_panic() {
    let seed = mode_note(2, 1, 2, 1, 1);
    for n in 0..seed.len() {
        let _ = canon_modes_of_note(&seed[..n]);
    }
    for i in 0..seed.len() {
        for bit in 0..8 {
            let mut m = seed.clone();
            m[i] ^= 1 << bit;
            assert_eq!(canon_modes_of_note(&m), canon_modes_of_note(&m));
        }
    }
}

/// Writes the fuzz target's seed (a note with every mode on) into the
/// folder `GREYCARD_MODES_SEEDS` names.
#[test]
#[ignore]
fn write_mode_seeds() {
    let Some(dir) = std::env::var_os("GREYCARD_MODES_SEEDS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::write(dir.join("seed-note-modes-on"), mode_note(2, 1, 2, 1, 1)).unwrap();
    std::fs::write(dir.join("seed-note-modes-off"), mode_note(1, 0, 0, 0, 0)).unwrap();
}

#[test]
fn a_truncated_cr3_says_what_was_read() {
    let mut bytes = 24u32.to_be_bytes().to_vec();
    bytes.extend_from_slice(b"ftypcrx \0\0\0\x01crx isom");
    bytes.extend_from_slice(&1000u32.to_be_bytes());
    bytes.extend_from_slice(b"moov");
    let Err(Error::Decode(message)) = canon_cr3(Cursor::new(bytes)) else {
        panic!("a truncated CR3 is an error");
    };
    assert!(message.starts_with("reading the CR3 boxes: "), "{message}");
    assert!(!message.contains("DNG"), "{message}");
}
