//! The maker's rendering settings on a raw: the picture style or film
//! simulation the camera's own JPEG was rendered with, the
//! scene-adaptive settings that bend it frame by frame, and whether the
//! camera corrected the lens's vignetting.
//!
//! The camera match groups frames by these and fits only the frames a
//! fixed style rendered, so each value here is read from the maker note
//! as exiv2 reads it, and checked against exiv2 on real files. rawler
//! decodes the file but does not expose the maker note's contents, so
//! a CR3's boxes and a RAF's JPEG are walked here with rawler's own
//! `formats::bmff` and `formats::tiff` parsers, and the TIFF-based raws
//! (NEF, ARW, RW2, ORF) with a small IFD reader of our own that holds
//! every count and offset to the file before it reads or allocates.
//!
//! Canon CR3, Fujifilm RAF, Nikon NEF, Sony ARW, Panasonic RW2, and
//! Olympus and OM System ORF are read: the style, the scene-adaptive
//! settings and the vignetting flag. A Hasselblad 3FR has no style to
//! choose: its JPEG is rendered one way, the camera's own, so it is
//! named by no style and only its EXIF color space is read
//! ([`hasselblad`]). A Leica M11's own DNG is read for its film style
//! ([`leica`]), and a Ricoh GR's DNG for its Image Control
//! ([`ricoh`]). Any other TIFF raw of those
//! makers (a Canon CR2, or a DNG, whose preview is its converter's
//! rendering rather than the camera's) is recognized and named, with
//! no style.
//!
//! A setting the reader expects and cannot find or cannot name counts
//! as on, marked `known: false`, so a frame is never called fixed on a
//! guess. What the reader does not see yet: the per-style tweaks that
//! change the rendering without adapting to the scene, Canon's
//! Contrast, Saturation and Color tone for the style, Fujifilm's
//! Clarity, a Nikon Picture Control's fixed
//! sharpening, contrast, brightness, saturation and hue steps, Sony's
//! contrast, saturation, sharpness and Creative Look fade, shadows and
//! highlights, a Panasonic Photo Style's contrast, saturation and
//! the like, and an Olympus Picture Mode's saturation, contrast,
//! sharpness, hue and effect steps (and the Custom Saturation,
//! Contrast and Sharpness that go with them), and a Leica film style's
//! Contrast and Saturation. A group may mix frames that differ in
//! them.
//!
//! The tag numbers, array indexes and the names of their values follow
//! exiv2's maker note tables, `src/canonmn_int.cpp`, `src/fujimn_int.cpp`,
//! `src/nikonmn_int.cpp`, `src/sonymn_int.cpp`,
//! `src/panasonicmn_int.cpp` and `src/olympusmn_int.cpp` at
//! <https://github.com/Exiv2/exiv2>, GPL-2.0-or-later, copyright the
//! Exiv2 authors. The names were taken from exiv2's own output on real
//! and exiv2-written files. The layout
//! of the second and third versions of Nikon's Picture Control record,
//! which exiv2 reads with the first version's offsets, follows
//! ExifTool's `lib/Image/ExifTool/Nikon.pm` (PictureControl2 and
//! PictureControl3), Panasonic's Filter Settings tag, which exiv2
//! does not list, follows `lib/Image/ExifTool/Panasonic.pm`
//! (FilterEffect), and Olympus's Tone Level and Stacked Image tags,
//! which exiv2 does not name, follow `lib/Image/ExifTool/Olympus.pm`
//! (ToneLevel, StackedImage), Fujifilm's grain size and the scale of
//! its white balance shift follow `lib/Image/ExifTool/FujiFilm.pm`
//! (GrainEffectSize, WhiteBalanceFineTune), and a Ricoh GR's maker note, which
//! exiv2 does not read in a DNG, follows `lib/Image/ExifTool/Pentax.pm`
//! (ImageTone, DynamicRangeExpansion, ShadowCorrection, LensCorr,
//! ColorInfo) and `lib/Image/ExifTool/MakerNotes.pm`
//! (MakerNoteRicohPentax), copyright Phil Harvey, distributed under
//! the same terms as Perl (the GPL or the Artistic License); each was
//! checked on the bytes of real files. Leica's film style tag and the
//! GR's Image Control parameters (0x0247) are named by neither, and
//! are ours. The reading code is ours.
//!
//! A setting on that renders in place of the style (a scene mode, a
//! picture effect, an in-camera HDR) takes the frame out of its
//! style's group, as a setting not known does; one that bends the
//! style's tone per scene leaves it in, not fixed
//! ([`AdaptiveKind`]).

mod camera_style;
mod canon;
mod dng;
mod focal_length;
mod frame;
mod fujifilm;
mod hasselblad;
mod identity;
mod jpeg;
mod leica;
mod lens;
mod nikon;
mod olympus;
mod panasonic;
mod ricoh;
mod sony;
#[cfg(test)]
pub(crate) mod tests;
mod tiff;

pub(crate) use camera_style::read_stream;
pub use camera_style::{
    Adaptive, AdaptiveKind, AdaptiveValue, CameraStyle, Maker, camera_style_bytes,
};
pub use canon::{CanonModes, canon_modes_of_note};
pub(crate) use canon::{canon_brackets, canon_modes};
pub use dng::{DngStart, IfdFacts, MapFacts, dng_facts_stream};
pub(crate) use dng::{dng_start_stream, merge_tag_stream};
pub use focal_length::focal_length_35mm_path;
pub(super) use frame::{
    OLYMPUS_ASPECT_FRAME, OLYMPUS_CROP_HEIGHT, OLYMPUS_CROP_WIDTH, OLYMPUS_IMAGE_PROCESSING,
};
pub(crate) use frame::{frame_stream, merged_sensor_stream, merged_stream};
pub use fujifilm::{
    ExternalJpegStyle, FujifilmRawRef, exposure_lift_path, exposure_lift_stream,
    read_fujifilm_external_jpeg, read_fujifilm_external_jpeg_with_ref, read_fujifilm_raw_ref,
};
#[cfg(any(test, feature = "testing"))]
pub use fujifilm::{LIFT_HEAD_READS, lift_heads_read_under};
pub use identity::{TiffIdentity, tiff_identity_stream};
pub(super) use jpeg::{JPEG_HEAD, jpeg_exif, jpeg_head, jpeg_orientation_path};
pub(crate) use lens::maker_note_lens_stream;
pub(super) use nikon::nikon_note_ifd;
pub(crate) use nikon::nikon_zone_stream;
pub(super) use olympus::{OLYMPUS_CAMERA_SETTINGS, olympus_note, olympus_sub};
pub use ricoh::{ricoh_style_of_note, style_debug_path, style_debug_stream};
pub(super) use tiff::{
    Field, TAG_DNG_VERSION, TAG_EXIF_IFD, TAG_IMAGE_LENGTH, TAG_IMAGE_WIDTH, TAG_MAKE,
    TAG_MAKER_NOTE, Tiff, find, int_tag, maker_note, read_up_to, tiff_ifd0, u16_of, u32_of,
};
