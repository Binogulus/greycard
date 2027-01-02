//! The camera's own frame within the sensor, and the sensor behind a
//! frame the camera merged.
//!
//! The tag numbers, array indexes, and the names of their values
//! follow exiv2's `src/olympusmn_int.cpp` at
//! <https://github.com/Exiv2/exiv2>, GPL-2.0-or-later, copyright the
//! Exiv2 authors. The Stacked Image tag follows ExifTool's
//! `lib/Image/ExifTool/Olympus.pm` (StackedImage), copyright Phil
//! Harvey, distributed under the same terms as Perl (the GPL or the
//! Artistic License).

use std::io::{Read, Seek, SeekFrom};

use super::camera_style::Maker;
use super::olympus::{OLYMPUS_CAMERA_SETTINGS, OLYMPUS_STACKED_IMAGE, olympus_note, olympus_sub};
use super::tiff::{
    TAG_DNG_VERSION, TAG_IMAGE_LENGTH, TAG_IMAGE_WIDTH, TAG_MAKE, TAG_MODEL, TAG_ORIENTATION, Tiff,
    find, int_tag, maker_note, read_up_to, tiff_ifd0,
};
use crate::error::Result;
use crate::raw::{CameraFrame, Rect};

// The camera's frame: the rectangle the photographer chose in camera
// (an aspect ratio), when the raw keeps more of the sensor than that.
// Olympus and OM System bodies save the whole 4:3 sensor whatever the
// aspect, and record the choice in the note's Image Processing
// sub-IFD: AspectFrame, x0 y0 x1 y1 inclusive, in the coordinates of
// the sensor's valid area CropLeft, CropTop, CropWidth and CropHeight
// (the area rawler takes as the frame's crop). The tag numbers are
// exiv2's (its OlympusIp group); the coordinates were checked on a 3:2
// frame, whose camera picture is the area's middle 3:2 band.

pub(in crate::decode) const OLYMPUS_IMAGE_PROCESSING: u16 = 0x2040;
const OLYMPUS_CROP_LEFT: u16 = 0x0612;
const OLYMPUS_CROP_TOP: u16 = 0x0613;
pub(in crate::decode) const OLYMPUS_CROP_WIDTH: u16 = 0x0614;
pub(in crate::decode) const OLYMPUS_CROP_HEIGHT: u16 = 0x0615;
pub(in crate::decode) const OLYMPUS_ASPECT_FRAME: u16 = 0x1113;

/// The camera's frame of the raw read from `file`, in sensor samples:
/// `None` for a maker whose frame is not read, a note that does not
/// say, a frame that is the whole valid area, and one that does not lie
/// inside it. A DNG's is the frame its transparency mask asks for
/// (`transparency::dng_frame`: a merged panorama's), none for one
/// without a mask.
pub(crate) fn frame_stream(mut file: impl Read + Seek) -> Result<Option<CameraFrame>> {
    // From the start, wherever a reader before this one left it.
    file.seek(SeekFrom::Start(0))?;
    let mut head = [0u8; 2];
    if read_up_to(&mut file, &mut head)? < 2 || !(head == *b"II" || head == *b"MM") {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut tiff = Tiff::new(file)?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    if find(&ifd0, TAG_DNG_VERSION).is_some() {
        return Ok(crate::decode::transparency::dng_frame(
            &mut tiff, &ifd0, endian,
        ));
    }
    let make = find(&ifd0, TAG_MAKE)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    if !matches!(Maker::from_make(&make), Maker::Olympus | Maker::OmDigital) {
        return Ok(None);
    }
    // The image's declared size, where IFD0 says it: the valid area
    // lies inside it, or the note's numbers are of another picture.
    let declared =
        int_tag(&mut tiff, &ifd0, TAG_IMAGE_WIDTH).zip(int_tag(&mut tiff, &ifd0, TAG_IMAGE_LENGTH));
    let orientation = int_tag(&mut tiff, &ifd0, TAG_ORIENTATION)
        .and_then(|o| u16::try_from(o).ok())
        .and_then(crate::raw::Orientation::from_exif)
        .unwrap_or_default();
    let Some(note) = maker_note(&mut tiff, &ifd0, endian)? else {
        return Ok(None);
    };
    let Some(main) = olympus_note(&mut tiff, &note)? else {
        return Ok(None);
    };
    let Some(ip) = olympus_sub(&mut tiff, &main, OLYMPUS_IMAGE_PROCESSING)? else {
        return Ok(None);
    };
    let mut ints = |tag| find(&ip, tag).and_then(|f| tiff.ints(&f));
    // CropLeft and CropTop are two SHORTs, the second 0.
    let mut area = [0i64; 4];
    for (i, tag) in [
        OLYMPUS_CROP_LEFT,
        OLYMPUS_CROP_TOP,
        OLYMPUS_CROP_WIDTH,
        OLYMPUS_CROP_HEIGHT,
    ]
    .into_iter()
    .enumerate()
    {
        match ints(tag).as_deref() {
            Some([v, ..]) => area[i] = *v,
            _ => return Ok(None),
        }
    }
    let Some(&[x0, y0, x1, y1]) = ints(OLYMPUS_ASPECT_FRAME).as_deref() else {
        return Ok(None);
    };
    Ok(
        olympus_frame(area, [x0, y0, x1, y1], declared).map(|frame| CameraFrame {
            area: Rect {
                x: area[0] as usize,
                y: area[1] as usize,
                width: area[2] as usize,
                height: area[3] as usize,
            },
            frame,
            orientation,
        }),
    )
}

/// Whether the raw read from `file` is a DNG another program merged
/// from several frames (`transparency::dng_merged`); false for every
/// other file.
pub(crate) fn merged_stream(mut file: impl Read + Seek) -> Result<bool> {
    file.seek(SeekFrom::Start(0))?;
    let mut head = [0u8; 2];
    if read_up_to(&mut file, &mut head)? < 2 || !(head == *b"II" || head == *b"MM") {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut tiff = Tiff::new(file)?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    Ok(find(&ifd0, TAG_DNG_VERSION).is_some()
        && crate::decode::transparency::dng_merged(&mut tiff, &ifd0, endian))
}

// The sensor behind a merged frame. A High Res Shot is a frame the
// camera merged from several shifted exposures into more pixels than
// the sensor has photosites; its note says it is a stacked image (the
// Camera Settings' StackedImage, "0 0" on a single frame, "11 12" on
// a hand-held High Res Shot), and its valid area says how large, but
// nothing in it says how many photosites the sensor has: the merge's
// CropWidth is the merge's. So the sensor's size is the body's, from
// this table, which holds the bodies with the mode: each one's single
// frame, as its own CropWidth and CropHeight give it (the ORI beside
// a High Res Shot, or any ordinary frame). A body not here, and any
// other maker, is taken at its pixels.

/// The photosites of a single frame, by the body's IFD0 Model.
const OLYMPUS_HIGH_RES_SENSORS: [(&str, usize, usize); 11] = [
    ("E-M5MarkII", 4608, 3456),
    ("PEN-F", 5184, 3888),
    ("E-M1MarkII", 5184, 3888),
    ("E-M1X", 5184, 3888),
    ("E-M1MarkIII", 5184, 3888),
    ("E-M5MarkIII", 5184, 3888),
    ("OM-1", 5184, 3888),
    ("OM-1MarkII", 5184, 3888),
    ("OM-5", 5184, 3888),
    ("OM-5MarkII", 5184, 3888),
    ("OM-3", 5184, 3888),
];

/// The photosites (across, down) of the sensor behind a frame the
/// camera merged, read from `file`: `None` for a single frame (its
/// StackedImage "0 0" or absent), a DNG, a maker other than Olympus or
/// OM System, and a body not in the table. Whether the merge is one
/// with more pixels than this (a High Res Shot, not a Live ND or an
/// HDR) is the frame's size's to say ([`crate::raw::merged_pixels_per_site`]).
pub(crate) fn merged_sensor_stream(mut file: impl Read + Seek) -> Result<Option<(usize, usize)>> {
    file.seek(SeekFrom::Start(0))?;
    let mut head = [0u8; 2];
    if read_up_to(&mut file, &mut head)? < 2 || !(head == *b"II" || head == *b"MM") {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut tiff = Tiff::new(file)?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    if find(&ifd0, TAG_DNG_VERSION).is_some() {
        return Ok(None);
    }
    let make = find(&ifd0, TAG_MAKE)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    if !matches!(Maker::from_make(&make), Maker::Olympus | Maker::OmDigital) {
        return Ok(None);
    }
    let model = find(&ifd0, TAG_MODEL)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    let Some(&(_, across, down)) = OLYMPUS_HIGH_RES_SENSORS
        .iter()
        .find(|(m, ..)| *m == model.trim())
    else {
        return Ok(None);
    };
    let Some(note) = maker_note(&mut tiff, &ifd0, endian)? else {
        return Ok(None);
    };
    let Some(main) = olympus_note(&mut tiff, &note)? else {
        return Ok(None);
    };
    let Some(cs) = olympus_sub(&mut tiff, &main, OLYMPUS_CAMERA_SETTINGS)? else {
        return Ok(None);
    };
    let stacked = find(&cs, OLYMPUS_STACKED_IMAGE)
        .and_then(|f| tiff.ints(&f))
        .is_some_and(|v| v.len() == 2 && v != [0, 0]);
    Ok(stacked.then_some((across, down)))
}

/// An AspectFrame (inclusive corners) inside the valid `area` (left,
/// top, width, height) as a rectangle of the sensor; `None` when it is
/// the whole area or not inside it, and when the two are not plausibly
/// of one picture: the area past the image's `declared` size (IFD0's,
/// where it says), or a frame that spans neither the area's whole width
/// nor its whole height, as every aspect a body offers does (3:2 and
/// 16:9 the width, 1:1 and 3:4 the height). A High Res Shot's note,
/// whose numbers may be of the sensor's own size, is unverified: it is
/// taken only where it passes these and the decode's own check.
fn olympus_frame(
    [left, top, width, height]: [i64; 4],
    [x0, y0, x1, y1]: [i64; 4],
    declared: Option<(i64, i64)>,
) -> Option<Rect> {
    let inside = left >= 0
        && top >= 0
        && (0..=x1).contains(&x0)
        && (0..=y1).contains(&y0)
        && x1 < width
        && y1 < height;
    let fits_declared = declared.is_none_or(|(dw, dh)| left + width <= dw && top + height <= dh);
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    let spans = w == width || h == height;
    (inside && fits_declared && spans && (w, h) != (width, height)).then(|| Rect {
        x: (left + x0) as usize,
        y: (top + y0) as usize,
        width: w as usize,
        height: h as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    use super::super::camera_style::read_stream;
    use super::super::tests::{
        OM_SYSTEM, ascii, ifd_bytes, long, olympus_base, orf_stacked, orf_with, raw_file,
        raw_file_with, shorts,
    };

    /// An ORF whose note's Image Processing holds the valid area at
    /// (8, 8), 5184 by 3888, the aspect, and `frame` as its
    /// AspectFrame (none left out), under `header`, little-endian.
    fn orf_framed(make: &str, header: &'static [u8], frame: Option<[u16; 4]>) -> Vec<u8> {
        let mut ip = vec![
            shorts(OLYMPUS_CROP_LEFT, &[8, 0]),
            shorts(OLYMPUS_CROP_TOP, &[8, 0]),
            long(OLYMPUS_CROP_WIDTH, 5184),
            long(OLYMPUS_CROP_HEIGHT, 3888),
            (OLYMPUS_ASPECT_FRAME - 1, 1, 2, vec![3, 2]),
        ];
        ip.extend(frame.map(|f| shorts(OLYMPUS_ASPECT_FRAME, &f)));
        raw_file(make, move |at| {
            let base = if header.starts_with(b"OLYMP\0") {
                at
            } else {
                0
            };
            let main_at = header.len();
            let ip_at = main_at + 18;
            let mut note = header.to_vec();
            note.extend(ifd_bytes(
                base + main_at,
                &[long(OLYMPUS_IMAGE_PROCESSING, (base + ip_at) as u32)],
            ));
            note.extend(ifd_bytes(base + ip_at, &ip));
            note
        })
    }

    fn frame_of(bytes: Vec<u8>) -> Option<Rect> {
        let read = frame_stream(Cursor::new(bytes)).unwrap();
        if let Some(c) = read {
            let area = Rect {
                x: 8,
                y: 8,
                width: 5184,
                height: 3888,
            };
            assert_eq!(c.area, area);
        }
        read.map(|c| c.frame)
    }

    /// A frame shot at 3:2 on the 4:3 sensor is the area's middle
    /// band, 5184 by 3456, as a rectangle of the sensor, under each
    /// header; one at 1:1 the middle square.
    #[test]
    fn an_olympus_frame_shot_at_a_ratio_reads_as_that_part_of_the_sensor() {
        let band = Some(Rect {
            x: 8,
            y: 8 + 216,
            width: 5184,
            height: 3456,
        });
        let frame = Some([0, 216, 5183, 3671]);
        assert_eq!(
            frame_of(orf_framed("OM Digital Solutions", OM_SYSTEM, frame)),
            band
        );
        for header in [&b"OLYMPUS\0II\x03\0"[..], &b"OLYMP\0\x01\0"[..]] {
            assert_eq!(
                frame_of(orf_framed("OLYMPUS CORPORATION", header, frame)),
                band
            );
        }
        // On the stream the style reader read first, as the index
        // reads a raw's head once for both: from the start all the same.
        let mut stream = Cursor::new(orf_framed("OM Digital Solutions", OM_SYSTEM, frame));
        read_stream(&mut stream).unwrap();
        stream.set_position(10);
        assert_eq!(frame_stream(&mut stream).unwrap().map(|c| c.frame), band);
        let square = Some([648, 0, 4535, 3887]);
        assert_eq!(
            frame_of(orf_framed("OLYMPUS CORPORATION", OM_SYSTEM, square)),
            Some(Rect {
                x: 8 + 648,
                y: 8,
                width: 3888,
                height: 3888,
            })
        );
    }

    /// A frame is taken only where the note's numbers are plausibly of
    /// one picture: the area inside the image's declared size, and the
    /// frame spanning the area's whole width or whole height.
    #[test]
    fn an_olympus_frame_of_numbers_not_of_one_picture_is_none() {
        let area = [8, 8, 5184, 3888];
        let band = [0, 216, 5183, 3671];
        assert!(olympus_frame(area, band, None).is_some());
        assert!(olympus_frame(area, band, Some((5200, 3904))).is_some());
        // The area past the declared image: another picture's numbers.
        assert!(olympus_frame(area, band, Some((2600, 1952))).is_none());
        // A frame spanning neither side, as a frame in other units would.
        assert!(olympus_frame(area, [0, 0, 2591, 1727], None).is_none());
        // 1:1 spans the height.
        assert!(olympus_frame(area, [648, 0, 4535, 3887], Some((5200, 3904))).is_some());
    }

    /// A frame shot at the sensor's own 4:3 is the whole area and says
    /// nothing; nor does a frame outside the area, a note without the
    /// tag, another maker's file, a DNG, or a file that is no TIFF.
    #[test]
    fn an_olympus_frame_that_is_the_whole_area_or_unread_is_none() {
        let make = "OM Digital Solutions";
        for frame in [
            Some([0, 0, 5183, 3887]),
            Some([0, 216, 5184, 3671]),
            Some([10, 216, 9, 3671]),
            None,
        ] {
            assert_eq!(
                frame_of(orf_framed(make, OM_SYSTEM, frame)),
                None,
                "{frame:?}"
            );
        }
        let frame = Some([0, 216, 5183, 3671]);
        assert_eq!(
            frame_of(orf_framed("NIKON CORPORATION", OM_SYSTEM, frame)),
            None
        );
        assert_eq!(frame_of(orf_with(make, OM_SYSTEM, &olympus_base())), None);
        let dng = raw_file_with(make, &[(TAG_DNG_VERSION, 1, 4, vec![1, 6, 0, 0])], |at| {
            let mut note = OM_SYSTEM.to_vec();
            note.extend(ifd_bytes(at + OM_SYSTEM.len(), &[]));
            note
        });
        assert_eq!(frame_of(dng), None);
        assert_eq!(frame_of(b"\0\0\0\x0cftypcrx ".to_vec()), None);
    }

    /// A High Res Shot's note says it is stacked, and the body's table
    /// says the sensor's photosites; a single frame, a body not in the
    /// table, another maker, and a DNG have none.
    #[test]
    fn a_merges_sensor_is_its_bodys() {
        let om = "OM Digital Solutions";
        let read = |bytes: Vec<u8>| merged_sensor_stream(Cursor::new(bytes)).unwrap();
        assert_eq!(
            read(orf_stacked(om, "OM-3", Some([11, 12]))),
            Some((5184, 3888))
        );
        assert_eq!(
            read(orf_stacked(
                "OLYMPUS IMAGING CORP.  ",
                "E-M5MarkII      ",
                Some([8, 8])
            )),
            Some((4608, 3456))
        );
        assert_eq!(read(orf_stacked(om, "OM-3", Some([0, 0]))), None);
        assert_eq!(read(orf_stacked(om, "OM-3", None)), None);
        assert_eq!(read(orf_stacked(om, "TG-7", Some([11, 12]))), None);
        assert_eq!(
            read(orf_stacked("Panasonic", "DC-G9", Some([11, 12]))),
            None
        );
        let dng = raw_file_with(
            om,
            &[
                ascii(TAG_MODEL, "OM-3"),
                (TAG_DNG_VERSION, 1, 4, vec![1, 6, 0, 0]),
            ],
            |at| {
                let mut note = OM_SYSTEM.to_vec();
                note.extend(ifd_bytes(at + OM_SYSTEM.len(), &[]));
                note
            },
        );
        assert_eq!(read(dng), None);
        assert_eq!(read(b"\0\0\0\x0cftypcrx ".to_vec()), None);
    }

    /// With `GREYCARD_FRAME_FILE` a raw: its camera frame, printed, for
    /// checking the reader against exiv2 on a real file.
    #[test]
    #[ignore]
    fn the_camera_frame_of_a_file() {
        let Some(path) = std::env::var_os("GREYCARD_FRAME_FILE") else {
            return;
        };
        println!("{:?}", crate::decode::camera_frame_path(&path));
    }
}
