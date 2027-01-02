//! The head of a camera's JPEG: its EXIF, and the orientation in it.

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use ::rawler::formats::tiff::IFD;

use super::tiff::{TAG_ORIENTATION, int_first, read_up_to};

/// EXIF `Orientation` of a standalone JPEG, defaulting to `Normal`.
pub(in crate::decode) fn jpeg_orientation_path(path: &Path) -> crate::raw::Orientation {
    let read = || -> std::io::Result<crate::raw::Orientation> {
        let mut f = BufReader::new(File::open(path)?);
        let len = f.seek(SeekFrom::End(0))?;
        let head = jpeg_head(&mut f, 0, len)?;
        let Some(tiff) = jpeg_exif(&head) else {
            return Ok(crate::raw::Orientation::Normal);
        };
        let Ok(root) = IFD::new_root(&mut Cursor::new(tiff), 0) else {
            return Ok(crate::raw::Orientation::Normal);
        };
        let code = root
            .get_entry(TAG_ORIENTATION)
            .and_then(|e| int_first(&e.value))
            .and_then(|v| u16::try_from(v).ok());
        Ok(code
            .and_then(crate::raw::Orientation::from_exif)
            .unwrap_or(crate::raw::Orientation::Normal))
    };
    read().unwrap_or(crate::raw::Orientation::Normal)
}

/// How much of a JPEG's head its EXIF is looked for in: the EXIF
/// segment is the JPEG's first or second, and a segment is at most
/// 64 KiB.
pub(in crate::decode) const JPEG_HEAD: u64 = 160 * 1024;

/// The head of the JPEG at `at`, `len` bytes long, as far as
/// [`jpeg_exif`] looks into it: its markers and lengths and its APP1
/// segments, read from the file, the other segments' bodies left as
/// zeros, up to the EXIF segment's end or [`JPEG_HEAD`] bytes, or the
/// file's end. `jpeg_exif` finds in it what it finds in the head read
/// whole; a camera JPEG's thumbnail segment, the most of that head, is
/// never read.
pub(in crate::decode) fn jpeg_head(
    file: &mut (impl Read + Seek),
    at: u64,
    len: u64,
) -> std::io::Result<Vec<u8>> {
    let end = len.min(JPEG_HEAD) as usize;
    let mut head = vec![0u8; end];
    // Bytes `from..to` of the head read into place; false where the
    // file ends first, the head cut there.
    let mut fill = |head: &mut Vec<u8>, from: usize, to: usize| -> std::io::Result<bool> {
        let to = to.min(head.len());
        if from >= to {
            return Ok(true);
        }
        file.seek(SeekFrom::Start(at + from as u64))?;
        let n = read_up_to(file, &mut head[from..to])?;
        if from + n < to {
            head.truncate(from + n);
            return Ok(false);
        }
        Ok(true)
    };
    if !fill(&mut head, 0, 2)? || head.len() < 2 || head[..2] != [0xff, 0xd8] {
        return Ok(head);
    }
    let mut pos = 2;
    while pos + 4 <= head.len() {
        if !fill(&mut head, pos, pos + 4)? {
            break;
        }
        let marker = head[pos + 1];
        if head[pos] != 0xff || marker == 0xda || marker == 0xd9 {
            break;
        }
        let next = pos + 2 + u16::from_be_bytes([head[pos + 2], head[pos + 3]]) as usize;
        if marker == 0xe1 {
            if !fill(&mut head, pos + 4, next)? {
                break;
            }
            if next <= head.len() && head[pos + 4..].starts_with(b"Exif\0\0") {
                head.truncate(next);
                break;
            }
        }
        pos = next;
    }
    Ok(head)
}

/// The TIFF body of a JPEG's EXIF segment, if the head holds one.
pub(in crate::decode) fn jpeg_exif(jpeg: &[u8]) -> Option<&[u8]> {
    if !jpeg.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2;
    while at + 4 <= jpeg.len() {
        if jpeg[at] != 0xff {
            return None;
        }
        let marker = jpeg[at + 1];
        if marker == 0xda || marker == 0xd9 {
            return None;
        }
        let len = u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize;
        let body = jpeg.get(at + 4..at + 2 + len)?;
        if marker == 0xe1 && body.starts_with(b"Exif\0\0") {
            return Some(&body[6..]);
        }
        at += 2 + len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::camera_style::read_stream;
    use super::*;
    use crate::decode::rawler_backend::RAF_MAGIC;

    /// A JPEG said to be 0 or 1 bytes long is a head of that many bytes
    /// and no EXIF, not a panic; so is a RAF whose header says so, read
    /// for its style.
    #[test]
    fn a_jpeg_of_under_two_bytes_has_no_exif() {
        let file = [0xffu8, 0xd8, 0xff, 0xe1];
        for len in [0, 1] {
            let head = jpeg_head(&mut Cursor::new(&file), 0, len).unwrap();
            assert_eq!(head.len(), len as usize);
            assert_eq!(jpeg_exif(&head), None);
            let mut raf = RAF_MAGIC.to_vec();
            raf.resize(0x64, 0);
            raf[0x54..0x58].copy_from_slice(&0x64u32.to_be_bytes());
            raf[0x58..0x5c].copy_from_slice(&(len as u32).to_be_bytes());
            raf.extend([0xff, 0xd8, 0xff, 0xd9]);
            let style = read_stream(Cursor::new(raf)).unwrap().unwrap();
            assert_eq!(style.style, None);
        }
    }

    /// A JPEG's head read by its segments gives `jpeg_exif` what the
    /// head read whole gives it: the EXIF after a JFIF segment and an
    /// XMP one, a JPEG with no EXIF before its scan, a file cut short,
    /// a length that cuts the EXIF short, and no JPEG at all.
    #[test]
    fn a_jpegs_head_read_by_segments_finds_the_same_exif() {
        let segment = |marker: u8, body: &[u8]| {
            let mut s = vec![0xff, marker];
            s.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
            s.extend_from_slice(body);
            s
        };
        let exif: Vec<u8> = b"Exif\0\0II*\0".iter().copied().chain(1..=200).collect();
        let jfif = segment(0xe0, &[7; 14]);
        let xmp = segment(0xe1, b"http://ns.adobe.com/xap/1.0/\0<x/>");
        let thumb = segment(0xe2, &[9; 60_000]);
        let jpeg = |parts: &[&[u8]]| {
            let mut j = vec![0xff, 0xd8];
            parts.iter().for_each(|p| j.extend_from_slice(p));
            j.extend_from_slice(&[0xff, 0xda, 0, 2]);
            j.resize(j.len() + 300_000, 5);
            j
        };
        let files = [
            jpeg(&[&jfif, &xmp, &segment(0xe1, &exif)]),
            jpeg(&[&thumb, &thumb, &segment(0xe1, &exif)]),
            jpeg(&[&jfif, &thumb]),
            jpeg(&[&jfif, &segment(0xe1, &exif)])[..40].to_vec(),
            vec![1, 2, 3],
        ];
        for jpeg in &files[..2] {
            let head = jpeg_head(&mut Cursor::new(jpeg), 0, jpeg.len() as u64).unwrap();
            assert_eq!(jpeg_exif(&head), Some(&exif[6..]));
        }
        let at = 100u64;
        for (i, jpeg) in files.iter().enumerate() {
            for len in [jpeg.len() as u64, 30, 1 << 20] {
                let mut file = vec![0u8; at as usize];
                file.extend_from_slice(jpeg);
                let end = (at + len.min(JPEG_HEAD)).min(file.len() as u64) as usize;
                let whole = file[at as usize..end].to_vec();
                let head = jpeg_head(&mut Cursor::new(&file), at, len).unwrap();
                assert_eq!(jpeg_exif(&head), jpeg_exif(&whole), "file {i}, {len} bytes");
            }
        }
    }
}
