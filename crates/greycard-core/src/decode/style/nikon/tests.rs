use super::*;
use std::io::Cursor;

use super::super::camera_style::AdaptiveKind;
use super::super::tests::{
    ASCII, SHORT, UNDEFINED, ascii, be_short, ifd_bytes, ifd_bytes_in, nef, nef_in,
    nef_with_world_time, picture_control, raw_file, read_bytes, short, tiff, world_time,
};

fn nikon(pc: Option<Vec<u8>>, adl: Option<u16>, vignette: Option<u16>) -> CameraStyle {
    let mut entries = Vec::new();
    if let Some(pc) = pc {
        entries.push((NIKON_PICTURE_CONTROL, UNDEFINED, pc.len() as u32, pc));
    }
    if let Some(v) = adl {
        entries.push(be_short(NIKON_ACTIVE_D_LIGHTING, v));
    }
    if let Some(v) = vignette {
        entries.push(be_short(NIKON_VIGNETTE_CONTROL, v));
    }
    read_bytes(nef(&entries)).unwrap().unwrap()
}

#[test]
fn nikon_picture_control_in_its_three_layouts() {
    for version in ["0100", "0200", "0310"] {
        let pc = picture_control(version, "NEUTRAL", "NEUTRAL", 0x80, 0x80);
        assert_eq!(
            nikon_picture_control(&pc),
            Some(PictureControl {
                name: "NEUTRAL".into(),
                base: "NEUTRAL".into(),
                auto_adjust: Some(false),
            }),
            "{version}"
        );
        for (contrast, sat) in [(0x00, 0x80), (0x80, 0x00)] {
            let auto = picture_control(version, "STANDARD", "STANDARD", contrast, sat);
            assert_eq!(
                nikon_picture_control(&auto).unwrap().auto_adjust,
                Some(true)
            );
        }
        // A custom curve (0x01) and n/a (0xff) are not Auto.
        let user = picture_control(version, "STANDARD", "STANDARD", 0x01, 0xff);
        assert_eq!(
            nikon_picture_control(&user).unwrap().auto_adjust,
            Some(false)
        );
    }
    let mut short = picture_control("0310", "FLAT", "FLAT", 0x80, 0x80);
    short.truncate(60);
    assert_eq!(nikon_picture_control(&short).unwrap().auto_adjust, None);
    assert_eq!(nikon_picture_control(b"0400STANDARD"), None);
    assert_eq!(nikon_picture_control(b"01"), None);
}

#[test]
fn nikon_neutral_with_adl_off_is_fixed() {
    let s = nikon(
        Some(picture_control("0310", "NEUTRAL", "NEUTRAL", 0x80, 0x80)),
        Some(0),
        Some(3),
    );
    assert_eq!(s.maker, Maker::Nikon);
    assert_eq!(s.style.as_deref(), Some("Neutral"));
    assert_eq!(s.base, None);
    assert_eq!(
        s.adaptive,
        vec![
            Adaptive::known("Active D-Lighting", false),
            Adaptive::known("Auto Contrast or Saturation", false),
            Adaptive::known("Scene Mode", false).replacing(),
            Adaptive::known("Auto, Scene or Effects Program", false).replacing(),
        ]
    );
    assert_eq!(s.peripheral_correction, Some(true));
    assert!(s.is_fixed());
    assert_eq!(s.group_key().as_deref(), Some("Nikon Neutral"));
}

#[test]
fn nikon_scene_and_auto_programs_take_the_frame_out_of_its_group() {
    let pc = picture_control("0310", "NEUTRAL", "NEUTRAL", 0x80, 0x80);
    let with = |tag: u16, text: &str| {
        let mut entries = vec![
            (
                NIKON_PICTURE_CONTROL,
                UNDEFINED,
                pc.len() as u32,
                pc.clone(),
            ),
            be_short(NIKON_ACTIVE_D_LIGHTING, 0),
        ];
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        entries.push((tag, ASCII, bytes.len() as u32, bytes));
        read_bytes(nef(&entries)).unwrap().unwrap()
    };
    for (tag, index) in [(NIKON_SCENE_MODE, 2), (NIKON_VARI_PROGRAM, 3)] {
        // Spaces only, as the cameras write it on P, A, S and M.
        let off = with(tag, "                ");
        assert!(!off.adaptive[index].on, "{tag:#x}");
        assert!(off.is_fixed(), "{tag:#x}");
        let on = with(tag, "PORTRAIT");
        assert_eq!(on.adaptive[index].kind, AdaptiveKind::Replaces);
        assert!(on.adaptive[index].on && on.adaptive[index].known);
        assert_eq!(on.group_key(), None, "{tag:#x}");
    }
}

#[test]
fn a_type_one_nikon_note_is_a_maker_with_no_style() {
    let bytes = raw_file("NIKON", |_| {
        let mut note = b"Nikon\0\x01\0".to_vec();
        note.extend(ifd_bytes(8, &[short(0x0002, 1)]));
        note.resize(40, 0);
        note
    });
    assert_eq!(
        read_bytes(bytes).unwrap(),
        Some(CameraStyle::bare(Maker::Nikon))
    );
}

fn zone_of(bytes: Vec<u8>) -> Option<i32> {
    nikon_zone_stream(Cursor::new(bytes)).unwrap()
}

#[test]
fn nikon_world_time_is_the_zone_and_its_daylight_hour() {
    for big in [false, true] {
        let e = if big { Endian::Big } else { Endian::Little };
        let wt = |zone, dst| nikon_world_time(&world_time(zone, dst, big), e);
        assert_eq!(wt(-480, 0), Some(-480), "UTC-8, big {big}");
        assert_eq!(wt(-480, 1), Some(-420), "UTC-8 in summer, big {big}");
        assert_eq!(wt(330, 0), Some(330), "+05:30, big {big}");
        assert_eq!(wt(345, 0), Some(345), "+05:45, big {big}");
        assert_eq!(wt(840, 0), Some(840), "+14:00, big {big}");
        assert_eq!(wt(-720, 0), Some(-720), "-12:00, big {big}");
        assert_eq!(wt(0, 0), Some(0), "UTC, big {big}");
    }
}

#[test]
fn a_world_time_no_place_keeps_is_no_zone() {
    let e = Endian::Little;
    let wt = |zone, dst| nikon_world_time(&world_time(zone, dst, false), e);
    // Past the ends, the daylight hour included.
    assert_eq!(wt(840, 1), None, "+15:00");
    assert_eq!(wt(-780, 0), None, "-13:00");
    assert_eq!(wt(900, 0), None);
    // Not a quarter hour.
    assert_eq!(wt(-481, 0), None);
    assert_eq!(wt(7, 0), None);
    // A daylight byte that is neither off nor on.
    assert_eq!(wt(-480, 2), None);
    assert_eq!(wt(-480, 0xff), None);
    assert_eq!(wt(i16::MIN, 0), None);
    assert_eq!(wt(i16::MAX, 1), None);
    // Truncated: the zone's word with no daylight byte, half a
    // word, nothing.
    assert_eq!(nikon_world_time(&[0x20, 0xfe], e), None);
    assert_eq!(nikon_world_time(&[0x20], e), None);
    assert_eq!(nikon_world_time(&[], e), None);
    // Three bytes are enough: the date format is not read.
    assert_eq!(nikon_world_time(&[0x20, 0xfe, 1], e), Some(-420));
}

#[test]
fn a_nefs_note_says_its_zone_in_either_byte_order() {
    for big in [false, true] {
        let nef = |zone, dst| nef_with_world_time(Some(world_time(zone, dst, big)), big);
        assert_eq!(zone_of(nef(-480, 0)), Some(-480), "big {big}");
        assert_eq!(zone_of(nef(-480, 1)), Some(-420), "big {big}");
        assert_eq!(zone_of(nef(330, 0)), Some(330), "big {big}");
        assert_eq!(zone_of(nef(840, 0)), Some(840), "big {big}");
        assert_eq!(zone_of(nef(-720, 0)), Some(-720), "big {big}");
        assert_eq!(zone_of(nef(900, 0)), None, "big {big}");
        assert_eq!(zone_of(nef_with_world_time(None, big)), None);
    }
}

#[test]
fn a_world_time_read_in_the_other_byte_order_is_not_believed() {
    // -480 written little-endian in a big-endian note reads as
    // 0x20fe, 8446 minutes: no zone, not a wrong one.
    let nef = nef_with_world_time(Some(world_time(-480, 0, false)), true);
    assert_eq!(zone_of(nef), None);
}

#[test]
fn a_world_time_of_another_type_or_too_short_is_no_zone() {
    let record = world_time(-480, 0, true);
    let short = nef_in(&[(NIKON_WORLD_TIME, SHORT, 2, record.clone())], true);
    assert_eq!(zone_of(short), None);
    let two = nef_in(
        &[(NIKON_WORLD_TIME, UNDEFINED, 2, record[..2].to_vec())],
        true,
    );
    assert_eq!(zone_of(two), None);
}

#[test]
fn only_a_nikons_note_is_read_for_a_zone() {
    let entries = [(NIKON_WORLD_TIME, UNDEFINED, 4, world_time(-480, 0, true))];
    let other = raw_file("SONY", |_| {
        let mut note = b"Nikon\0\x02\x10\0\0MM\0*".to_vec();
        note.extend_from_slice(&8u32.to_be_bytes());
        note.extend(ifd_bytes_in(8, &entries, true));
        note
    });
    assert_eq!(zone_of(other), None);
    // A type 1 note has no TIFF header and is not read.
    let type_one = raw_file("NIKON", |_| {
        let mut note = b"Nikon\0\x01\0".to_vec();
        let record = world_time(-480, 0, false);
        note.extend(ifd_bytes(8, &[(NIKON_WORLD_TIME, UNDEFINED, 4, record)]));
        note.resize(40, 0);
        note
    });
    assert_eq!(zone_of(type_one), None);
    assert_eq!(zone_of(b"not a raw at all".to_vec()), None);
}

#[test]
fn a_truncated_nef_never_says_a_wrong_zone_nor_panics() {
    let whole = nef_with_world_time(Some(world_time(-480, 1, true)), true);
    assert_eq!(zone_of(whole.clone()), Some(-420));
    let mut refused = 0;
    for len in 0..whole.len() {
        match nikon_zone_stream(Cursor::new(whole[..len].to_vec())) {
            // Only the IFD's next pointer, never read, is cut.
            Ok(Some(zone)) => {
                assert_eq!(zone, -420, "cut at {len}");
                assert!(len + 4 >= whole.len(), "cut at {len}");
            }
            Ok(None) | Err(_) => refused += 1,
        }
    }
    assert!(refused >= whole.len() - 4);
}

#[test]
fn nikon_auto_and_what_is_built_on_it_are_not_fixed() {
    let auto = nikon(
        Some(picture_control("0200", "AUTO", "AUTO", 0xff, 0xff)),
        Some(0),
        Some(0),
    );
    assert_eq!(auto.style.as_deref(), Some("Auto"));
    assert_eq!(auto.group_key(), None);
    assert!(!auto.is_fixed());
    assert_eq!(auto.peripheral_correction, Some(false));

    let custom = nikon(
        Some(picture_control("0300", "MY-LOOK", "AUTO", 0x80, 0x80)),
        Some(0),
        None,
    );
    assert_eq!(custom.style.as_deref(), Some("MY-LOOK"));
    assert_eq!(custom.base.as_deref(), Some("Auto"));
    assert!(!custom.is_fixed());
    assert_eq!(custom.peripheral_correction, None);

    let vivid = nikon(
        Some(picture_control("0300", "VIVID-KR", "VIVID", 0x80, 0x8c)),
        Some(0),
        None,
    );
    assert_eq!(vivid.base.as_deref(), Some("Vivid"));
    assert!(vivid.is_fixed());
    assert_eq!(vivid.group_key().as_deref(), Some("Nikon VIVID-KR"));

    let unbased = nikon(
        Some(picture_control("0100", "MINE", "", 0x80, 0x80)),
        Some(0),
        None,
    );
    assert!(!unbased.is_fixed());
}

#[test]
fn nikon_adaptive_settings_on_or_unnamed_are_not_fixed() {
    let pc = || Some(picture_control("0310", "STANDARD", "STANDARD", 0x80, 0x80));
    for (adl, expected) in [
        (Some(1), Adaptive::known("Active D-Lighting", true)),
        (Some(3), Adaptive::known("Active D-Lighting", true)),
        (Some(7), Adaptive::known("Active D-Lighting", true)),
        (Some(65535), Adaptive::known("Active D-Lighting", true)),
        (Some(2), Adaptive::unknown("Active D-Lighting")),
        (None, Adaptive::unknown("Active D-Lighting")),
    ] {
        let s = nikon(pc(), adl, Some(3));
        assert_eq!(s.adaptive[0], expected, "{adl:?}");
        assert!(!s.is_fixed(), "{adl:?}");
        // A tone setting on keeps the group; one not known does not.
        let group = expected.known.then_some("Nikon Standard");
        assert_eq!(s.group_key().as_deref(), group, "{adl:?}");
    }
    let auto_contrast = nikon(
        Some(picture_control("0310", "STANDARD", "STANDARD", 0x00, 0x80)),
        Some(0),
        None,
    );
    assert_eq!(
        auto_contrast.adaptive[1],
        Adaptive::known("Auto Contrast or Saturation", true)
    );
    assert!(!auto_contrast.is_fixed());
    // No Picture Control at all: no style, the adjustment not known.
    let none = nikon(None, Some(0), None);
    assert_eq!(none.style, None);
    assert_eq!(
        none.adaptive[1],
        Adaptive::unknown("Auto Contrast or Saturation")
    );
}

#[test]
fn nikon_without_its_note_header_is_bare() {
    let bytes = raw_file("NIKON CORPORATION", |_| {
        b"Olympus\0\0\0\0\0\0\0\0\0\0\0".to_vec()
    });
    assert_eq!(
        read_bytes(bytes).unwrap(),
        Some(CameraStyle::bare(Maker::Nikon))
    );
    let no_exif = tiff(&[ascii(TAG_MAKE, "NIKON CORPORATION")]);
    assert_eq!(
        read_bytes(no_exif).unwrap(),
        Some(CameraStyle::bare(Maker::Nikon))
    );
}
