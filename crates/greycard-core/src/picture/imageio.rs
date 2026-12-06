// SPDX-License-Identifier: GPL-3.0-or-later

//! A HEIF read through the Mac's own decoder, ImageIO, so that nothing
//! of ours carries an HEVC decoder: the codec is the system's, licensed
//! with it.
//!
//! Only the primary image is read. An image sequence's other frames, a
//! Live Photo's video, the depth and matte auxiliary images, and the
//! HDR gain map are all left where they are; the gain map is the
//! roadmap's to take up with HDR as a whole.
//!
//! ImageIO has no binding in the tree, so its eight functions and four
//! keys are declared here; Core Foundation's and Core Graphics' types
//! and functions come from `objc2-core-foundation` and
//! `objc2-core-graphics`, which winit already carries on the Mac. Every
//! object a Create or Copy function returns is held in a `CFRetained`,
//! which releases it once when dropped; every one of them may be NULL,
//! and is checked. These are C functions, which report a file they
//! cannot read by returning NULL, not by raising: no Objective-C
//! exception is expected across them, and the declarations are
//! `C-unwind`, as `objc2`'s are, so that one would at least not be
//! undefined behavior.
//!
//! The samples are drawn into a bitmap of ours in the image's own color
//! space, at 8 bits for an 8-bit image and at 16 for a deeper one (an
//! iPhone's 10-bit HEIC), so the system converts nothing and quantizes
//! nothing twice: the picture path then reads the space's ICC profile
//! as it reads a JPEG's. A space whose profile that path does not read
//! (not a matrix one, an HDR transfer, a grey one) is drawn instead as
//! floats in extended linear sRGB, the system doing the conversion, and
//! taken as linear floats are.
//!
//! A thumbnail is ImageIO's own (`CGImageSourceCreateThumbnailAtIndex`),
//! made from the image itself, never a small one the file carries, and
//! left as stored, not turned: it comes back in the image's own space,
//! is drawn as above, and is turned by our orientation as the whole
//! image is. Properties alone are read through a source over the file
//! itself, which reads what the container's metadata needs and decodes
//! no sample, so a stance or a probe never reads a HEIF whole.
//!
//! Otherwise ImageIO reads the file's bytes where the caller holds
//! them, not a copy: the data handed to it borrows them, and every object made from
//! it is released, and the autorelease pool around the read drained,
//! before the read returns and the borrow ends.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;

use image::{DynamicImage, ImageBuffer, Pixel, Rgb};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL,
    CGFloat, CGPoint, CGRect, CGSize, kCFAllocatorNull,
};

/// The alpha bits of a bitmap's layout (`kCGBitmapAlphaInfoMask`).
const ALPHA_MASK: u32 = 0x1F;
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGColorSpaceModel, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGImageComponentInfo, kCGColorSpaceExtendedLinearSRGB,
};

use super::MatrixTrc;
use super::imageio_map::{Sample, Value, three_of_four, unpremultiply};
use crate::error::{Error, Result};

// Each Create or Copy function below returns an object the caller owns
// (Core Foundation's Create and Copy rules), released once, or NULL
// when it cannot make one; the Get functions return plain values.
#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C-unwind" {
    /// A source over data in memory; NULL when ImageIO cannot read it.
    fn CGImageSourceCreateWithData(
        data: &CFData,
        options: Option<&CFDictionary>,
    ) -> Option<NonNull<CFType>>;
    /// A source over the file a URL names, read as needed rather than
    /// whole; NULL when ImageIO cannot open or read it.
    fn CGImageSourceCreateWithURL(
        url: &CFURL,
        options: Option<&CFDictionary>,
    ) -> Option<NonNull<CFType>>;
    fn CGImageSourceGetCount(source: &CFType) -> usize;
    /// The decoding status of the image at the index, a
    /// `CGImageSourceStatus` (an `i32`): 0 `kCGImageStatusComplete`, -1
    /// `Incomplete`, -2 `ReadingHeader`, -3 `UnknownType`, -4
    /// `InvalidData`, -5 `UnexpectedEOF`. Complete is only reported
    /// once the image has been read whole, so it is asked for after
    /// the draw; the errors are final and may be seen earlier.
    fn CGImageSourceGetStatusAtIndex(source: &CFType, index: usize) -> i32;
    fn CGImageSourceGetPrimaryImageIndex(source: &CFType) -> usize;
    fn CGImageSourceCopyPropertiesAtIndex(
        source: &CFType,
        index: usize,
        options: Option<&CFDictionary>,
    ) -> Option<NonNull<CFDictionary>>;
    fn CGImageSourceCreateImageAtIndex(
        source: &CFType,
        index: usize,
        options: Option<&CFDictionary>,
    ) -> Option<NonNull<CGImage>>;
    /// A thumbnail of the image at the index, as the options say; NULL
    /// when none can be made.
    fn CGImageSourceCreateThumbnailAtIndex(
        source: &CFType,
        index: usize,
        options: Option<&CFDictionary>,
    ) -> Option<NonNull<CGImage>>;
    static kCGImageSourceShouldCache: &'static CFString;
    static kCGImageSourceCreateThumbnailFromImageAlways: &'static CFString;
    static kCGImageSourceThumbnailMaxPixelSize: &'static CFString;
    static kCGImageSourceCreateThumbnailWithTransform: &'static CFString;
}

/// What ImageIO made of a HEIF.
pub(super) struct Decoded {
    /// The primary image's properties dictionary.
    pub properties: Value,
    /// Its samples, as stored, before the orientation turns them.
    pub samples: DynamicImage,
    /// The ICC profile of the space the samples are in; none when the
    /// system converted them ([`Decoded::converted_from`]).
    pub icc: Option<Vec<u8>>,
    /// The name of the space the system converted the samples from
    /// into extended linear sRGB, when it did.
    pub converted_from: Option<String>,
}

/// The primary image's properties of the file at `path`, without
/// decoding a sample or reading the file whole.
pub(super) fn properties_path(path: &Path) -> Result<Value> {
    objc2::rc::autoreleasepool(|_| {
        let url = CFURL::from_file_path(path).ok_or_else(|| refused("could not name the file"))?;
        // SAFETY: a live URL and no options. NULL when the file will
        // not open or is no image ImageIO reads.
        let source = unsafe { CGImageSourceCreateWithURL(&url, None) }
            .ok_or_else(|| refused("made no image source of the file"))?;
        // SAFETY: the Create rule: ours to release, once.
        let source = unsafe { CFRetained::from_raw(source) };
        let index = primary(&source)?;
        properties_at(&source, index)
    })
}

/// The primary image, its samples drawn whole, and its properties.
pub(super) fn decode(bytes: &[u8]) -> Result<Decoded> {
    decode_at(bytes, None)
}

/// [`decode`], or with `long_edge` ImageIO's own thumbnail of the
/// primary image, no longer than `long_edge` on its long side, made
/// from the image and left as stored (not turned), with the image's
/// properties.
pub(super) fn decode_at(bytes: &[u8], long_edge: Option<u32>) -> Result<Decoded> {
    // Told by the file's own boxes first: on some systems ImageIO
    // reports a cut file as read whole.
    if super::heif_colr::cut_short(bytes) {
        return Err(refused("found the file cut short"));
    }
    // ImageIO may autorelease objects of its own; a worker thread has
    // no pool to drain them, so each read brings its own.
    objc2::rc::autoreleasepool(|_| {
        let (_data, source, index) = open(bytes)?;
        let properties = properties_at(&source, index)?;
        let image = match long_edge {
            None => whole_image(&source, index)?,
            Some(edge) => thumbnail(&source, index, edge)?,
        };
        let size = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
        if size.0 == 0 || size.1 == 0 {
            return Err(Error::Unsupported("an empty picture".into()));
        }
        let space = CGImage::color_space(Some(&image));
        let icc = space
            .as_deref()
            .and_then(|s| CGColorSpace::icc_data(Some(s)))
            .map(|d| d.to_vec());
        let own = space.as_deref().filter(|s| {
            CGColorSpace::model(Some(s)) == CGColorSpaceModel::RGB
                && !s.uses_itur_2100_tf()
                && icc.as_deref().and_then(MatrixTrc::parse).is_some()
        });
        // An image with alpha is drawn with it (Core Graphics draws an
        // alpha only premultiplied) and its colors made straight after,
        // so that it comes to the picture path as a PNG with alpha does:
        // straight colors, whose alpha is then dropped. It is drawn at 16
        // bits at least, so the division loses little.
        let alpha = !matches!(
            CGImage::alpha_info(Some(&image)),
            CGImageAlphaInfo::None
                | CGImageAlphaInfo::NoneSkipLast
                | CGImageAlphaInfo::NoneSkipFirst
        );
        let fourth = if alpha {
            CGImageAlphaInfo::PremultipliedLast.0
        } else {
            CGImageAlphaInfo::NoneSkipLast.0
        };
        let (samples, icc, converted_from) = match own {
            Some(space) if CGImage::bits_per_component(Some(&image)) <= 8 && !alpha => {
                let px = draw::<u8>(&image, size, space, fourth)?;
                (DynamicImage::ImageRgb8(buffer(px, size)?), icc, None)
            }
            Some(space) => {
                let info = fourth | CGImageByteOrderInfo::Order16Little.0;
                let px = draw::<u16>(&image, size, space, info)?;
                (DynamicImage::ImageRgb16(buffer(px, size)?), icc, None)
            }
            None => {
                // SAFETY: the name is an immutable string Core Graphics
                // exports for the life of the process.
                let name = unsafe { kCGColorSpaceExtendedLinearSRGB };
                let linear = CGColorSpace::with_name(Some(name))
                    .ok_or_else(|| refused("has no extended linear sRGB"))?;
                let info =
                    fourth | CGImageComponentInfo::Float.0 | CGImageByteOrderInfo::Order32Little.0;
                let px = draw::<f32>(&image, size, &linear, info)?;
                let from = space
                    .as_deref()
                    .and_then(|s| CGColorSpace::name(Some(s)))
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "an unnamed space".into());
                (
                    DynamicImage::ImageRgb32F(buffer(px, size)?),
                    None,
                    Some(from),
                )
            }
        };
        // ImageIO hands back an image of a cut file as it hands back a
        // whole one, and the draw then leaves the part it could not
        // read as zeros: only the status, asked for after the draw,
        // tells them apart.
        check_status(&source, index, true)?;
        Ok(Decoded {
            properties,
            samples,
            icc,
            converted_from,
        })
    })
}

/// The image at `index` of a live `source`, whole, its samples not
/// decoded until it is drawn.
fn whole_image(source: &CFType, index: usize) -> Result<CFRetained<CGImage>> {
    // SAFETY: the key is an immutable string ImageIO exports for the
    // life of the process.
    let should_cache = unsafe { kCGImageSourceShouldCache };
    // The draw is the one read of the samples, so ImageIO is asked to
    // keep no decoded copy of its own beside ours.
    let options =
        CFDictionary::<CFString, CFBoolean>::from_slices(&[should_cache], &[CFBoolean::new(false)]);
    // SAFETY: a live source, an index under its count, and a dictionary
    // of ImageIO's own key to a boolean. NULL when it makes no image.
    let image =
        unsafe { CGImageSourceCreateImageAtIndex(source, index, Some(options.as_opaque())) }
            .ok_or_else(|| refused("made no image of it"))?;
    // SAFETY: the Create rule: ours to release, once.
    let image = unsafe { CFRetained::from_raw(image) };
    check_status(source, index, false)?;
    Ok(image)
}

/// ImageIO's thumbnail of the image at `index` of a live `source`, no
/// longer than `long_edge`: made from the image itself (a small picture
/// the file carries may be another crop or far smaller), never larger
/// than the image, and not turned, since our orientation turns it.
fn thumbnail(source: &CFType, index: usize, long_edge: u32) -> Result<CFRetained<CGImage>> {
    // SAFETY: ImageIO's own keys, immutable for the process's life.
    let keys = unsafe {
        [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceShouldCache,
            kCGImageSourceThumbnailMaxPixelSize,
        ]
    };
    let edge = CFNumber::new_i64(i64::from(long_edge.max(1)));
    let values: [&CFType; 4] = [
        CFBoolean::new(true),
        CFBoolean::new(false),
        CFBoolean::new(false),
        &edge,
    ];
    let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    // SAFETY: a live source, an index under its count, and a dictionary
    // of ImageIO's own keys to booleans and a number. NULL when it
    // makes no thumbnail.
    let image =
        unsafe { CGImageSourceCreateThumbnailAtIndex(source, index, Some(options.as_opaque())) }
            .ok_or_else(|| refused("made no thumbnail of it"))?;
    // SAFETY: the Create rule: ours to release, once.
    let image = unsafe { CFRetained::from_raw(image) };
    check_status(source, index, false)?;
    Ok(image)
}

/// Refuses the image at `index` of a live `source` when ImageIO says
/// its data is cut or invalid. With `complete`, anything but
/// `kCGImageStatusComplete` is refused, which is right only once the
/// image has been drawn; without it, only the final errors are.
fn check_status(source: &CFType, index: usize, complete: bool) -> Result<()> {
    // SAFETY: a live image source and an index under its count; a
    // status code, no object.
    let status = unsafe { CGImageSourceGetStatusAtIndex(source, index) };
    match status {
        0 => Ok(()),
        -1 | -2 if !complete => Ok(()),
        -5 => Err(refused("found the file cut short")),
        -4 | -3 => Err(refused("found the file's data invalid")),
        _ => Err(refused("did not read the image whole")),
    }
}

/// The index of a live `source`'s primary image; refused when it has
/// none.
fn primary(source: &CFType) -> Result<usize> {
    // SAFETY: a live image source; a count, no object.
    let count = unsafe { CGImageSourceGetCount(source) };
    if count == 0 {
        return Err(refused("found no image in the file"));
    }
    // SAFETY: a live image source; an index, no object.
    let primary = unsafe { CGImageSourceGetPrimaryImageIndex(source) };
    Ok(if primary < count { primary } else { 0 })
}

/// The file's bytes as data that borrows them, an image source over
/// it, and the index of its primary image. The caller drops all three,
/// and drains its autorelease pool, while `bytes` is still borrowed.
fn open(bytes: &[u8]) -> Result<(CFRetained<CFData>, CFRetained<CFType>, usize)> {
    let len = isize::try_from(bytes.len()).map_err(|_| refused("cannot hold a file this long"))?;
    // SAFETY: the pointer and length are the slice's own, and the null
    // deallocator leaves the bytes ours. The data borrows them: it and
    // everything ImageIO makes from it are released inside the caller's
    // autorelease pool, which drains before the caller returns, so no
    // object reads the bytes after the borrow ends.
    let data = unsafe { CFData::with_bytes_no_copy(None, bytes.as_ptr(), len, kCFAllocatorNull) }
        .ok_or_else(|| refused("could not wrap the file"))?;
    // SAFETY: a live CFData and no options. The source retains the data
    // for as long as it needs it.
    let source = unsafe { CGImageSourceCreateWithData(&data, None) }
        .ok_or_else(|| refused("made no image source of the file"))?;
    // SAFETY: the Create rule, as above.
    let source = unsafe { CFRetained::from_raw(source) };
    let index = primary(&source)?;
    Ok((data, source, index))
}

/// The properties of the image at `index`, copied out of Core
/// Foundation's dictionary into a plain tree.
fn properties_at(source: &CFType, index: usize) -> Result<Value> {
    // SAFETY: a live image source and an index under its count.
    let dict = unsafe { CGImageSourceCopyPropertiesAtIndex(source, index, None) }
        .ok_or_else(|| refused("gave no properties for it"))?;
    // SAFETY: a Copy function's result is the caller's to release
    // (Core Foundation's Copy rule), once.
    let dict = unsafe { CFRetained::from_raw(dict) };
    check_status(source, index, false)?;
    Ok(dict_of(&dict, 0))
}

/// How deep a properties dictionary is followed: ImageIO's nest two
/// levels (a `{GPS}` in the top), so this only stops a malformed one.
const DEEPEST: usize = 8;

fn dict_of(dict: &CFDictionary, depth: usize) -> Value {
    // SAFETY: a properties dictionary is made with Core Foundation's
    // type callbacks, so its keys and values are all CF objects, and it
    // is not mutated while we read it: ours alone, and immutable.
    let dict: &CFDictionary<CFType, CFType> = unsafe { dict.cast_unchecked() };
    let (keys, values) = dict.to_vecs();
    let mut out = BTreeMap::new();
    for (key, value) in keys.iter().zip(&values) {
        if let (Some(key), Some(value)) = (key.downcast_ref::<CFString>(), value_of(value, depth)) {
            out.insert(key.to_string(), value);
        }
    }
    Value::Dict(out)
}

fn value_of(value: &CFType, depth: usize) -> Option<Value> {
    if depth >= DEEPEST {
        return None;
    }
    if let Some(s) = value.downcast_ref::<CFString>() {
        Some(Value::Text(s.to_string()))
    } else if let Some(b) = value.downcast_ref::<CFBoolean>() {
        Some(Value::Number(if b.as_bool() { 1.0 } else { 0.0 }))
    } else if let Some(n) = value.downcast_ref::<CFNumber>() {
        n.as_f64().map(Value::Number)
    } else if let Some(list) = value.downcast_ref::<CFArray>() {
        // SAFETY: as for the dictionary: a properties array holds CF
        // objects only, and is not mutated while we read it.
        let list: &CFArray<CFType> = unsafe { list.cast_unchecked() };
        Some(Value::List(
            list.iter()
                .filter_map(|v| value_of(&v, depth + 1))
                .collect(),
        ))
    } else {
        value
            .downcast_ref::<CFDictionary>()
            .map(|d| dict_of(d, depth + 1))
    }
}

/// The image drawn whole into a bitmap of ours: four `T` a pixel, in
/// `space`, laid out as `info` says, the fourth skipped or, for an
/// image with alpha, its alpha, which then leaves the colors straight
/// ([`unpremultiply`]). A picture past [`super::MAX_PICTURE_PIXELS`],
/// the cap every other picture's read is held to, is refused before a
/// byte of it is allocated.
fn draw<T: Sample + Default>(
    image: &CGImage,
    (w, h): (usize, usize),
    space: &CGColorSpace,
    info: u32,
) -> Result<Vec<T>> {
    let too_large = || Error::Unsupported(format!("a {w} by {h} picture is too large to hold"));
    let row = w.checked_mul(4).ok_or_else(too_large)?;
    let len = row.checked_mul(h).ok_or_else(too_large)?;
    let bytes_per_row = row.checked_mul(size_of::<T>()).ok_or_else(too_large)?;
    bytes_per_row.checked_mul(h).ok_or_else(too_large)?;
    match (u32::try_from(w), u32::try_from(h)) {
        (Ok(w), Ok(h)) => super::within_cap(w, h)?,
        _ => return Err(too_large()),
    }
    let mut samples: Vec<T> = Vec::new();
    samples.try_reserve_exact(len).map_err(|_| too_large())?;
    samples.resize(len, T::default());
    // SAFETY: `samples` holds `bytes_per_row * h` bytes, aligned for
    // `T`, which is the component Core Graphics writes; the context
    // borrows the buffer and is dropped below, before the buffer is
    // read or moved. A layout Core Graphics does not draw comes back
    // NULL.
    let context = unsafe {
        CGBitmapContextCreate(
            samples.as_mut_ptr().cast::<c_void>(),
            w,
            h,
            8 * size_of::<T>(),
            bytes_per_row,
            Some(space),
            info,
        )
    }
    .ok_or_else(|| refused("could not draw it at its depth"))?;
    let whole = CGRect::new(
        CGPoint::new(0.0, 0.0),
        CGSize::new(w as CGFloat, h as CGFloat),
    );
    CGContext::draw_image(Some(&context), whole, Some(image));
    drop(context);
    if info & ALPHA_MASK == CGImageAlphaInfo::PremultipliedLast.0 {
        unpremultiply(&mut samples);
    }
    three_of_four(samples, w, h, row).ok_or_else(too_large)
}

/// Three samples a pixel as an image of the size.
fn buffer<T>(px: Vec<T>, (w, h): (usize, usize)) -> Result<ImageBuffer<Rgb<T>, Vec<T>>>
where
    Rgb<T>: Pixel<Subpixel = T>,
{
    let (w, h) = (u32::try_from(w), u32::try_from(h));
    match (w, h) {
        (Ok(w), Ok(h)) => ImageBuffer::from_raw(w, h, px),
        _ => None,
    }
    .ok_or_else(|| Error::Unsupported("a picture too large to hold".into()))
}

fn refused(what: &str) -> Error {
    Error::Decode(format!("the system's HEIF decoder {what}"))
}

/// These run on the Mac alone, CI's macOS job among them. There is no
/// HEIC fixture, so each test has ImageIO encode one of a synthetic
/// gradient first; where the system has no HEVC encoder (a virtual
/// machine may lack one) the test says so and passes, since there is
/// nothing to read back.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::Orientation;
    use objc2_core_foundation::CFMutableData;
    use objc2_core_graphics::{
        CGBitmapContextCreateImage, kCGColorSpaceDisplayP3, kCGColorSpaceSRGB,
    };

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C-unwind" {
        fn CGImageDestinationCreateWithData(
            data: &CFMutableData,
            kind: &CFString,
            count: usize,
            options: Option<&CFDictionary>,
        ) -> Option<NonNull<CFType>>;
        fn CGImageDestinationAddImage(
            destination: &CFType,
            image: &CGImage,
            properties: Option<&CFDictionary>,
        );
        fn CGImageDestinationFinalize(destination: &CFType) -> bool;
        static kCGImagePropertyOrientation: &'static CFString;
        static kCGImageDestinationLossyCompressionQuality: &'static CFString;
    }

    const W: usize = 48;
    const H: usize = 32;

    /// The gradient's sample at a pixel, 16 bits: red across, green
    /// down, blue a constant.
    fn gradient(x: usize, y: usize) -> [u16; 3] {
        [
            (x * 65535 / (W - 1)) as u16,
            (y * 65535 / (H - 1)) as u16,
            0x6000,
        ]
    }

    /// The gradient as a HEIC in the named space with the orientation
    /// tag, at the encoder's best quality; none, said, where the system
    /// writes no HEIC.
    fn heic(space: &CFString, orientation: i32) -> Option<Vec<u8>> {
        let mut px = vec![0u16; W * H * 4];
        for y in 0..H {
            for x in 0..W {
                px[(y * W + x) * 4..][..3].copy_from_slice(&gradient(x, y));
            }
        }
        let space = CGColorSpace::with_name(Some(space)).unwrap();
        let info = CGImageAlphaInfo::NoneSkipLast.0 | CGImageByteOrderInfo::Order16Little.0;
        // SAFETY: `px` holds the bitmap whole and outlives the context,
        // which the image is copied out of before either goes.
        let context = unsafe {
            CGBitmapContextCreate(px.as_mut_ptr().cast(), W, H, 16, W * 8, Some(&space), info)
        }
        .unwrap();
        let image = CGBitmapContextCreateImage(Some(&context)).unwrap();
        drop(context);
        let data = CFMutableData::new(None, 0).unwrap();
        let kind = CFString::from_static_str("public.heic");
        // SAFETY: live arguments; NULL for a type the system cannot write.
        let Some(destination) =
            (unsafe { CGImageDestinationCreateWithData(&data, &kind, 1, None) })
        else {
            eprintln!("skipped: this system writes no HEIC (no HEVC encoder)");
            return None;
        };
        // SAFETY: the Create rule.
        let destination = unsafe { CFRetained::from_raw(destination) };
        // SAFETY: ImageIO's own keys, immutable for the process's life.
        let keys = unsafe {
            [
                kCGImagePropertyOrientation,
                kCGImageDestinationLossyCompressionQuality,
            ]
        };
        let values = [CFNumber::new_i32(orientation), CFNumber::new_f64(1.0)];
        let properties =
            CFDictionary::<CFString, CFNumber>::from_slices(&keys, &[&values[0], &values[1]]);
        // SAFETY: a live destination, image, and dictionary.
        let written = unsafe {
            CGImageDestinationAddImage(&destination, &image, Some(properties.as_opaque()));
            CGImageDestinationFinalize(&destination)
        };
        if !written {
            eprintln!("skipped: this system could not encode a HEIC (no HEVC encoder)");
            return None;
        }
        Some(data.to_vec())
    }

    /// The gradient comes back through our decoder as it went in, to
    /// within what a lossy codec at its best quality and 4:2:0 chroma
    /// keep of a smooth ramp, in Display P3 by its profile.
    #[test]
    fn a_heic_comes_back_as_it_was_written() {
        // SAFETY: Core Graphics' own name, immutable.
        let Some(bytes) = heic(unsafe { kCGColorSpaceDisplayP3 }, 1) else {
            return;
        };
        assert!(super::super::is_heif(&bytes));
        let decoded = decode(&bytes).unwrap();
        assert_eq!(decoded.converted_from, None);
        let size = (decoded.samples.width(), decoded.samples.height());
        assert_eq!(size, (W as u32, H as u32));
        let back = decoded.samples.to_rgb16();
        let (mut worst, mut sum) = (0f64, 0f64);
        for y in 0..H {
            for x in 0..W {
                let want = gradient(x, y);
                let got = back.get_pixel(x as u32, y as u32).0;
                for c in 0..3 {
                    let d = (f64::from(got[c]) - f64::from(want[c])).abs() / 65535.0;
                    worst = worst.max(d);
                    sum += d;
                }
            }
        }
        let mean = sum / (W * H * 3) as f64;
        assert!(worst < 0.06 && mean < 0.01, "worst {worst}, mean {mean}");

        let icc = decoded.icc.as_deref().expect("the profile comes with it");
        let profile = MatrixTrc::parse(icc).expect("a matrix profile");
        let name = profile.description.clone().unwrap_or_default();
        assert!(name.contains("P3"), "{name}");
        let picture = super::super::decode_picture(&bytes).unwrap();
        assert!(picture.space.contains("P3"), "{}", picture.space);
        assert_eq!((picture.image.width, picture.image.height), (W, H));
        // Display P3's white is D65's.
        let d65 = crate::illuminant::D65;
        assert!(
            (picture.white.x - d65.x).abs() < 1e-3 && (picture.white.y - d65.y).abs() < 1e-3,
            "{:?}",
            picture.white
        );
    }

    /// A cut file is an error, never a blank picture: at a tenth, a
    /// half, and all but the last byte of the file, in the decode, the
    /// thumbnail, and the path read.
    #[test]
    fn a_cut_heic_is_refused() {
        // SAFETY: Core Graphics' own name, immutable.
        let Some(bytes) = heic(unsafe { kCGColorSpaceSRGB }, 1) else {
            return;
        };
        let path = super::super::tests::scratch("cut.heic");
        for keep in [bytes.len() / 10, bytes.len() / 2, bytes.len() - 1] {
            let cut = &bytes[..keep];
            assert!(decode(cut).is_err(), "decode of {keep} bytes");
            assert!(decode_at(cut, Some(16)).is_err(), "thumbnail of {keep}");
            std::fs::write(&path, cut).unwrap();
            assert!(
                super::super::heif_samples_path(&path, None).is_err(),
                "path read of {keep}"
            );
        }
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// A portrait tag turns the picture, and the probe, the stance, and
    /// the decode read it alike.
    #[test]
    fn a_heic_s_orientation_is_read_everywhere_alike() {
        // SAFETY: Core Graphics' own name, immutable.
        let Some(bytes) = heic(unsafe { kCGColorSpaceSRGB }, 6) else {
            return;
        };
        let picture = super::super::decode_picture(&bytes).unwrap();
        assert_eq!((picture.image.width, picture.image.height), (H, W));
        let path = super::super::tests::scratch("portrait.heic");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            super::super::stance_path(&path).unwrap(),
            (Orientation::Rotate90, Some((W as u32, H as u32)))
        );
        let probe = super::super::probe_path(&path).unwrap();
        assert_eq!(probe.orientation, Orientation::Rotate90);
        let (samples, icc, orientation) = super::super::heif_samples_path(&path, None).unwrap();
        assert_eq!((samples.width(), samples.height()), (W as u32, H as u32));
        assert_eq!(orientation, Orientation::Rotate90);
        assert!(icc.is_some());
        // The system's thumbnail is the image small, as stored (not
        // turned), with its space's profile and the same tag.
        let (small, small_icc, small_turn) =
            super::super::heif_samples_path(&path, Some(16)).unwrap();
        assert_eq!(small.width(), 16, "{}x{}", small.width(), small.height());
        assert!((10..=11).contains(&small.height()), "{}", small.height());
        assert_eq!(small_turn, Orientation::Rotate90);
        assert!(small_icc.is_some());
        // Red runs across the stored image, so across the thumbnail too.
        let px = small.to_rgb16();
        let red = |x: u32| px.get_pixel(x, small.height() / 2).0[0];
        assert!(red(1) < red(14), "{} {}", red(1), red(14));
        assert!(crate::decode::is_frame_path(&path));
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }
}
