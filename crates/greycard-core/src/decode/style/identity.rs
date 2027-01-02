//! What a TIFF-based file says it is, and what wrote it.

use std::io::{Read, Seek};

use ::rawler::bits::Endian;

use super::tiff::{
    Field, MAX_ENTRIES, TAG_DNG_VERSION, Tiff, find, note_error, tiff_ifd0, type_size, u16_of,
};
use crate::error::Result;

/// What a TIFF-based file says of itself in its first IFD: whether it
/// is a DNG (`DNGVersion`), and the `Software` that wrote it. Read
/// through the guarded reader, every read held to the file's length,
/// and nothing past IFD0, of a TIFF or a BigTIFF: what Edit in checks of
/// a file a raw tool wrote before it takes it for the tool's (issue
/// 208).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffIdentity {
    pub dng: bool,
    pub software: Option<String>,
}

/// The `Software` tag.
pub(super) const TAG_SOFTWARE: u16 = 0x0131;

/// A BigTIFF's first IFD, its values within the file as any other's;
/// none for what is not one. An entry whose count or place passes a
/// 32-bit count or the file reads as a value of nothing.
fn big_ifd0<R: Read + Seek>(tiff: &mut Tiff<R>) -> Result<Option<Vec<Field>>> {
    let Ok(header) = tiff.read_at(0, 16) else {
        return Ok(None);
    };
    let endian = match &header[..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return Ok(None),
    };
    // 43, offsets of eight bytes, and a pad of none.
    if u16_of(endian, &header[2..4]) != 43
        || u16_of(endian, &header[4..6]) != 8
        || u16_of(endian, &header[6..8]) != 0
    {
        return Ok(None);
    }
    let u64_at = |b: &[u8]| {
        let b: [u8; 8] = b.try_into().expect("eight bytes");
        match endian {
            Endian::Little => u64::from_le_bytes(b),
            Endian::Big => u64::from_be_bytes(b),
        }
    };
    let at = u64_at(&header[8..16]);
    let n = u64_at(&tiff.read_at(at, 8)?);
    if n > MAX_ENTRIES as u64 {
        return Err(note_error(format!("an IFD of {n} entries at {at}")));
    }
    let table = tiff.read_at(at + 8, 20 * n)?;
    let fields = table.as_chunks::<20>().0.iter().enumerate();
    Ok(Some(
        fields
            .filter_map(|(i, e)| {
                let typ = u16_of(endian, &e[2..4]);
                let count = u32::try_from(u64_at(&e[4..12])).ok()?;
                let inline = type_size(typ).is_some_and(|s| s * count as u64 <= 8);
                let at = match inline {
                    true => at + 8 + 20 * i as u64 + 12,
                    false => u64_at(&e[12..20]),
                };
                Some(Field {
                    tag: u16_of(endian, &e[0..2]),
                    typ,
                    count,
                    at,
                    endian,
                })
            })
            .collect(),
    ))
}

/// [`TiffIdentity`] of a stream; an error for one that is not a TIFF.
pub fn tiff_identity_stream(file: impl Read + Seek) -> Result<TiffIdentity> {
    let mut tiff = Tiff::new(file)?;
    let ifd0 = match big_ifd0(&mut tiff)? {
        Some(ifd0) => ifd0,
        None => tiff_ifd0(&mut tiff)?.0,
    };
    let dng = find(&ifd0, TAG_DNG_VERSION).is_some();
    let software = find(&ifd0, TAG_SOFTWARE).and_then(|f| tiff.ascii(&f));
    Ok(TiffIdentity { dng, software })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A little-endian TIFF with an IFD0 of `Software` (when given) and
    /// `DNGVersion` (when `dng`).
    fn identity_tiff(software: Option<&str>, dng: bool) -> Vec<u8> {
        let text = software.map(|s| {
            let mut b = s.as_bytes().to_vec();
            b.push(0);
            b
        });
        let n = u16::from(text.is_some()) + u16::from(dng);
        let ifd_len = 2 + 12 * n as usize + 4;
        let data_at = 8 + ifd_len as u32;
        let mut b = b"II*\0".to_vec();
        b.extend(8u32.to_le_bytes());
        b.extend(n.to_le_bytes());
        if let Some(t) = &text {
            b.extend(TAG_SOFTWARE.to_le_bytes());
            b.extend(2u16.to_le_bytes());
            b.extend((t.len() as u32).to_le_bytes());
            b.extend(data_at.to_le_bytes());
        }
        if dng {
            b.extend(TAG_DNG_VERSION.to_le_bytes());
            b.extend(1u16.to_le_bytes());
            b.extend(4u32.to_le_bytes());
            b.extend([1u8, 6, 0, 0]);
        }
        b.extend(0u32.to_le_bytes());
        if let Some(t) = text {
            b.extend(t);
        }
        b
    }

    /// A file's own word on what it is: a DNG or not, and what wrote it;
    /// anything that is not a TIFF, or is cut short, is an error, never a
    /// panic.
    #[test]
    fn a_tiff_says_what_it_is_and_what_wrote_it() {
        let read = |b: Vec<u8>| tiff_identity_stream(Cursor::new(b));
        let pureraw = read(identity_tiff(Some("DxO PureRAW 6.0"), true)).unwrap();
        assert!(pureraw.dng);
        assert_eq!(pureraw.software.as_deref(), Some("DxO PureRAW 6.0"));
        let ours = read(identity_tiff(Some("greycard 0.13.0"), true)).unwrap();
        assert!(crate::raw::is_ours(ours.software.as_deref().unwrap()));
        let tif = read(identity_tiff(None, false)).unwrap();
        assert!(!tif.dng && tif.software.is_none());
        assert!(read(b"\xff\xd8\xff\xe0 a JPEG".to_vec()).is_err());
        assert!(read(Vec::new()).is_err());
        let whole = identity_tiff(Some("DxO PureRAW 6.0"), true);
        for n in 0..whole.len() {
            let _ = read(whole[..n].to_vec());
        }
        // A BigTIFF says the same, either way round, cut short or not.
        for big in [false, true] {
            let whole = identity_big_tiff("DxO PureRAW 6.0", big);
            let id = read(whole.clone()).unwrap();
            assert!(id.dng);
            assert_eq!(id.software.as_deref(), Some("DxO PureRAW 6.0"));
            for n in 0..whole.len() {
                let _ = read(whole[..n].to_vec());
            }
            // Counts and places past any file.
            for at in [8, 16, 24 + 4, 24 + 12] {
                let mut odd = whole.clone();
                odd[at..at + 8].copy_from_slice(&[0xff; 8]);
                let _ = read(odd);
            }
        }
    }

    /// A BigTIFF of `Software` and `DNGVersion`, big-endian when `big`.
    fn identity_big_tiff(software: &str, big: bool) -> Vec<u8> {
        let mut text = software.as_bytes().to_vec();
        text.push(0);
        let u16s = |v: u16| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let u64s = |v: u64| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let mut b = if big { b"MM".to_vec() } else { b"II".to_vec() };
        b.extend(u16s(43));
        b.extend(u16s(8));
        b.extend(u16s(0));
        b.extend(u64s(16));
        b.extend(u64s(2));
        b.extend(u16s(TAG_SOFTWARE));
        b.extend(u16s(2));
        b.extend(u64s(text.len() as u64));
        b.extend(u64s(16 + 8 + 2 * 20 + 8));
        b.extend(u16s(TAG_DNG_VERSION));
        b.extend(u16s(1));
        b.extend(u64s(4));
        b.extend([1u8, 7, 0, 0, 0, 0, 0, 0]);
        b.extend(u64s(0));
        b.extend(text);
        b
    }
}
