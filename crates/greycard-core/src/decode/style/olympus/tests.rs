use super::*;
use std::path::Path;

use super::super::camera_style::AdaptiveKind;
use super::super::tests::{
    LONG, OM_SYSTEM, SHORT, SSHORT, UNDEFINED, i16s, i32s, ifd_bytes, ifd_bytes_in, long,
    olympus_base, orf, orf_with, raw_file, read_bytes, short, shorts, sshorts,
};

/// The scrubbed heads of five OM-1 ORFs, one a Picture Mode, all
/// with Gradation Normal, no Art Filter, no scene mode and shading
/// compensation off: each a fixed style and a group of its own.
/// Each head is cut at 12,632 bytes, after the last Camera Settings
/// value read, with every byte zeroed but the TIFF header, the
/// tag, type and count of each entry of IFD0, the Exif IFD, the
/// maker note's IFD and its Camera Settings IFD, the value fields
/// the reader follows or reads, the Make, the note's 16-byte header
/// and the Camera Settings values read: about 735 bytes not zero,
/// and no picture, thumbnail, date or serial number.
#[test]
fn olympus_om1_heads_read_their_picture_modes() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for (file, name) in [
        ("monotone", "Monotone"),
        ("muted", "Muted"),
        ("natural", "Natural"),
        ("portrait", "Portrait"),
        ("vivid", "Vivid"),
    ] {
        let path = fixtures.join(format!("scrubbed-om1-{file}-head.ORF"));
        let s = CameraStyle::read(&path).unwrap().unwrap();
        assert_eq!(s.maker, Maker::OmDigital, "{file}");
        assert_eq!(s.style.as_deref(), Some(name), "{file}");
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Gradation", false),
                Adaptive::known("Art Filter", false).replacing(),
                Adaptive::known("Magic Filter", false).replacing(),
                Adaptive::known("Scene Mode", false).replacing(),
                Adaptive::known("Stacked Image", false).replacing(),
            ],
            "{file}"
        );
        assert_eq!(s.peripheral_correction, Some(false), "{file}");
        assert!(s.is_fixed(), "{file}");
        assert_eq!(
            s.group_key(),
            Some(format!("OM Digital Solutions {name}")),
            "{file}"
        );
    }
}

fn olympus_with(tag: u16, entry: Option<(u16, u16, u32, Vec<u8>)>) -> CameraStyle {
    let mut entries: Vec<_> = olympus_base().into_iter().filter(|e| e.0 != tag).collect();
    entries.extend(entry);
    orf(&entries)
}

#[test]
fn olympus_vivid_with_gradation_normal_is_fixed() {
    let s = orf(&olympus_base());
    assert_eq!(s.style.as_deref(), Some("Vivid"));
    assert!(s.is_fixed());
    assert_eq!(s.group_key().as_deref(), Some("OM Digital Solutions Vivid"));
    // The same note under an Olympus header and Make.
    for header in [&b"OLYMPUS\0II\x03\0"[..], &b"OLYMP\0\x01\0"[..]] {
        let bytes = orf_with("OLYMPUS IMAGING CORP.", header, &olympus_base());
        let s = read_bytes(bytes).unwrap().unwrap();
        assert_eq!(s.maker, Maker::Olympus);
        assert_eq!(s.group_key().as_deref(), Some("Olympus Vivid"));
        assert!(s.is_fixed());
    }
}

#[test]
fn olympus_gradation_bends_the_tone_and_what_it_cannot_name_is_not_known() {
    let gradation = |v: &[i16]| {
        olympus_with(OLYMPUS_GRADATION, Some(sshorts(OLYMPUS_GRADATION, v))).adaptive[0]
    };
    // Low Key and High Key: on, a tone curve; the frame keeps its
    // group and is not fixed.
    for v in [[-1, -1, 1, 0], [1, -1, 1, 0]] {
        assert_eq!(gradation(&v), Adaptive::known("Gradation", true), "{v:?}");
        let s = olympus_with(OLYMPUS_GRADATION, Some(sshorts(OLYMPUS_GRADATION, &v)));
        assert!(!s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("OM Digital Solutions Vivid"));
    }
    // The older bodies' three values.
    assert_eq!(gradation(&[0, -1, 1]), Adaptive::known("Gradation", false));
    assert_eq!(
        gradation(&[0, -1, 1, 0]),
        Adaptive::known("Gradation", false)
    );
    // Auto (an OM-1's "0 -1 1 1") and any key the camera chose: on,
    // the frame in its group as High Key's is.
    for v in [[0, -1, 1, 1], [-1, -1, 1, 1], [1, -1, 1, 1]] {
        assert_eq!(gradation(&v), Adaptive::known("Gradation", true), "{v:?}");
        let s = olympus_with(OLYMPUS_GRADATION, Some(sshorts(OLYMPUS_GRADATION, &v)));
        assert!(!s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("OM Digital Solutions Vivid"));
    }
    // A value exiv2 does not name, and no tag.
    for v in [
        &[2, -1, 1, 0][..],
        &[2, -1, 1, 1],
        &[0, -1, 1, 2],
        &[0, -1, 1, -1],
        &[0, 0, 0, 0],
        &[0, -1, 1, 1, 0],
    ] {
        assert_eq!(gradation(v), Adaptive::unknown("Gradation"), "{v:?}");
    }
    let none = olympus_with(OLYMPUS_GRADATION, None);
    assert_eq!(none.adaptive[0], Adaptive::unknown("Gradation"));
    assert_eq!(none.group_key(), None);
}

#[test]
fn olympus_art_filters_scenes_and_stacks_take_the_frame_out_of_its_group() {
    for (tag, entry, index) in [
        (
            OLYMPUS_ART_FILTER,
            shorts(OLYMPUS_ART_FILTER, &[2, 0, 0, 0]),
            1,
        ),
        (
            OLYMPUS_ART_FILTER,
            shorts(OLYMPUS_ART_FILTER, &[39, 0, 0, 2]),
            1,
        ),
        (
            OLYMPUS_MAGIC_FILTER,
            shorts(OLYMPUS_MAGIC_FILTER, &[12, 0, 0, 0]),
            2,
        ),
        (OLYMPUS_SCENE_MODE, short(OLYMPUS_SCENE_MODE, 8), 3),
        (
            OLYMPUS_STACKED_IMAGE,
            (OLYMPUS_STACKED_IMAGE, LONG, 2, i32s(&[5, 4])),
            4,
        ),
        (
            OLYMPUS_STACKED_IMAGE,
            (OLYMPUS_STACKED_IMAGE, LONG, 2, i32s(&[3, 8])),
            4,
        ),
        // An OM-1's hand-held High Res Shot (`.ORF`); its base
        // frame (`.ORI`) says "0 0", as `olympus_base` does.
        (
            OLYMPUS_STACKED_IMAGE,
            (OLYMPUS_STACKED_IMAGE, LONG, 2, i32s(&[11, 12])),
            4,
        ),
    ] {
        let s = olympus_with(tag, Some(entry));
        let a = s.adaptive[index];
        assert!(a.on && a.known, "{tag:#x}");
        assert_eq!(a.kind, AdaptiveKind::Replaces, "{tag:#x}");
        assert_eq!(s.group_key(), None, "{tag:#x}");
    }
    // Codes exiv2 does not name, and a scene mode not written: not
    // known, so of no group.
    for (tag, entry, index) in [
        (
            OLYMPUS_ART_FILTER,
            Some(shorts(OLYMPUS_ART_FILTER, &[7, 0, 0, 0])),
            1,
        ),
        (OLYMPUS_SCENE_MODE, Some(short(OLYMPUS_SCENE_MODE, 21)), 3),
        (OLYMPUS_SCENE_MODE, None, 3),
        (
            OLYMPUS_STACKED_IMAGE,
            Some(short(OLYMPUS_STACKED_IMAGE, 0)),
            4,
        ),
    ] {
        let s = olympus_with(tag, entry);
        assert!(!s.adaptive[index].known, "{tag:#x}");
        assert_eq!(s.group_key(), None, "{tag:#x}");
    }
    // The bodies without Art Filters or the stacked modes do not
    // write them.
    assert!(olympus_with(OLYMPUS_ART_FILTER, None).is_fixed());
    assert!(olympus_with(OLYMPUS_STACKED_IMAGE, None).is_fixed());
}

#[test]
fn olympus_tone_levels_are_listed_only_when_moved() {
    let mut levels = vec![0i16; 28];
    levels[..12].copy_from_slice(&[-31999, -2, -7, 7, -31998, 0, -7, 7, -31997, 3, -7, 7]);
    let s = olympus_with(
        OLYMPUS_TONE_LEVEL,
        Some(sshorts(OLYMPUS_TONE_LEVEL, &levels)),
    );
    assert_eq!(
        s.adaptive[5..],
        [
            Adaptive::known("Highlight Tone", true),
            Adaptive::known("Midtone", true),
        ]
    );
    assert!(!s.is_fixed());
    assert_eq!(s.group_key().as_deref(), Some("OM Digital Solutions Vivid"));
    assert!(olympus_with(OLYMPUS_TONE_LEVEL, None).is_fixed());
}

/// Tone Level and Gradation stored as SHORT rather than SSHORT read
/// the same: a moved highlight is listed, Low Key is on.
#[test]
fn olympus_signed_tags_stored_unsigned_read_the_same() {
    let as_short = |tag: u16, v: &[i16]| (tag, SHORT, v.len() as u32, i16s(v));
    let mut levels = vec![0i16; 28];
    levels[..4].copy_from_slice(&[-31999, -2, -7, 7]);
    let s = olympus_with(
        OLYMPUS_TONE_LEVEL,
        Some(as_short(OLYMPUS_TONE_LEVEL, &levels)),
    );
    assert_eq!(s.adaptive[5..], [Adaptive::known("Highlight Tone", true)]);
    assert!(!s.is_fixed());
    let s = olympus_with(
        OLYMPUS_GRADATION,
        Some(as_short(OLYMPUS_GRADATION, &[-1, -1, 1, 0])),
    );
    assert_eq!(s.adaptive[0], Adaptive::known("Gradation", true));
    assert!(!s.is_fixed());
}

/// The older bodies' Camera Settings as an UNDEFINED block that is
/// the IFD itself, its values' offsets from the note's start.
#[test]
fn olympus_camera_settings_as_an_undefined_block() {
    let bytes = raw_file("OLYMPUS IMAGING CORP.", |_| {
        let header = b"OLYMPUS\0II\x03\0";
        // The note's IFD at 12, one entry and no inline value: 18
        // bytes, the block's data right after it.
        let cs_at = header.len() + 18;
        let block = ifd_bytes(cs_at, &olympus_base());
        let mut note = header.to_vec();
        note.extend(ifd_bytes(
            header.len(),
            &[(
                OLYMPUS_CAMERA_SETTINGS,
                UNDEFINED,
                block.len() as u32,
                block,
            )],
        ));
        note
    });
    let s = read_bytes(bytes).unwrap().unwrap();
    assert_eq!(s.group_key().as_deref(), Some("Olympus Vivid"));
    assert!(s.is_fixed());
}

/// A big-endian "OLYMPUS" note in a little-endian file.
#[test]
fn olympus_big_endian_note() {
    let bytes = raw_file("OLYMPUS CORPORATION", |_| {
        let header = b"OLYMPUS\0MM\x03\0";
        let cs_at = header.len() + 18;
        let be16 = |v: &[i16]| v.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<_>>();
        let cs = [
            (OLYMPUS_PICTURE_MODE, SHORT, 2, be16(&[1, 2])),
            (OLYMPUS_GRADATION, SSHORT, 4, be16(&[0, -1, 1, 0])),
            (OLYMPUS_ART_FILTER, SHORT, 4, be16(&[0, 0, 0, 0])),
            (OLYMPUS_SCENE_MODE, SHORT, 1, be16(&[0])),
            (OLYMPUS_SHADING_COMPENSATION, SHORT, 1, be16(&[1])),
        ];
        let mut note = header.to_vec();
        note.extend(ifd_bytes_in(
            header.len(),
            &[(
                OLYMPUS_CAMERA_SETTINGS,
                LONG,
                1,
                (cs_at as u32).to_be_bytes().to_vec(),
            )],
            true,
        ));
        note.extend(ifd_bytes_in(cs_at, &cs, true));
        note
    });
    let s = read_bytes(bytes).unwrap().unwrap();
    assert_eq!(s.style.as_deref(), Some("Vivid"));
    assert_eq!(s.peripheral_correction, Some(true));
    assert!(s.is_fixed());
    assert_eq!(s.group_key().as_deref(), Some("Olympus Vivid"));
}

#[test]
fn olympus_modes_that_adapt_or_are_the_users_own_are_not_fitted() {
    let mode = |code: u16| {
        olympus_with(
            OLYMPUS_PICTURE_MODE,
            Some(shorts(OLYMPUS_PICTURE_MODE, &[code, 2])),
        )
    };
    for (code, name) in [
        (5, "i-Enhance"),
        (6, "e-Portrait"),
        (7, "Color Creator"),
        (9, "Color Profile 1"),
        (14, "Monochrome Profile 3"),
        (8, "Unknown (8)"),
        (17, "Unknown (17)"),
    ] {
        let s = mode(code);
        assert_eq!(s.style.as_deref(), Some(name));
        assert_eq!(s.group_key(), None, "{name}");
    }
    for (code, name) in [
        (2, "Natural"),
        (3, "Muted"),
        (4, "Portrait"),
        (512, "Sepia"),
    ] {
        assert_eq!(
            mode(code).group_key(),
            Some(format!("OM Digital Solutions {name}"))
        );
    }
    assert_eq!(olympus_with(OLYMPUS_PICTURE_MODE, None).style, None);
}

#[test]
fn olympus_monotone_takes_its_filter_and_tone() {
    let monotone = |filter: Option<i16>, tone: Option<i16>| {
        let mut entries: Vec<_> = olympus_base()
            .into_iter()
            .filter(|e| e.0 != OLYMPUS_PICTURE_MODE)
            .collect();
        entries.push(shorts(OLYMPUS_PICTURE_MODE, &[256, 2]));
        entries.extend(filter.map(|v| sshorts(OLYMPUS_BW_FILTER, &[v])));
        entries.extend(tone.map(|v| sshorts(OLYMPUS_PICTURE_TONE, &[v])));
        orf(&entries)
    };
    for (filter, tone, name) in [
        (1, 1, "Monotone"),
        (4, 1, "Monotone + Red Filter"),
        (1, 2, "Monotone + Sepia Tone"),
        (2, 3, "Monotone + Yellow Filter + Blue Tone"),
    ] {
        let s = monotone(Some(filter), Some(tone));
        assert_eq!(s.style.as_deref(), Some(name));
        assert!(s.is_fixed(), "{name}");
    }
    for (filter, tone) in [(Some(0), Some(0)), (Some(9), Some(1)), (None, Some(1))] {
        let s = monotone(filter, tone);
        assert_eq!(s.style.as_deref(), Some("Monotone"));
        assert_eq!(s.group_key(), None, "{filter:?} {tone:?}");
    }
}

#[test]
fn olympus_notes_it_cannot_read_are_bare() {
    // An unknown header, and a note with no Camera Settings.
    let other = raw_file("OM Digital Solutions", |_| {
        b"SOMETHING ELSE\0\0\0\0\0\0".to_vec()
    });
    assert_eq!(
        read_bytes(other).unwrap(),
        Some(CameraStyle::bare(Maker::OmDigital))
    );
    let no_cs = raw_file("OLYMPUS CORPORATION", |_| {
        let mut note = OM_SYSTEM.to_vec();
        note.extend(ifd_bytes(16, &[short(0x0200, 0)]));
        note
    });
    assert_eq!(
        read_bytes(no_cs).unwrap(),
        Some(CameraStyle::bare(Maker::Olympus))
    );
    // A Camera Settings pointer past the end is an error.
    let past = raw_file("OM Digital Solutions", |_| {
        let mut note = OM_SYSTEM.to_vec();
        note.extend(ifd_bytes(16, &[long(OLYMPUS_CAMERA_SETTINGS, 1 << 30)]));
        note
    });
    assert!(read_bytes(past).is_err());
}
