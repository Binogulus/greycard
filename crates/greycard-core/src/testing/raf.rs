//! A RAF's head, scrubbed, built in code: the header with the magic, a
//! model, and the JPEG's offset and length; a JPEG whose EXIF holds a
//! Fujifilm maker note with a Dynamic Range setting; no sensor data.
//! What the lift's readers read (`decode::exposure_lift_path`), for a
//! test in any crate. No raw nor any slice of one is in it.

const SHORT: u16 = 3;
const LONG: u16 = 4;
const UNDEFINED: u16 = 7;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_MAKER_NOTE: u16 = 0x927c;

/// A little-endian IFD at `start` with `entries` (tag, type, count,
/// value bytes), values over four bytes laid after it.
fn ifd(start: usize, entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = (entries.len() as u16).to_le_bytes().to_vec();
    let mut data = Vec::new();
    let data_at = start + 2 + entries.len() * 12 + 4;
    for (tag, typ, count, bytes) in entries {
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&typ.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        if bytes.len() <= 4 {
            let mut v = bytes.clone();
            v.resize(4, 0);
            out.extend(v);
        } else {
            out.extend_from_slice(&((data_at + data.len()) as u32).to_le_bytes());
            data.extend_from_slice(bytes);
        }
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend(data);
    out
}

/// The head of a RAF shot at a Dynamic Range setting: exiv2's
/// DynamicRangeSetting (0x1402), DevelopmentDynamicRange (0x1403) and
/// AutoDynamicRange (0x140b), each left out at `None`.
pub fn raf_head(setting: Option<u16>, development: Option<u16>, auto: Option<u16>) -> Vec<u8> {
    let short = |tag: u16, v: u16| (tag, SHORT, 1, v.to_le_bytes().to_vec());
    let mut entries = vec![short(0x1401, 0xb00)];
    for (tag, v) in [(0x1402, setting), (0x1403, development), (0x140b, auto)] {
        if let Some(v) = v {
            entries.push(short(tag, v));
        }
    }
    let mut note = b"FUJIFILM".to_vec();
    note.extend_from_slice(&12u32.to_le_bytes());
    note.extend(ifd(12, &entries));

    let exif_at = 8 + 2 + 12 + 4;
    let mut body = b"II*\0".to_vec();
    body.extend_from_slice(&8u32.to_le_bytes());
    body.extend(ifd(
        8,
        &[(
            TAG_EXIF_IFD,
            LONG,
            1,
            (exif_at as u32).to_le_bytes().to_vec(),
        )],
    ));
    body.extend(ifd(
        exif_at,
        &[(TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note)],
    ));
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend(body);
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    jpeg.extend(app1);
    jpeg.extend_from_slice(&[0xff, 0xda, 0x00, 0x02]);

    let mut raf = vec![0u8; 160];
    raf[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
    raf[28..38].copy_from_slice(b"GFX100S II");
    raf[84..88].copy_from_slice(&160u32.to_be_bytes());
    raf[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
    raf.extend(jpeg);
    raf
}
