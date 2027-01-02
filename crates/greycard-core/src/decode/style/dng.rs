//! What a DNG's IFDs say with no decode: a merge's tag, a new edit's
//! start, and the tags that decide its own render.

use std::io::{Read, Seek};

use ::rawler::bits::Endian;

use super::tiff::{
    Field, TAG_DNG_PRIVATE_DATA, Tiff, find, note_error, tiff_ifd0, type_size, u16_of, u32_of,
};
use crate::error::{Error, Result};

/// A merge's tag from a DNG's IFD0, read as the style is, with no
/// decode: `None` for a file that is not TIFF-based, or whose
/// `DNGPrivateData` is missing or another maker's. A damaged file's
/// error says "merge tag", not the style reader's "maker note", so
/// the log tells this read from the style read that follows it.
pub(crate) fn merge_tag_stream(file: impl Read + Seek) -> Result<Option<crate::merge::Tag>> {
    read_merge_tag(file).map_err(|e| match e {
        Error::Decode(m) => Error::Decode(m.replacen("maker note: ", "merge tag: ", 1)),
        e => e,
    })
}

/// What a DNG's IFD 0 says toward a new edit's start, read with no
/// decode: whether it carries its own render,
/// its maker's `BaselineExposure` by the rule the decode's frame
/// follows ([`crate::raw::makers_baseline`]), and the body it names
/// (`Make` and `Model`, trimmed), which that baseline is weighed
/// against. Nothing for a file that is not TIFF-based.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DngStart {
    /// Whether the file carries its own render (`RawFrame::own_render`),
    /// by the rule the decode's frame follows
    /// ([`crate::raw::offers_own_render`]) on the tags where the decoder
    /// reads them: `ProfileGainTableMap2` on IFD 0, or
    /// `ProfileGainTableMap` on the raw image's IFD (the first of IFD 0
    /// and its SubIFDs that is a full image, `NewSubFileType` 0, with a
    /// compression rawler reads, as rawler finds it: IFD 0 in a linear
    /// DNG, a SubIFD in an iPhone's); `DNGPrivateData` on IFD 0 that is
    /// a merge tag of ours; and a `BaselineExposure` under a `Software`
    /// of ours.
    pub own_render: bool,
    pub makers_baseline: Option<f32>,
    pub make: String,
    pub model: String,
}

/// [`DngStart`] read from `file`.
pub(crate) fn dng_start_stream(file: impl Read + Seek) -> Result<DngStart> {
    const GAIN_TABLE: u16 = 52525;
    const GAIN_TABLE_2: u16 = 52544;
    const SUB_IFDS: u16 = 330;
    const SOFTWARE: u16 = 305;
    const BASELINE_EXPOSURE: u16 = 50730;
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(DngStart::default());
    }
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    let merged = find(&ifd0, TAG_DNG_PRIVATE_DATA)
        .filter(|f| matches!(f.typ, 1 | 7))
        .and_then(|f| tiff.bytes(&f))
        .and_then(|b| crate::merge::Tag::parse(&b))
        .is_some();
    // A signed or unsigned rational, as the decoder reads the tag on
    // IFD 0, and past sixteen stops either way a damaged tag.
    let baseline = find(&ifd0, BASELINE_EXPOSURE)
        .filter(|f| matches!(f.typ, 5 | 10) && f.count >= 1)
        .and_then(|f| {
            let b = tiff.read_at(f.at, 8).ok()?;
            let (n, d) = (u32_of(endian, &b[0..4]), u32_of(endian, &b[4..8]));
            let v = if f.typ == 10 {
                f64::from(n as i32) / f64::from(d as i32)
            } else {
                f64::from(n) / f64::from(d)
            };
            (d != 0).then_some(v as f32)
        })
        .filter(|v| v.is_finite() && v.abs() <= 16.0);
    let text = |tiff: &mut Tiff<_>, tag: u16| {
        find(&ifd0, tag)
            .and_then(|f| tiff.ascii(&f))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let (make, model) = (text(&mut tiff, 271), text(&mut tiff, 272));
    let ours = find(&ifd0, BASELINE_EXPOSURE).is_some()
        && find(&ifd0, SOFTWARE)
            .and_then(|f| tiff.ascii(&f))
            .is_some_and(|s| crate::raw::is_ours(&s));
    let raw_image = |tiff: &mut Tiff<_>, ifd: &[Field]| {
        let compression = find(ifd, 259).and_then(|f| tiff.int(&f));
        let subfile = find(ifd, 254).and_then(|f| tiff.int(&f)).unwrap_or(0);
        subfile == 0 && matches!(compression, Some(1 | 7 | 8 | 0x884c | 52546))
    };
    let mut map = find(&ifd0, GAIN_TABLE_2).is_some();
    if !map {
        let mut ifds = vec![ifd0.clone()];
        let subs = find(&ifd0, SUB_IFDS)
            .and_then(|f| tiff.ints(&f))
            .unwrap_or_default();
        for at in subs.into_iter().take(8) {
            if let Ok(ifd) = tiff.ifd(at as u64, 0, endian) {
                ifds.push(ifd);
            }
        }
        if let Some(raw) = ifds.iter().find(|ifd| raw_image(&mut tiff, ifd)) {
            map = find(raw, GAIN_TABLE).is_some();
        }
    }
    Ok(DngStart {
        own_render: crate::raw::offers_own_render(map, ours, merged),
        makers_baseline: crate::raw::makers_baseline(baseline, ours, merged),
        make,
        model,
    })
}

/// A gain table map's tag as one IFD holds it ([`IfdFacts`]).
#[derive(Debug, Clone, PartialEq)]
pub struct MapFacts {
    /// Its count of bytes.
    pub bytes: u32,
    /// Points down, across, and of brightness, and the count of gains;
    /// or why it would not read.
    pub read: std::result::Result<(u32, u32, u32, usize), String>,
}

/// The tags of one IFD of a DNG that decide its own render, read from
/// the file with no decode: what `greycard info` prints.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IfdFacts {
    /// Where it is: "IFD 0", "IFD 1", "IFD 0 SubIFD 2".
    pub name: String,
    pub new_subfile_type: Option<i64>,
    pub photometric: Option<i64>,
    pub size: Option<(i64, i64)>,
    pub baseline_exposure: Option<f64>,
    pub baseline_exposure_offset: Option<f64>,
    pub default_black_render: Option<i64>,
    /// `ProfileGainTableMap` (52525, 0xCD2D).
    pub gain_table: Option<MapFacts>,
    /// `ProfileGainTableMap2` (52544, 0xCD40).
    pub gain_table_2: Option<MapFacts>,
    /// `ProfileToneCurve`'s count of points.
    pub tone_curve_points: Option<u32>,
    /// `OpcodeList1` to `3`: each list's opcode ids, in order.
    pub opcode_lists: [Option<Vec<u32>>; 3],
    /// `DNGPrivateData`'s count of bytes, and whether it is a merge tag
    /// of ours.
    pub private_data: Option<(u32, bool)>,
}

/// Every IFD of a TIFF-based file that [`IfdFacts`] reads: IFD 0 and
/// its chain, and each one's SubIFDs, eight at most of each.
pub fn dng_facts_stream(file: impl Read + Seek) -> Result<Vec<IfdFacts>> {
    const MAX_READ: u64 = 256 << 20;
    let mut tiff = Tiff::new(file)?;
    let header = tiff.read_at(0, 8).map_err(|_| note_error("not a TIFF"))?;
    let endian = match &header[..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return Err(note_error("not a TIFF")),
    };
    let big = endian == Endian::Big;
    let whole = |tiff: &mut Tiff<_>, f: &Field| -> Option<Vec<u8>> {
        let size = type_size(f.typ)?.checked_mul(f.count as u64)?;
        (size <= MAX_READ).then(|| tiff.read_at(f.at, size).ok())?
    };
    let srational = |tiff: &mut Tiff<_>, f: &Field| -> Option<f64> {
        let b = tiff.read_at(f.at, 8).ok()?;
        let (n, d) = (
            u32_of(endian, &b[0..4]) as i32,
            u32_of(endian, &b[4..8]) as i32,
        );
        (d != 0).then(|| f64::from(n) / f64::from(d))
    };
    let mut seen = std::collections::HashSet::new();
    let mut todo: Vec<(String, u64)> = Vec::new();
    let mut next = u32_of(endian, &header[4..8]) as u64;
    for i in 0..8 {
        if next == 0 || !seen.insert(next) {
            break;
        }
        todo.push((format!("IFD {i}"), next));
        let n = u16_of(endian, &tiff.read_at(next, 2)?) as u64;
        next = u32_of(endian, &tiff.read_at(next + 2 + 12 * n, 4)?) as u64;
    }
    let mut out = Vec::new();
    let mut k = 0;
    while k < todo.len() {
        let (name, at) = todo[k].clone();
        k += 1;
        let ifd = tiff.ifd(at, 0, endian)?;
        let mut facts = IfdFacts {
            name: name.clone(),
            ..IfdFacts::default()
        };
        let int = |tiff: &mut Tiff<_>, tag| find(&ifd, tag).and_then(|f| tiff.int(&f));
        facts.new_subfile_type = int(&mut tiff, 254);
        facts.photometric = int(&mut tiff, 262);
        facts.size = int(&mut tiff, 256).zip(int(&mut tiff, 257));
        facts.default_black_render = int(&mut tiff, 51110);
        facts.baseline_exposure = find(&ifd, 50730).and_then(|f| srational(&mut tiff, &f));
        facts.baseline_exposure_offset = find(&ifd, 51109).and_then(|f| srational(&mut tiff, &f));
        for (tag, second) in [(52525u16, false), (52544, true)] {
            let Some(f) = find(&ifd, tag) else { continue };
            let read = match whole(&mut tiff, &f) {
                Some(b) => crate::gain_table::GainTableMap::parse(&b, big, second)
                    .map(|m| (m.points_v, m.points_h, m.points_n, m.gains.len())),
                None => Err("its bytes would not read".into()),
            };
            let map = Some(MapFacts {
                bytes: f.count,
                read,
            });
            if second {
                facts.gain_table_2 = map;
            } else {
                facts.gain_table = map;
            }
        }
        facts.tone_curve_points = find(&ifd, 50940).map(|f| f.count / 2);
        facts.private_data = find(&ifd, TAG_DNG_PRIVATE_DATA).map(|f| {
            let merge = matches!(f.typ, 1 | 7)
                && tiff
                    .bytes(&f)
                    .and_then(|b| crate::merge::Tag::parse(&b))
                    .is_some();
            (f.count, merge)
        });
        for (i, tag) in [51008u16, 51009, 51022].into_iter().enumerate() {
            facts.opcode_lists[i] = find(&ifd, tag).and_then(|f| whole(&mut tiff, &f)).map(|b| {
                crate::opcodes::parse_list(&b)
                    .iter()
                    .map(|o| o.id)
                    .collect()
            });
        }
        if let Some(subs) = find(&ifd, 330).and_then(|f| tiff.ints(&f)) {
            for (j, s) in subs.into_iter().take(8).enumerate() {
                if s > 0 && seen.insert(s as u64) {
                    todo.push((format!("{name} SubIFD {j}"), s as u64));
                }
            }
        }
        out.push(facts);
    }
    Ok(out)
}

fn read_merge_tag(file: impl Read + Seek) -> Result<Option<crate::merge::Tag>> {
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(None);
    }
    let (ifd0, _) = tiff_ifd0(&mut tiff)?;
    Ok(find(&ifd0, TAG_DNG_PRIVATE_DATA)
        .filter(|f| matches!(f.typ, 1 | 7))
        .and_then(|f| tiff.bytes(&f))
        .and_then(|b| crate::merge::Tag::parse(&b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    use super::super::tests::{LONG, SHORT, UNDEFINED, ifd_bytes, tiff};

    /// A file carries its own render with a gain table map where the
    /// decoder reads it: the second tag on IFD 0, or the first on the
    /// raw image's IFD, a SubIFD as an iPhone keeps it or IFD 0 as a
    /// Galaxy's linear DNG does, its preview the SubIFD; with IFD 0's
    /// tone curve or without one. Not with the curve alone, not with the
    /// first tag on a preview, and not for a file of ours: a merge, which
    /// says so in its private data, or one whose `Software` is ours
    /// with a `BaselineExposure`. A maker's own private data is no bar.
    /// A DNG's head says its maker's `BaselineExposure` and the body it
    /// names, as the decode reads them: signed, past sixteen stops
    /// none, and none for a file of ours or a merge of ours, whose tag
    /// is our headroom.
    #[test]
    fn a_dngs_head_says_its_makers_baseline_and_body() {
        let tag = |n: i32| (50730, 10, 1, [n, 100].map(i32::to_le_bytes).concat());
        let ascii = |t: u16, s: &str| {
            let b = format!("{s}\0").into_bytes();
            (t, 2, b.len() as u32, b)
        };
        let start =
            |e: &[(u16, u16, u32, Vec<u8>)]| dng_start_stream(Cursor::new(tiff(e))).unwrap();
        let s = start(&[
            ascii(271, "Leica Camera AG "),
            ascii(272, "LEICA M11"),
            tag(-35),
        ]);
        assert_eq!(s.makers_baseline, Some(-0.35));
        assert_eq!(
            (s.make.as_str(), s.model.as_str()),
            ("Leica Camera AG", "LEICA M11")
        );
        assert!(!s.own_render);
        assert_eq!(start(&[tag(90)]).makers_baseline, Some(0.9));
        assert_eq!(start(&[tag(1700)]).makers_baseline, None, "a damaged tag");
        assert_eq!(
            start(&[ascii(271, "Canon")]).makers_baseline,
            None,
            "no tag"
        );
        let ours = [tag(250), ascii(305, "greycard 0.14.0")];
        assert_eq!(start(&ours).makers_baseline, None, "ours");
        let merge = crate::merge::Tag {
            kind: "hdr".into(),
            ..Default::default()
        }
        .to_bytes();
        let merged = (TAG_DNG_PRIVATE_DATA, 1, merge.len() as u32, merge);
        assert_eq!(start(&[tag(250), merged]).makers_baseline, None, "a merge");
        assert_eq!(
            dng_start_stream(Cursor::new(b"not a tiff".to_vec())).unwrap(),
            DngStart::default()
        );
    }

    #[test]
    fn a_dng_with_a_map_offers_its_own_render() {
        let curve = (50940, 11, 4, vec![0; 16]);
        let map2 = (52544, UNDEFINED, 4, vec![0; 4]);
        let map1 = (52525, UNDEFINED, 4, vec![0; 4]);
        let full = (254, LONG, 1, 0u32.to_le_bytes().to_vec());
        let preview = (254, LONG, 1, 1u32.to_le_bytes().to_vec());
        let flat = (259, SHORT, 1, 1u16.to_le_bytes().to_vec());
        let jpeg = (259, SHORT, 1, 7u16.to_le_bytes().to_vec());
        let ycbcr = (262, SHORT, 1, 6u16.to_le_bytes().to_vec());
        let linear = (262, SHORT, 1, 34892u16.to_le_bytes().to_vec());
        let baseline = (50730, 10, 1, [300i32, 100].map(i32::to_le_bytes).concat());
        let merge = crate::merge::Tag {
            kind: "hdr".into(),
            frames: vec!["a.CR3".into()],
            ..Default::default()
        }
        .to_bytes();
        let merged = (TAG_DNG_PRIVATE_DATA, 1, merge.len() as u32, merge);
        let makers = (TAG_DNG_PRIVATE_DATA, 1, 8, b"Samsung\0".to_vec());
        let software = |s: &str| {
            let b = format!("{s}\0").into_bytes();
            (305, 2, b.len() as u32, b)
        };
        let own = |bytes: Vec<u8>| dng_start_stream(Cursor::new(bytes)).unwrap().own_render;
        let raw0 = |more: &[(u16, u16, u32, Vec<u8>)]| {
            let mut e = vec![full.clone(), flat.clone(), linear.clone()];
            e.extend_from_slice(more);
            tiff(&e)
        };
        assert!(own(raw0(&[curve.clone(), map2.clone()])));
        assert!(own(raw0(&[curve.clone(), map1.clone()])));
        assert!(!own(raw0(std::slice::from_ref(&curve))));
        assert!(own(raw0(std::slice::from_ref(&map2))));
        assert!(own(raw0(&[map1.clone(), baseline.clone(), makers.clone()])));
        assert!(!own(raw0(&[curve.clone(), map2.clone(), merged.clone()])));
        assert!(!own(raw0(&[map2.clone(), merged])));
        assert!(!own(raw0(&[
            map2.clone(),
            baseline.clone(),
            software("greycard 0.14.0")
        ])));
        assert!(own(raw0(&[
            map2.clone(),
            baseline.clone(),
            software("Some Phone")
        ])));
        // IFD 0 and one SubIFD after it, `sub` given its offset.
        let with_sub = |ifd0: Vec<(u16, u16, u32, Vec<u8>)>, sub: &[(u16, u16, u32, Vec<u8>)]| {
            let entries = |at: u32| {
                let mut e = ifd0.clone();
                e.push((330, LONG, 1, at.to_le_bytes().to_vec()));
                e
            };
            let at = 8 + ifd_bytes(8, &entries(0)).len();
            let mut file = b"II*\0".to_vec();
            file.extend_from_slice(&8u32.to_le_bytes());
            file.extend(ifd_bytes(8, &entries(at as u32)));
            file.extend(ifd_bytes(at, sub));
            file
        };
        // An iPhone's: a preview in IFD 0, the raw and its map a SubIFD.
        let iphone = with_sub(
            vec![preview.clone(), jpeg.clone(), ycbcr.clone(), curve.clone()],
            &[full.clone(), flat.clone(), map1.clone()],
        );
        assert!(own(iphone));
        // A Galaxy's: the raw and its map in IFD 0 with its baseline, a
        // same-size preview the SubIFD.
        let galaxy = with_sub(
            vec![
                full.clone(),
                flat.clone(),
                linear.clone(),
                map1.clone(),
                baseline.clone(),
            ],
            &[preview.clone(), jpeg.clone(), ycbcr.clone()],
        );
        assert!(own(galaxy));
        // The first tag on a preview is not the raw's.
        let on_preview = with_sub(vec![preview, jpeg, ycbcr, map1], &[full, flat, linear]);
        assert!(!own(on_preview));
        assert!(!own(b"not a raw at all".to_vec()));
    }

    /// A damaged DNG's merge-tag read says so, apart from the style
    /// read's "maker note".
    #[test]
    fn a_damaged_merge_tag_read_says_merge_tag() {
        let mut bytes = b"II*\0".to_vec();
        bytes.extend_from_slice(&1000u32.to_le_bytes());
        let Err(Error::Decode(message)) = merge_tag_stream(Cursor::new(bytes)) else {
            panic!("an IFD past the end is an error");
        };
        assert!(message.starts_with("merge tag: "), "{message}");
    }
}
