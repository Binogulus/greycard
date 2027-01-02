//! A rendered picture encoded in its format, with what it says of
//! where it came from.

use std::path::Path;

use anyhow::{Context, Result, bail};
use greycard_core::decode::RawMetadata;
use greycard_core::exif;
use greycard_core::exif::{Provenance, Rights, Tags};

use super::format::Format;
use super::landing::{Onto, land};
use super::rendering::{Pixels, Rendered};
use super::settings::{Metadata, Settings};
use super::space::Space;
use crate::export::jxl;

/// What an export says about itself beyond the source's tags: where
/// it came from and the edit that made it, both into the XMP; and the
/// frame's own words, over the settings' rights.
#[derive(Debug, Clone, Default)]
pub struct Origin {
    /// The source file's name.
    pub source_name: Option<String>,
    /// The edit's JSON, less what makes none of the picture.
    pub edit: Option<String>,
    /// The frame's title, caption, keywords, location, stars, and label
    /// ([`said_of`]), each over the settings' [`Settings::rights`]
    /// where it is said.
    pub said: Rights,
    /// The 35 mm equivalent focal length (`FocalLengthIn35mmFormat`),
    /// in millimeters, when the source file carries one.
    pub focal_length_35mm: Option<u16>,
}

/// What a frame's meta says for its exports: its creator, its rights,
/// and its creator's contact ([`Rights::with_credit`]), its title, its caption,
/// and its location, as [`Rights::with_frame`] reads them, its
/// keywords as flat words ([`Rights::with_keywords`], every part of a
/// path, as Lightroom exports its parents) with their paths beside
/// them in Lightroom's form ([`Rights::with_hierarchy`]), its stars and
/// its label's name as the sidecar's XMP writes them
/// ([`Rights::with_marks`]), and its position, for the GPS directory
/// ([`Rights::with_position`]), or its position withheld, which leaves
/// the camera's out ([`Rights::with_position_withheld`]). A reject is
/// not said, nor written as the sidecar's `-1`: as with Lightroom, a
/// flag stays with the catalog. With nothing said of the position here,
/// the worker reads another tool's from the XMP beside the frame
/// (`queue::Frame::take_position`).
/// An author and a copyright it does not say are the settings'.
pub fn said_of(meta: &greycard_edit::Meta) -> Rights {
    let label = match meta.label {
        greycard_edit::meta::Label::None => "",
        l => l.name(),
    };
    let credit = &meta.credit;
    let said = Rights::default()
        .with_credit(
            &credit.creator,
            &credit.copyright,
            credit.status.marked(),
            greycard_core::exif::Terms {
                usage_terms: &credit.usage_terms,
                web_statement: &credit.rights_url,
                email: &credit.email,
                website: &credit.website,
                phone: &credit.phone,
                address: &credit.address,
                contact_city: &credit.contact_city,
                contact_region: &credit.contact_region,
                contact_postcode: &credit.contact_postcode,
                contact_country: &credit.contact_country,
                data_mining: &credit.data_mining,
            },
        )
        .with_frame(
            &meta.title,
            &meta.caption,
            [&meta.sublocation, &meta.city, &meta.state, &meta.country],
        )
        .with_keywords(
            greycard_edit::meta::flat_words(&meta.keywords)
                .iter()
                .map(String::as_str),
        )
        .with_hierarchy(
            greycard_edit::meta::lightroom_paths(&meta.keywords)
                .iter()
                .map(String::as_str),
        )
        .with_marks(meta.rating, label);
    match meta.position {
        Some(greycard_edit::meta::Place::Withheld) => said.with_position_withheld(),
        place => said.with_position(place.and_then(|p| p.at()).map(Into::into)),
    }
}

/// Write a rendered picture to `path` in the settings' format, with
/// the source's EXIF carried over when `source` gives it, and the
/// export's own account of itself in the XMP; the frame's words and the
/// settings' rights over the source's, or alone when there is nothing
/// else to carry. Under [`Metadata::None`], none of them.
pub fn write(
    rendered: &Rendered,
    settings: &Settings,
    path: &Path,
    source: Option<&RawMetadata>,
    origin: &Origin,
) -> Result<()> {
    let bytes = encode(rendered, settings, source, origin)?;
    land(path, &bytes, Onto::Any).with_context(|| format!("writing {}", path.display()))
}

/// The file [`write`] writes, whole in memory: what an export hashes
/// for its record and then puts in place ([`land`]), with no second pass
/// over it and no moment between the write and a read-back for another
/// program to put its own in.
pub fn encode(
    rendered: &Rendered,
    settings: &Settings,
    source: Option<&RawMetadata>,
    origin: &Origin,
) -> Result<Vec<u8>> {
    use image::codecs::{
        jpeg::{JpegEncoder, PixelDensity},
        png::PngEncoder,
    };
    use image::{ExtendedColorType, ImageEncoder};
    // A grey space's picture is one channel and a color space's three;
    // anything else was not rendered for these settings.
    let grey = rendered.is_grey();
    // A sheet's profile file that does not serve is refused here as
    // well as before the render, so nothing is written in its place.
    settings.space.check()?;
    if grey != settings.space.is_grey() {
        bail!(
            "a picture of {} channels for {}",
            if grey { 1 } else { 3 },
            settings.space.name()
        );
    }
    // What the sheet asked for, in its words; the file's own color
    // facts (its profile, the EXIF's color space) follow the space its
    // values are in.
    let output = settings.describe();
    let settings = &Settings {
        space: settings.file_space(),
        ..settings.clone()
    };
    let eight = if grey {
        ExtendedColorType::L8
    } else {
        ExtendedColorType::Rgb8
    };
    let icc = if settings.embeds_profile() {
        Some(settings.space.icc()?)
    } else {
        None
    };
    let (w, h) = (rendered.width, rendered.height);
    let rights = origin.said.clone().over(&settings.rights);
    let source = source.filter(|_| settings.metadata != Metadata::None);
    let edit = origin
        .edit
        .as_deref()
        .filter(|_| settings.metadata == Metadata::All);
    let provenance = source.map(|metadata| Provenance {
        metadata,
        software: SOFTWARE,
        width: w,
        height: h,
        srgb: settings.space == Space::Srgb,
        written: Some(std::time::SystemTime::now()),
        source_name: origin.source_name.as_deref(),
        output: Some(&output),
        edit,
        rights: &rights,
        focal_length_35mm: origin.focal_length_35mm,
    });
    // With no source's tags to carry, the user's rights and words alone,
    // when said; under Metadata None nothing, theirs included.
    let tags = match &provenance {
        Some(p) => Tags::Provenance(p),
        None if settings.metadata != Metadata::None && !rights.is_empty() => Tags::Rights(&rights),
        None => Tags::Nothing,
    };
    let payload = match tags {
        Tags::Provenance(p) => Some(exif::payload(p).context("the EXIF")?),
        Tags::Rights(r) => exif::rights_payload(r).context("the EXIF")?,
        Tags::Nothing => None,
    };
    let packet = |limit: Option<usize>| match tags {
        Tags::Provenance(p) => Some(exif::xmp(p, limit)),
        Tags::Rights(r) => exif::rights_xmp(r),
        Tags::Nothing => None,
    };
    // The image crate's encoders take no XMP: the JPEG and the PNG are
    // encoded to memory and get their packet before they are written.
    let mut bytes: Vec<u8> = Vec::new();
    match (&rendered.pixels, settings.format) {
        (Pixels::Eight(p), Format::Jpeg) => {
            let mut enc = JpegEncoder::new_with_quality(&mut bytes, settings.quality.clamp(1, 100));
            enc.set_pixel_density(PixelDensity::dpi(exif::EXPORT_PPI));
            if let Some(icc) = icc {
                enc.set_icc_profile(icc).context("a profile in a JPEG")?;
            }
            if let Some(exif) = payload {
                enc.set_exif_metadata(exif).context("EXIF in a JPEG")?;
            }
            enc.write_image(p, w, h, eight)?;
        }
        (Pixels::Eight(p), Format::Png) => {
            let mut enc = PngEncoder::new(&mut bytes);
            if let Some(icc) = icc {
                enc.set_icc_profile(icc).context("a profile in a PNG")?;
            }
            if let Some(exif) = payload {
                enc.set_exif_metadata(exif).context("EXIF in a PNG")?;
            }
            enc.write_image(p, w, h, eight)?;
            bytes = exif::with_png_resolution(bytes);
        }
        (Pixels::Sixteen(p), Format::Tiff) => {
            let mut cursor = std::io::Cursor::new(&mut bytes);
            let write = if grey {
                exif::write_grey16_tiff_tagged
            } else {
                exif::write_rgb16_tiff_tagged
            };
            write(&mut cursor, w, h, p, icc.as_deref(), tags).context("writing the TIFF")?;
        }
        (Pixels::Eight(p), Format::Tiff8) => {
            let mut cursor = std::io::Cursor::new(&mut bytes);
            let write = if grey {
                exif::write_grey8_tiff_tagged
            } else {
                exif::write_rgb8_tiff_tagged
            };
            write(&mut cursor, w, h, p, icc.as_deref(), tags).context("writing the TIFF")?;
        }
        // image-webp straight, not through the image crate, whose
        // encoder takes no XMP: here the packet goes in as a chunk of
        // its own, with the profile and the EXIF.
        (Pixels::Eight(p), Format::WebP) => {
            use image_webp::{ColorType, EncodingError, WebPEncoder};
            // libwebp, which most readers are, takes no side over
            // 16383 px; image-webp writes 16384. Refused as image-webp
            // refuses a larger one, in its own words.
            if w > WEBP_MAX_SIDE || h > WEBP_MAX_SIDE {
                return Err(EncodingError::InvalidDimensions.into());
            }
            let mut enc = WebPEncoder::new(&mut bytes);
            if let Some(icc) = icc {
                enc.set_icc_profile(icc);
            }
            if let Some(exif) = payload {
                enc.set_exif_metadata(exif);
            }
            if let Some(packet) = packet(None) {
                enc.set_xmp_metadata(packet.into_bytes());
            }
            // One channel goes in as three equal ones (`file_space`).
            let kind = if grey { ColorType::L8 } else { ColorType::Rgb8 };
            enc.encode(p, w, h, kind)?;
        }
        (Pixels::Sixteen(p), Format::JpegXl) => {
            let said = jxl::Said {
                exif: payload,
                xmp: packet(None).map(String::into_bytes),
            };
            bytes = jxl::encode(p, (w, h), grey, &settings.space, settings.quality, said)?;
        }
        _ => bail!("the pixels are not the format's"),
    }
    if !matches!(tags, Tags::Nothing) && matches!(settings.format, Format::Jpeg | Format::Png) {
        bytes = exif::with_packet(bytes, |limit| packet(limit).unwrap_or_default());
    }
    Ok(bytes)
}

/// The longest side a WebP export may have: libwebp's
/// `WEBP_MAX_DIMENSION`.
pub const WEBP_MAX_SIDE: u32 = 16383;

/// The `Software` tag on what the editor writes.
pub const SOFTWARE: &str = concat!("greycard ", env!("CARGO_PKG_VERSION"));

#[cfg(test)]
mod tests;
