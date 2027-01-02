//! The small IFD reader of our own that the TIFF-based raws are read
//! with, every count and offset held to the file before it reads or
//! allocates, and the tags more than one maker's reader asks for.

use std::io::{Read, Seek, SeekFrom};

use ::rawler::bits::Endian;
use ::rawler::formats::tiff::Value;

use crate::error::{Error, Result};

pub(in crate::decode) fn read_up_to(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

pub(super) fn note_error(e: impl std::fmt::Display) -> Error {
    Error::Decode(format!("maker note: {e}"))
}

/// A TIFF's first IFD and its byte order, and nothing else: no chained
/// IFDs, no sub-IFDs. rawler's `GenericTiffReader` follows the
/// next-IFD chain with no cycle check when it is given no limit, so a
/// file whose IFD0 points back at itself grows the chain until memory
/// runs out, a hang the panic guard cannot catch. IFD0's Make and the
/// pointer to the Exif IFD are all that is wanted here.
pub(in crate::decode) fn tiff_ifd0<R: Read + Seek>(
    tiff: &mut Tiff<R>,
) -> Result<(Vec<Field>, Endian)> {
    let header = tiff.read_at(0, 8).map_err(|_| note_error("not a TIFF"))?;
    let endian = match &header[..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return Err(note_error("not a TIFF")),
    };
    // 42, or Panasonic's 0x55 and Olympus's two, as rawler takes them.
    if !matches!(u16_of(endian, &header[2..4]), 42 | 0x55 | 0x4f52 | 0x5352) {
        return Err(note_error("not a TIFF"));
    }
    let offset = u32_of(endian, &header[4..8]) as u64;
    Ok((tiff.ifd(offset, 0, endian)?, endian))
}

pub(super) const TAG_MODEL: u16 = 0x0110;

pub(super) const TAG_ORIGINAL_RAW_FILE_NAME: u16 = 0xc68b;

/// The Exif IFD's maker note entry, if the file has both.
pub(in crate::decode) fn maker_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<Option<Field>> {
    let Some(at) = find(ifd0, TAG_EXIF_IFD).and_then(|f| tiff.int(&f)) else {
        return Ok(None);
    };
    let exif = tiff.ifd(at as u64, 0, endian)?;
    Ok(find(&exif, TAG_MAKER_NOTE))
}

pub(in crate::decode) const TAG_MAKE: u16 = 0x010f;
pub(super) const TAG_ORIENTATION: u16 = 0x0112;
pub(in crate::decode) const TAG_IMAGE_WIDTH: u16 = 0x0100;
pub(in crate::decode) const TAG_IMAGE_LENGTH: u16 = 0x0101;
pub(in crate::decode) const TAG_EXIF_IFD: u16 = 0x8769;
pub(in crate::decode) const TAG_MAKER_NOTE: u16 = 0x927c;
pub(super) const TAG_COLOR_SPACE: u16 = 0xa001;
pub(in crate::decode) const TAG_DNG_VERSION: u16 = 0xc612;
pub(super) const TAG_DNG_PRIVATE_DATA: u16 = 0xc634;

/// More entries than any maker's IFD holds: an IFD that says more is
/// damaged, not read.
pub(super) const MAX_ENTRIES: usize = 1024;
/// The largest value read: every tag the reader wants is a few bytes
/// to a few hundred, so a count that asks for more is not believed.
const MAX_VALUE: u64 = 64 * 1024;

/// One IFD entry: where its value sits and how to read it, nothing
/// read yet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::decode) struct Field {
    pub(in crate::decode) tag: u16,
    pub(in crate::decode) typ: u16,
    pub(in crate::decode) count: u32,
    /// The value's position in the source.
    pub(in crate::decode) at: u64,
    pub(in crate::decode) endian: Endian,
}

/// The size of one element of a TIFF type; `None` for a type the
/// reader does not know.
pub(super) fn type_size(typ: u16) -> Option<u64> {
    match typ {
        1 | 2 | 6 | 7 => Some(1),
        3 | 8 => Some(2),
        4 | 9 | 11 | 13 => Some(4),
        5 | 10 | 12 => Some(8),
        _ => None,
    }
}

pub(in crate::decode) fn u16_of(endian: Endian, b: &[u8]) -> u16 {
    let b = [b[0], b[1]];
    match endian {
        Endian::Little => u16::from_le_bytes(b),
        Endian::Big => u16::from_be_bytes(b),
    }
}

pub(in crate::decode) fn u32_of(endian: Endian, b: &[u8]) -> u32 {
    let b = [b[0], b[1], b[2], b[3]];
    match endian {
        Endian::Little => u32::from_le_bytes(b),
        Endian::Big => u32::from_be_bytes(b),
    }
}

pub(in crate::decode) fn find(fields: &[Field], tag: u16) -> Option<Field> {
    fields.iter().find(|f| f.tag == tag).copied()
}

/// A TIFF-based file read an IFD at a time, every read held to the
/// file's length before anything is allocated. rawler's IFD reader
/// allocates what an entry's count asks before it reads, so a damaged
/// count could ask for gigabytes, an abort the panic guard cannot
/// catch.
pub(in crate::decode) struct Tiff<R> {
    pub(in crate::decode) r: R,
    pub(in crate::decode) len: u64,
}

impl<R: Read + Seek> Tiff<R> {
    pub(in crate::decode) fn new(mut r: R) -> Result<Tiff<R>> {
        let len = r.seek(SeekFrom::End(0))?;
        Ok(Tiff { r, len })
    }

    /// `n` bytes at `at`, an error when they run past the end.
    pub(in crate::decode) fn read_at(&mut self, at: u64, n: u64) -> Result<Vec<u8>> {
        if at.checked_add(n).is_none_or(|end| end > self.len) {
            return Err(note_error(format!(
                "{n} bytes at {at} run past the end of the file"
            )));
        }
        self.r.seek(SeekFrom::Start(at))?;
        let n = usize::try_from(n).map_err(std::io::Error::other)?;
        let mut buf = crate::fs::zeroed(n)?;
        self.r.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// The entries of the IFD at `at`, whose value offsets count from
    /// `base`. The chain to the next IFD is not followed.
    pub(in crate::decode) fn ifd(
        &mut self,
        at: u64,
        base: u64,
        endian: Endian,
    ) -> Result<Vec<Field>> {
        let n = u16_of(endian, &self.read_at(at, 2)?) as usize;
        if n > MAX_ENTRIES {
            return Err(note_error(format!("an IFD of {n} entries at {at}")));
        }
        let table = self.read_at(at + 2, 12 * n as u64)?;
        Ok(table
            .as_chunks::<12>()
            .0
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let typ = u16_of(endian, &e[2..4]);
                let count = u32_of(endian, &e[4..8]);
                let inline = type_size(typ).is_some_and(|s| s * count as u64 <= 4);
                let at = match inline {
                    true => at + 2 + 12 * i as u64 + 8,
                    false => base + u32_of(endian, &e[8..12]) as u64,
                };
                Field {
                    tag: u16_of(endian, &e[0..2]),
                    typ,
                    count,
                    at,
                    endian,
                }
            })
            .collect())
    }

    /// A value's bytes; `None` for a type the reader does not know, a
    /// value over [`MAX_VALUE`] or one that runs past the end.
    pub(in crate::decode) fn bytes(&mut self, f: &Field) -> Option<Vec<u8>> {
        let size = type_size(f.typ)?.checked_mul(f.count as u64)?;
        if size > MAX_VALUE {
            return None;
        }
        self.read_at(f.at, size).ok()
    }

    /// An integer value's elements, signed or unsigned as stored.
    pub(in crate::decode) fn ints(&mut self, f: &Field) -> Option<Vec<i64>> {
        let b = self.bytes(f)?;
        let e = f.endian;
        Some(match f.typ {
            1 | 7 => b.iter().map(|&v| v as i64).collect(),
            6 => b.iter().map(|&v| v as i8 as i64).collect(),
            3 => b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16_of(e, c) as i64)
                .collect(),
            8 => b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16_of(e, c) as i16 as i64)
                .collect(),
            4 | 13 => b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32_of(e, c) as i64)
                .collect(),
            9 => b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32_of(e, c) as i32 as i64)
                .collect(),
            _ => return None,
        })
    }

    /// An integer value's first element.
    pub(in crate::decode) fn int(&mut self, f: &Field) -> Option<i64> {
        self.ints(f)?.first().copied()
    }

    /// An ASCII value up to its first NUL, spaces trimmed.
    pub(in crate::decode) fn ascii(&mut self, f: &Field) -> Option<String> {
        let b = self.bytes(f)?;
        Some(c_string(&b))
    }
}

/// Bytes up to the first NUL as text, spaces trimmed.
pub(super) fn c_string(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

/// The value at `index` of an integer array, read the way exiv2 types
/// it: a 16-bit signed array (`SShort`) whatever the file declares.
pub(super) fn i16_at(value: &Value, index: usize) -> Option<i64> {
    match value {
        Value::Short(v) => v.get(index).map(|&n| n as i16 as i64),
        Value::SShort(v) => v.get(index).map(|&n| n as i64),
        _ => None,
    }
}

/// As [`i16_at`], for a 32-bit signed array (`SLong`).
pub(super) fn i32_at(value: &Value, index: usize) -> Option<i64> {
    match value {
        Value::Long(v) => v.get(index).map(|&n| n as i32 as i64),
        Value::SLong(v) => v.get(index).map(|&n| n as i64),
        _ => None,
    }
}

/// Any integer value's first element, unsigned or signed as stored.
pub(super) fn int_first(value: &Value) -> Option<i64> {
    match value {
        Value::Byte(v) => v.first().map(|&n| n as i64),
        Value::Short(v) => v.first().map(|&n| n as i64),
        Value::Long(v) => v.first().map(|&n| n as i64),
        Value::SByte(v) => v.first().map(|&n| n as i64),
        Value::SShort(v) => v.first().map(|&n| n as i64),
        Value::SLong(v) => v.first().map(|&n| n as i64),
        _ => None,
    }
}

/// A maker note IFD's integer tag, first element.
pub(in crate::decode) fn int_tag<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd: &[Field],
    tag: u16,
) -> Option<i64> {
    find(ifd, tag).and_then(|f| tiff.int(&f))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    use super::super::camera_style::{Adaptive, CameraStyle};
    use super::super::nikon::NIKON_ACTIVE_D_LIGHTING;
    use super::super::sony::SONY_DYNAMIC_RANGE_OPTIMIZER;
    use super::super::tests::{
        LONG, SHORT, ascii, be_short, ifd_bytes, long, nef, raw_file, read_bytes, sony_base,
        sony_with, tiff,
    };

    /// A piece no buffer can hold is an error, and the next is read.
    #[test]
    fn a_piece_no_buffer_can_hold_is_an_error() {
        let mut tiff = Tiff {
            r: std::io::Cursor::new(vec![7u8; 100]),
            len: u64::MAX,
        };
        assert!(tiff.read_at(0, u64::MAX / 2).is_err());
        assert_eq!(tiff.read_at(10, 3).unwrap(), [7, 7, 7]);
    }

    #[test]
    fn a_tiff_whose_ifd_chains_to_itself_is_read_once() {
        // 26 bytes: the header, one IFD at 8 with one entry, and a
        // next-IFD pointer back to 8. An unbounded chain walk never ends.
        let mut bytes = b"II*\0".to_vec();
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&0x0100u16.to_le_bytes());
        bytes.extend_from_slice(&SHORT.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[64, 0, 0, 0]);
        bytes.extend_from_slice(&8u32.to_le_bytes());
        assert_eq!(bytes.len(), 26);
        let start = std::time::Instant::now();
        let mut t = Tiff::new(Cursor::new(&bytes)).unwrap();
        let (ifd, _) = tiff_ifd0(&mut t).unwrap();
        assert_eq!(ifd.len(), 1);
        assert!(start.elapsed() < std::time::Duration::from_secs(1));

        let path =
            std::env::temp_dir().join(format!("greycard-style-cycle-{}.tif", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let read = CameraStyle::read(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read.unwrap(), None);
    }

    #[test]
    fn a_file_that_looks_like_tiff_and_is_not_is_an_error() {
        let mut t = Tiff::new(Cursor::new(b"II\x01\x02garbage")).unwrap();
        assert!(tiff_ifd0(&mut t).is_err());
        let mut t = Tiff::new(Cursor::new(b"II*")).unwrap();
        assert!(tiff_ifd0(&mut t).is_err());
    }

    #[test]
    fn damaged_counts_and_offsets_are_held_to_the_file() {
        // A DRO whose count asks for 16 GiB: not read, and not known.
        let s = sony_with(
            SONY_DYNAMIC_RANGE_OPTIMIZER,
            Some((SONY_DYNAMIC_RANGE_OPTIMIZER, LONG, u32::MAX, vec![0; 8])),
        );
        assert_eq!(s.adaptive[0], Adaptive::unknown("Dynamic Range Optimizer"));
        // A Creative Style whose bytes run past the end: no style.
        let mut bytes = raw_file("SONY", |at| ifd_bytes(at, &sony_base()));
        let len = bytes.len();
        bytes.truncate(len - 4);
        assert_eq!(read_bytes(bytes).unwrap().unwrap().style, None);

        // An IFD that says it has 60000 entries is an error.
        let mut bytes = b"II*\0".to_vec();
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&60000u16.to_le_bytes());
        bytes.resize(64, 0);
        assert!(read_bytes(bytes).is_err());

        // An Exif IFD pointer past the end is an error, as is a maker
        // note IFD that runs past it.
        let past = tiff(&[ascii(TAG_MAKE, "SONY"), long(TAG_EXIF_IFD, 1 << 30)]);
        assert!(read_bytes(past).is_err());
        let nef_bytes = nef(&[be_short(NIKON_ACTIVE_D_LIGHTING, 0)]);
        let cut = nef_bytes[..nef_bytes.len() - 10].to_vec();
        assert!(read_bytes(cut).is_err());

        // Through the guard, as files.
        for (i, bytes) in [
            tiff(&[ascii(TAG_MAKE, "SONY"), long(TAG_EXIF_IFD, 1 << 30)]),
            b"IIU\0\x08\0\0\0\xff\xff".to_vec(),
        ]
        .into_iter()
        .enumerate()
        {
            let path = std::env::temp_dir().join(format!(
                "greycard-style-damaged-{}-{i}.tif",
                std::process::id()
            ));
            std::fs::write(&path, &bytes).unwrap();
            let read = CameraStyle::read(&path);
            std::fs::remove_file(&path).unwrap();
            assert!(read.is_err(), "{i}");
        }
    }
}
