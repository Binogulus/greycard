//! The 35 mm equivalent focal length in a file's EXIF.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use ::rawler::formats::bmff::FileBox;
use ::rawler::formats::tiff::reader::TiffReader;

use super::canon::boxes_error;
use super::fujifilm::raf_jpeg_head;
use super::jpeg::{jpeg_exif, jpeg_head};
use super::tiff::{TAG_EXIF_IFD, Tiff, find, read_up_to, tiff_ifd0};
use crate::decode::rawler_backend::{RAF_MAGIC, guarded, half_copy_at};
use crate::error::Result;

/// `FocalLengthIn35mmFormat` (`0xA405`), in millimeters.
const TAG_FOCAL_LENGTH_IN_35MM: u16 = 0xa405;

/// The 35 mm equivalent focal length (`FocalLengthIn35mmFormat`,
/// `0xA405`) from `path`'s EXIF IFD, guarded against a file on a
/// vanishing volume: `None` when the tag is missing, zero ("unknown"
/// in EXIF), or the file cannot be read or is not one whose EXIF this
/// reader walks.
pub fn focal_length_35mm_path(path: &Path) -> Option<u16> {
    let read = guarded(
        || half_copy_at(path),
        || focal_length_35mm_stream(&mut BufReader::new(File::open(path)?)),
    );
    read.unwrap_or_else(|e| {
        log::debug!("{}: 35 mm focal length: {e}", path.display());
        None
    })
}

/// [`focal_length_35mm_path`] on any seekable source, unguarded.
pub(crate) fn focal_length_35mm_stream(mut file: impl Read + Seek) -> Result<Option<u16>> {
    let mut head = [0u8; 16];
    let n = read_up_to(&mut file, &mut head)?;
    let head = &head[..n];
    file.seek(SeekFrom::Start(0))?;

    if head.len() >= 12 && &head[4..8] == b"ftyp" && &head[8..12] == b"crx " {
        let filebox = FileBox::parse(&mut file).map_err(boxes_error)?;
        let Some(desc) = filebox.moov.cr3desc else {
            return Ok(None);
        };
        return Ok(desc
            .cmt2
            .tiff
            .get_entry(TAG_FOCAL_LENGTH_IN_35MM)
            .map(|e| e.force_u16(0))
            .filter(|&v| v > 0));
    }
    if head.starts_with(RAF_MAGIC) {
        let jpeg = raf_jpeg_head(file)?;
        let Some(exif) = jpeg_exif(&jpeg) else {
            return Ok(None);
        };
        return tiff_focal_length_35mm(std::io::Cursor::new(exif));
    }
    if head.starts_with(&[0xff, 0xd8]) {
        let len = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(0))?;
        let jpeg = jpeg_head(&mut file, 0, len)?;
        let Some(exif) = jpeg_exif(&jpeg) else {
            return Ok(None);
        };
        return tiff_focal_length_35mm(std::io::Cursor::new(exif));
    }
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        let Some(exif) = crate::picture::png_exif_of(&mut file)? else {
            return Ok(None);
        };
        return tiff_focal_length_35mm(std::io::Cursor::new(exif));
    }
    if head.starts_with(b"II") || head.starts_with(b"MM") {
        return tiff_focal_length_35mm(file);
    }
    Ok(None)
}

fn tiff_focal_length_35mm(file: impl Read + Seek) -> Result<Option<u16>> {
    let mut tiff = Tiff::new(file)?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    let Some(at) = find(&ifd0, TAG_EXIF_IFD)
        .and_then(|f| tiff.int(&f))
        .and_then(|v| u64::try_from(v).ok())
    else {
        return Ok(None);
    };
    let exif = tiff.ifd(at, 0, endian)?;
    let Some(field) = find(&exif, TAG_FOCAL_LENGTH_IN_35MM) else {
        return Ok(None);
    };
    Ok(tiff
        .int(&field)
        .and_then(|v| u16::try_from(v).ok())
        .filter(|&v| v > 0))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{long, short, tiff};
    use super::*;

    #[test]
    fn focal_length_35mm_is_read_from_tiff_jpeg_raf_and_png() {
        let with_exif = |entries: &[(u16, u16, u32, Vec<u8>)]| {
            let exif = tiff(entries);
            // Put the Exif IFD's entries at offset `8 + 2 + 12 + 4 = 26`.
            let ifd0 = tiff(&[long(TAG_EXIF_IFD, 26)]);
            let mut out = ifd0;
            // Copy Exif IFD starting from its entry count (skip the 8-byte TIFF header).
            let exif_count = u16::from_le_bytes([exif[8], exif[9]]) as usize;
            let exif_len = 2 + exif_count * 12 + 4;
            out.extend_from_slice(&exif[8..8 + exif_len]);
            out
        };

        let read = |bytes: &[u8]| focal_length_35mm_stream(std::io::Cursor::new(bytes)).unwrap();

        // TIFF with FocalLengthIn35mmFormat = 70.
        let tiff_70 = with_exif(&[short(TAG_FOCAL_LENGTH_IN_35MM, 70)]);
        assert_eq!(read(&tiff_70), Some(70));

        // Zero means unknown in EXIF and is omitted.
        let tiff_0 = with_exif(&[short(TAG_FOCAL_LENGTH_IN_35MM, 0)]);
        assert_eq!(read(&tiff_0), None);

        // Missing tag.
        let tiff_none = with_exif(&[short(0x9000, 1)]);
        assert_eq!(read(&tiff_none), None);

        // JPEG APP1 Exif\0\0 wrapping the same TIFF.
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        let seg_len = (2 + 6 + tiff_70.len()) as u16;
        jpeg.extend_from_slice(&seg_len.to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff_70);
        jpeg.extend_from_slice(&[0xff, 0xd9]);
        assert_eq!(read(&jpeg), Some(70));

        // Fujifilm RAF embedding that JPEG.
        let mut raf = vec![0u8; 92];
        raf[..16].copy_from_slice(RAF_MAGIC);
        raf[84..88].copy_from_slice(&92u32.to_be_bytes());
        raf[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
        raf.extend_from_slice(&jpeg);
        assert_eq!(read(&raf), Some(70));

        // Non-EXIF bytes.
        assert_eq!(read(b"\x89PNG\r\n\x1a\n"), None);

        // PNG carrying the same TIFF in its eXIf chunk, after the header
        // and a chunk longer than the probe's first read.
        let png = |chunks: &[(&[u8; 4], &[u8])]| {
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            for (kind, data) in chunks {
                out.extend((data.len() as u32).to_be_bytes());
                out.extend(*kind);
                out.extend(*data);
                // The walk passes over the CRC unread.
                out.extend([0u8; 4]);
            }
            out
        };
        let (header, long) = ([0u8; 13], vec![0u8; crate::picture::PROBE_HEAD]);
        let around = |exif: &[u8]| {
            png(&[
                (b"IHDR", &header),
                (b"iCCP", &long),
                (b"eXIf", exif),
                (b"IDAT", &[0]),
            ])
        };
        assert_eq!(read(&around(&tiff_70)), Some(70));
        assert_eq!(read(&around(&tiff_0)), None);
        assert_eq!(read(&around(&tiff_none)), None);

        // PNG with no eXIf, and one cut off inside it.
        assert_eq!(read(&png(&[(b"IHDR", &header), (b"IDAT", &[0])])), None);
        let whole = png(&[(b"IHDR", &header), (b"eXIf", &tiff_70)]);
        assert_eq!(read(&whole[..whole.len() - 10]), None);
    }
}
