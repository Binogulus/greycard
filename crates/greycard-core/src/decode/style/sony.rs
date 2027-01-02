//! Sony's Creative Style or Creative Look.
//!
//! The tag numbers, array indexes, and the names of their values
//! follow exiv2's `src/sonymn_int.cpp` at
//! <https://github.com/Exiv2/exiv2>, GPL-2.0-or-later, copyright the
//! Exiv2 authors.

use std::io::{Read, Seek};

use super::camera_style::{Adaptive, CameraStyle, Maker};
use super::tiff::{Field, Tiff, find, int_tag};
use crate::error::Result;

// Sony. An ARW's maker note is a bare IFD in the file's byte order with
// offsets from the file's start; a compact's begins "SONY DSC " and
// three NULs first. Tag numbers and values are exiv2's (its Sony1 and
// Sony2 groups, and the scene modes of its Minolta tables).

pub(super) const SONY_AUTO_HDR: u16 = 0x200a;
pub(super) const SONY_PICTURE_EFFECT: u16 = 0x200e;
pub(super) const SONY_VIGNETTING_CORRECTION: u16 = 0x2011;
pub(super) const SONY_CREATIVE_STYLE: u16 = 0xb020;
pub(super) const SONY_SCENE_MODE: u16 = 0xb023;
pub(super) const SONY_DYNAMIC_RANGE_OPTIMIZER: u16 = 0xb025;
pub(super) const SONY_INTELLIGENT_AUTO: u16 = 0xb052;

/// A Creative Style as the camera writes it, by exiv2's name for it.
/// The Creative Look bodies write their looks' short names, ST as
/// "Standard", FL, IN, SH and VV2 as themselves.
fn sony_style_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "AdobeRGB" => "Adobe RGB",
        "Autumnleaves" => "Autumn leaves",
        "BW" => "Black and White",
        "Clear" => "Clear",
        "Deep" => "Deep",
        "FL" => "FL",
        "IN" => "IN",
        "Landscape" => "Landscape",
        "Light" => "Light",
        "Neutral" => "Neutral",
        "None" => "None",
        "Portrait" => "Portrait",
        "Real" => "Real",
        "SH" => "SH",
        "Sepia" => "Sepia",
        "Standard" => "Standard",
        "Sunset" => "Sunset",
        "Vivid" => "Vivid",
        "VV2" => "VV2",
        _ => return None,
    })
}

pub(super) fn sony_from_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    note: &Field,
) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Sony);
    let head = tiff.read_at(note.at, 12)?;
    let at = match head.starts_with(b"SONY ") {
        true => note.at + 12,
        false => note.at,
    };
    let ifd = tiff.ifd(at, 0, note.endian)?;
    let int = |tiff: &mut Tiff<R>, tag| int_tag(tiff, &ifd, tag);

    let code = find(&ifd, SONY_CREATIVE_STYLE).and_then(|f| tiff.ascii(&f));
    match code.as_deref().map(|c| (c, sony_style_name(c))) {
        // Written where no Creative Style applies.
        Some((_, Some("None"))) | None => {}
        Some((_, Some(name))) => {
            style.style = Some(name.to_string());
            style.style_fixed = true;
        }
        Some((code, None)) => style.style = Some(format!("Unknown ({code})")),
    }

    // 0 Off; 1 Standard, 2 Advanced Auto, 3 Auto, 8 to 12 Advanced Lv1
    // to Lv5, 16 to 20 Lv1 to Lv5, every one a tone curve bent to the
    // scene or a fixed lift of the shadows.
    const DRO: &str = "Dynamic Range Optimizer";
    style
        .adaptive
        .push(match int(tiff, SONY_DYNAMIC_RANGE_OPTIMIZER) {
            Some(0) => Adaptive::known(DRO, false),
            Some(1..=3 | 8..=12 | 16..=20) => Adaptive::known(DRO, true),
            _ => Adaptive::unknown(DRO),
        });
    // The low byte: 0 Off, 1 Auto, 0x10 to 0x1a 1.0 to 6.0 EV. The
    // bodies without it do not write the tag, so absence is off.
    const HDR: &str = "Auto HDR";
    style.adaptive.push(match int(tiff, SONY_AUTO_HDR) {
        None => Adaptive::known(HDR, false),
        Some(v) => match v & 0xff {
            0 => Adaptive::known(HDR, false),
            0x01 | 0x10..=0x1a => Adaptive::known(HDR, true),
            _ => Adaptive::unknown(HDR),
        },
    });
    // 0 Standard; the scene modes and Auto, Auto+ and Superior Auto
    // render by the scene in place of the Creative Style. 21 is SLT's
    // Continuous Priority AE, a drive mode that leaves the style alone.
    const SCENE: &str = "Scene Mode";
    style.adaptive.push(match int(tiff, SONY_SCENE_MODE) {
        None | Some(0 | 21) => Adaptive::known(SCENE, false),
        Some(1..=9 | 16..=20 | 22..=28 | 33) => Adaptive::known(SCENE, true),
        _ => Adaptive::unknown(SCENE),
    });
    // 0 Off, 1 On, 2 Advanced.
    const IA: &str = "Intelligent Auto";
    style.adaptive.push(match int(tiff, SONY_INTELLIGENT_AUTO) {
        None | Some(0) => Adaptive::known(IA, false),
        Some(1 | 2) => Adaptive::known(IA, true),
        _ => Adaptive::unknown(IA),
    });
    // 0 Off; every other value of exiv2's table is an effect (Toy
    // Camera, Posterization, HDR Painting) drawn over the style.
    const EFFECT: &str = "Picture Effect";
    style.adaptive.push(match int(tiff, SONY_PICTURE_EFFECT) {
        None | Some(0) => Adaptive::known(EFFECT, false),
        Some(1..=10 | 13 | 16..=20 | 32..=34 | 48..=54 | 64..=66 | 80 | 97 | 98 | 112..=114) => {
            Adaptive::known(EFFECT, true)
        }
        _ => Adaptive::unknown(EFFECT),
    });
    // Every one after the DRO renders in place of the Creative Style
    // or over it.
    for a in &mut style.adaptive[1..] {
        *a = a.replacing();
    }

    // 0 Off, 2 Auto, 0xffffffff n/a.
    style.peripheral_correction = match int(tiff, SONY_VIGNETTING_CORRECTION) {
        Some(0) => Some(false),
        Some(2) => Some(true),
        _ => None,
    };

    Ok(style)
}

#[cfg(test)]
mod tests {
    use super::super::camera_style::AdaptiveKind;
    use super::super::tests::{
        arw, ascii, ifd_bytes, long, raw_file, read_bytes, short, sony_base, sony_with,
    };
    use super::*;

    #[test]
    fn sony_neutral_with_dro_off_is_fixed() {
        let s = arw(&sony_base());
        assert_eq!(s.maker, Maker::Sony);
        assert_eq!(s.style.as_deref(), Some("Neutral"));
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Dynamic Range Optimizer", false),
                Adaptive::known("Auto HDR", false).replacing(),
                Adaptive::known("Scene Mode", false).replacing(),
                Adaptive::known("Intelligent Auto", false).replacing(),
                Adaptive::known("Picture Effect", false).replacing(),
            ]
        );
        assert_eq!(s.peripheral_correction, Some(true));
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Sony Neutral"));
        // The bodies without Auto HDR, a scene mode tag, Intelligent
        // Auto or Picture Effect write none of them.
        let older: Vec<_> = sony_base()
            .into_iter()
            .filter(|e| [SONY_CREATIVE_STYLE, SONY_DYNAMIC_RANGE_OPTIMIZER].contains(&e.0))
            .collect();
        let older = arw(&older);
        assert!(older.is_fixed());
        assert_eq!(older.peripheral_correction, None);
    }

    #[test]
    fn sony_dro_and_the_auto_modes_are_adaptive() {
        for (v, expected) in [
            (Some(3), Adaptive::known("Dynamic Range Optimizer", true)),
            (Some(1), Adaptive::known("Dynamic Range Optimizer", true)),
            (Some(20), Adaptive::known("Dynamic Range Optimizer", true)),
            (Some(4), Adaptive::unknown("Dynamic Range Optimizer")),
            (None, Adaptive::unknown("Dynamic Range Optimizer")),
        ] {
            let s = sony_with(
                SONY_DYNAMIC_RANGE_OPTIMIZER,
                v.map(|v| long(SONY_DYNAMIC_RANGE_OPTIMIZER, v)),
            );
            assert_eq!(s.adaptive[0], expected, "{v:?}");
            assert!(!s.is_fixed(), "{v:?}");
            // DRO bends the tone and keeps the frame in Neutral's group,
            // where it can fill a group short of fixed frames; a DRO
            // not known does not.
            let group = expected.known.then_some("Sony Neutral");
            assert_eq!(s.group_key().as_deref(), group, "{v:?}");
        }
        // Each of these renders in place of the style: of no group.
        for (tag, entry, index) in [
            (SONY_AUTO_HDR, long(SONY_AUTO_HDR, 0x0001_0012), 1),
            (SONY_SCENE_MODE, long(SONY_SCENE_MODE, 16), 2),
            (SONY_SCENE_MODE, long(SONY_SCENE_MODE, 24), 2),
            (SONY_INTELLIGENT_AUTO, short(SONY_INTELLIGENT_AUTO, 1), 3),
            (SONY_PICTURE_EFFECT, short(SONY_PICTURE_EFFECT, 1), 4),
        ] {
            let s = sony_with(tag, Some(entry));
            assert!(s.adaptive[index].on, "{tag:#x}");
            assert!(s.adaptive[index].known, "{tag:#x}");
            assert_eq!(s.adaptive[index].kind, AdaptiveKind::Replaces);
            assert!(!s.is_fixed(), "{tag:#x}");
            assert_eq!(s.group_key(), None, "{tag:#x}");
        }
        for (tag, entry, index) in [
            (SONY_SCENE_MODE, long(SONY_SCENE_MODE, 0xffff), 2),
            (SONY_PICTURE_EFFECT, short(SONY_PICTURE_EFFECT, 11), 4),
        ] {
            let s = sony_with(tag, Some(entry));
            assert!(!s.adaptive[index].known, "{tag:#x}");
            assert!(!s.is_fixed(), "{tag:#x}");
            assert_eq!(s.group_key(), None, "{tag:#x}");
        }
        // SLT's Continuous Priority AE leaves the style alone.
        assert!(sony_with(SONY_SCENE_MODE, Some(long(SONY_SCENE_MODE, 21))).is_fixed());
    }

    #[test]
    fn sony_style_names_follow_exiv2() {
        let named =
            |code: &str| sony_with(SONY_CREATIVE_STYLE, Some(ascii(SONY_CREATIVE_STYLE, code)));
        let bw = named("BW");
        assert_eq!(bw.style.as_deref(), Some("Black and White"));
        assert!(bw.is_fixed());
        let unknown = named("XX");
        assert_eq!(unknown.style.as_deref(), Some("Unknown (XX)"));
        assert_eq!(unknown.group_key(), None);
        assert_eq!(named("None").style, None);
        assert_eq!(sony_with(SONY_CREATIVE_STYLE, None).style, None);
    }

    #[test]
    fn sony_note_with_its_header_is_read() {
        let bytes = raw_file("SONY", |at| {
            let mut note = b"SONY DSC \0\0\0".to_vec();
            note.extend(ifd_bytes(at + 12, &sony_base()));
            note
        });
        let s = read_bytes(bytes).unwrap().unwrap();
        assert_eq!(s.group_key().as_deref(), Some("Sony Neutral"));
    }
}
