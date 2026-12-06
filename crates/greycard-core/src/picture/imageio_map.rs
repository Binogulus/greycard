// SPDX-License-Identifier: GPL-3.0-or-later

//! What the system's decoder says of a HEIF, taken onto what the
//! picture path makes of a JPEG: the file sniffed, the properties
//! dictionary ImageIO reports read as the EXIF rawler would have read
//! from the file's own TIFF structure, and the samples ImageIO draws
//! taken from four a pixel to three.
//!
//! Nothing here calls the system, so all of it is tested on every
//! platform; [`super::imageio`] does the calling on the Mac, where
//! alone it is built outside the tests. The dictionary comes to us as a
//! plain [`Value`] tree, which [`super::imageio`] copies out of Core
//! Foundation's.
//!
//! The keys are ImageIO's (`CGImageProperties.h`): the top level holds
//! the pixel size and the orientation, `{TIFF}` the camera and the
//! rights, `{Exif}` the exposure, and `{GPS}` the place. ImageIO gives
//! a rational as a number, a degree of latitude as one decimal number
//! with its hemisphere apart, and a GPS time as text, so each is turned
//! back into the rationals rawler holds.

use std::collections::BTreeMap;

use ::rawler::exif::{Exif, ExifGPS};
use ::rawler::formats::tiff::{Rational, SRational};

use super::{Stance, Tags};
use crate::decode::rawler_backend::RawMetadata;
use crate::raw::Orientation;

/// A value of a properties dictionary: a Core Foundation string,
/// number (or boolean, as 0 or 1), array, or dictionary. Anything else
/// (a `CFData`, a date) is not carried.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Value {
    Number(f64),
    Text(String),
    List(Vec<Value>),
    Dict(BTreeMap<String, Value>),
}

impl Value {
    fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(d) => d.get(key),
            _ => None,
        }
    }

    fn number(&self) -> Option<f64> {
        match self {
            Value::Number(v) if v.is_finite() => Some(*v),
            _ => None,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    fn list(&self) -> Option<&[Value]> {
        match self {
            Value::List(l) => Some(l),
            _ => None,
        }
    }
}

/// The orientation the properties give and the pixel size before it
/// turns them: ImageIO's `Orientation` at the top level is the one it
/// shows the image by (a HEIF's own rotation and mirror, which it reads
/// from the container), and `PixelWidth` and `PixelHeight` are the
/// image as stored, which is what [`super::imageio`] draws.
pub(super) fn stance_of(properties: &Value) -> Stance {
    let size = |key: &str| {
        properties
            .get(key)
            .and_then(Value::number)
            .and_then(whole::<u32>)
    };
    let size = match (size("PixelWidth"), size("PixelHeight")) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
        _ => None,
    };
    (orientation_of(properties), size)
}

/// The orientation tag as the file gives it: the top level's, else the
/// `{TIFF}` dictionary's.
fn orientation_tag(properties: &Value) -> Option<u16> {
    properties
        .get("Orientation")
        .or_else(|| properties.get("{TIFF}")?.get("Orientation"))
        .and_then(Value::number)
        .and_then(whole::<u16>)
}

/// The orientation the tag names, `Normal` without one or for a value
/// EXIF has not.
fn orientation_of(properties: &Value) -> Orientation {
    orientation_tag(properties)
        .and_then(Orientation::from_exif)
        .unwrap_or_default()
}

/// The properties as the picture path's tags: what `read_tags` makes of
/// a JPEG's EXIF, field for field where ImageIO names one.
pub(super) fn tags_of(properties: &Value) -> Tags {
    let tiff = properties.get("{TIFF}");
    fn at<'a>(dict: Option<&'a Value>, key: &str) -> Option<&'a Value> {
        dict?.get(key)
    }
    let text = |dict: Option<&Value>, key: &str| {
        at(dict, key)
            .and_then(Value::text)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let make = text(tiff, "Make").unwrap_or_default();
    let model = text(tiff, "Model").unwrap_or_default();
    let orientation = orientation_of(properties);

    let e = properties.get("{Exif}");
    let num = |key: &str| at(e, key).and_then(Value::number);
    let short = |key: &str| num(key).and_then(whole::<u16>);
    let long = |key: &str| num(key).and_then(whole::<u32>);
    let unsigned = |key: &str| num(key).and_then(rational);
    let signed = |key: &str| num(key).and_then(srational);
    let exif = Exif {
        orientation: orientation_tag(properties),
        copyright: text(tiff, "Copyright"),
        artist: text(tiff, "Artist"),
        modify_date: text(tiff, "DateTime"),
        lens_spec: at(e, "LensSpecification")
            .and_then(Value::list)
            .and_then(|l| {
                let r: Vec<Rational> = l
                    .iter()
                    .filter_map(Value::number)
                    .filter_map(rational)
                    .collect();
                <[Rational; 4]>::try_from(r).ok()
            }),
        exposure_time: unsigned("ExposureTime"),
        fnumber: unsigned("FNumber"),
        aperture_value: unsigned("ApertureValue"),
        brightness_value: signed("BrightnessValue"),
        iso_speed_ratings: at(e, "ISOSpeedRatings")
            .and_then(Value::list)
            .and_then(|l| l.first())
            .and_then(Value::number)
            .and_then(whole::<u16>),
        iso_speed: long("ISOSpeed"),
        recommended_exposure_index: long("RecommendedExposureIndex"),
        sensitivity_type: short("SensitivityType"),
        exposure_bias: signed("ExposureBiasValue"),
        date_time_original: text(e, "DateTimeOriginal"),
        create_date: text(e, "DateTimeDigitized"),
        exposure_program: short("ExposureProgram"),
        offset_time: text(e, "OffsetTime"),
        offset_time_original: text(e, "OffsetTimeOriginal"),
        offset_time_digitized: text(e, "OffsetTimeDigitized"),
        sub_sec_time: text(e, "SubsecTime"),
        sub_sec_time_original: text(e, "SubsecTimeOriginal"),
        sub_sec_time_digitized: text(e, "SubsecTimeDigitized"),
        shutter_speed_value: signed("ShutterSpeedValue"),
        max_aperture_value: unsigned("MaxApertureValue"),
        subject_distance: unsigned("SubjectDistance"),
        metering_mode: short("MeteringMode"),
        light_source: short("LightSource"),
        flash: short("Flash"),
        focal_length: unsigned("FocalLength"),
        color_space: short("ColorSpace"),
        flash_energy: unsigned("FlashEnergy"),
        exposure_mode: short("ExposureMode"),
        white_balance: short("WhiteBalance"),
        scene_capture_type: short("SceneCaptureType"),
        subject_distance_range: short("SubjectDistRange"),
        owner_name: text(e, "CameraOwnerName"),
        serial_number: text(e, "BodySerialNumber"),
        lens_serial_number: text(e, "LensSerialNumber"),
        lens_make: text(e, "LensMake"),
        lens_model: text(e, "LensModel"),
        gps: properties.get("{GPS}").map(gps_of),
        ..Exif::default()
    };
    Tags {
        metadata: RawMetadata {
            exif,
            model: model.clone(),
            make: make.clone(),
            lens: None,
            unique_image_id: None,
            rating: None,
        },
        orientation,
        make,
        model,
    }
}

/// The `{GPS}` dictionary as rawler's GPS directory.
fn gps_of(gps: &Value) -> ExifGPS {
    let text = |key: &str| gps.get(key).and_then(Value::text).map(str::to_string);
    let num = |key: &str| gps.get(key).and_then(Value::number);
    let unsigned = |key: &str| num(key).and_then(rational);
    ExifGPS {
        gps_version_id: gps.get("GPSVersion").and_then(Value::list).and_then(|l| {
            let v: Vec<u8> = l
                .iter()
                .filter_map(Value::number)
                .filter_map(whole::<u8>)
                .collect();
            <[u8; 4]>::try_from(v).ok()
        }),
        gps_latitude_ref: text("LatitudeRef"),
        gps_latitude: num("Latitude").and_then(degrees),
        gps_longitude_ref: text("LongitudeRef"),
        gps_longitude: num("Longitude").and_then(degrees),
        gps_altitude_ref: num("AltitudeRef").and_then(whole::<u8>),
        gps_altitude: unsigned("Altitude"),
        gps_timestamp: gps
            .get("TimeStamp")
            .and_then(Value::text)
            .and_then(time_of_day),
        gps_satellites: text("Satellites"),
        gps_status: text("Status"),
        gps_measure_mode: text("MeasureMode"),
        gps_dop: unsigned("DOP"),
        gps_speed_ref: text("SpeedRef"),
        gps_speed: unsigned("Speed"),
        gps_track_ref: text("TrackRef"),
        gps_track: unsigned("Track"),
        gps_img_direction_ref: text("ImgDirectionRef"),
        gps_img_direction: unsigned("ImgDirection"),
        gps_map_datum: text("MapDatum"),
        gps_dest_latitude_ref: text("DestLatitudeRef"),
        gps_dest_latitude: num("DestLatitude").and_then(degrees),
        gps_dest_longitude_ref: text("DestLongitudeRef"),
        gps_dest_longitude: num("DestLongitude").and_then(degrees),
        gps_dest_bearing_ref: text("DestBearingRef"),
        gps_dest_bearing: unsigned("DestBearing"),
        gps_dest_distance_ref: text("DestDistanceRef"),
        gps_dest_distance: unsigned("DestDistance"),
        gps_date_stamp: text("DateStamp"),
        // Apple's spelling (kCGImagePropertyGPSDifferental), not ours.
        gps_differential: num("Differental").and_then(whole::<u16>),
        gps_h_positioning_error: unsigned("HPositioningError"),
        ..ExifGPS::default()
    }
}

/// A number that is a whole one in `T`'s range.
fn whole<T: TryFrom<u64>>(v: f64) -> Option<T> {
    (v >= 0.0 && v.fract() == 0.0 && v <= u64::MAX as f64)
        .then(|| T::try_from(v as u64).ok())
        .flatten()
}

/// The fraction nearest `v` whose terms fit in `max`, by its continued
/// fraction: ImageIO took the file's rational to a double, and this
/// gives it back where the double holds it exactly (1/250 from 0.004,
/// 89/50 from 1.78), and the nearest the terms allow otherwise.
fn fraction(v: f64, max: u64) -> Option<(u64, u64)> {
    if !v.is_finite() || v < 0.0 || v > max as f64 {
        return None;
    }
    // The last two convergents, numerator and denominator.
    let (mut h0, mut h1, mut k0, mut k1) = (0u64, 1u64, 1u64, 0u64);
    let mut x = v;
    // A double's continued fraction ends within this many terms.
    for _ in 0..64 {
        let a = x.floor();
        let next = (a as u64)
            .checked_mul(h1)
            .and_then(|h| h.checked_add(h0))
            .zip((a as u64).checked_mul(k1).and_then(|k| k.checked_add(k0)))
            .filter(|&(h, k)| h <= max && k <= max);
        let Some((h2, k2)) = next else {
            break;
        };
        (h0, h1, k0, k1) = (h1, h2, k1, k2);
        let rest = x - a;
        if rest <= 0.0 || (h1 as f64 / k1 as f64 - v).abs() <= v * f64::EPSILON {
            break;
        }
        x = 1.0 / rest;
    }
    (k1 > 0).then_some((h1, k1))
}

fn rational(v: f64) -> Option<Rational> {
    let (n, d) = fraction(v, u64::from(u32::MAX))?;
    Some(Rational::new(n as u32, d as u32))
}

fn srational(v: f64) -> Option<SRational> {
    let (n, d) = fraction(v.abs(), i32::MAX as u64)?;
    let n = n as i32;
    Some(SRational::new(if v < 0.0 { -n } else { n }, d as i32))
}

/// Decimal degrees as EXIF's degrees, minutes, and seconds, the
/// seconds to a ten-thousandth, which is what cameras and phones write.
fn degrees(v: f64) -> Option<[Rational; 3]> {
    if !v.is_finite() || !(0.0..=360.0).contains(&v) {
        return None;
    }
    let tenths = (v * 3600.0 * 10_000.0).round() as u64;
    let (deg, rest) = (tenths / 36_000_000, tenths % 36_000_000);
    let (min, sec) = (rest / 600_000, rest % 600_000);
    Some([
        Rational::new(deg as u32, 1),
        Rational::new(min as u32, 1),
        reduced(sec, 10_000),
    ])
}

/// A GPS time, `HH:MM:SS` with a fraction of a second or none, as
/// three rationals.
fn time_of_day(text: &str) -> Option<[Rational; 3]> {
    let mut parts = text.trim().split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || h > 24 || m > 59 || !(0.0..61.0).contains(&s) {
        return None;
    }
    Some([
        Rational::new(h, 1),
        Rational::new(m, 1),
        reduced((s * 1000.0).round() as u64, 1000),
    ])
}

fn reduced(n: u64, d: u64) -> Rational {
    let gcd = |mut a: u64, mut b: u64| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a.max(1)
    };
    let g = gcd(n, d);
    Rational::new((n / g) as u32, (d / g) as u32)
}

/// A sample of a bitmap Core Graphics draws: an 8- or 16-bit integer,
/// or a float, whose full scale is [`Sample::ONE`].
pub(super) trait Sample: Copy {
    const ONE: f32;
    fn value(self) -> f32;
    fn of(v: f32) -> Self;
}

impl Sample for u8 {
    const ONE: f32 = 255.0;
    fn value(self) -> f32 {
        f32::from(self)
    }
    fn of(v: f32) -> Self {
        v.round().clamp(0.0, Self::ONE) as u8
    }
}

impl Sample for u16 {
    const ONE: f32 = 65535.0;
    fn value(self) -> f32 {
        f32::from(self)
    }
    fn of(v: f32) -> Self {
        v.round().clamp(0.0, Self::ONE) as u16
    }
}

impl Sample for f32 {
    const ONE: f32 = 1.0;
    fn value(self) -> f32 {
        self
    }
    fn of(v: f32) -> Self {
        v
    }
}

/// Four samples a pixel, the fourth an alpha the colors are multiplied
/// by (the only alpha Core Graphics draws into), made straight in
/// place: each color divided by its alpha, as a PNG's colors are stored
/// and as the picture path takes them before it drops the alpha. Where
/// the alpha is nothing the colors are too, and stay so: what was
/// under a pixel wholly transparent is not in the bitmap to recover.
pub(super) fn unpremultiply<T: Sample>(samples: &mut [T]) {
    for px in samples.as_chunks_mut::<4>().0 {
        let alpha = px[3].value();
        if alpha > 0.0 && alpha < T::ONE {
            for c in &mut px[..3] {
                *c = T::of(c.value() * T::ONE / alpha);
            }
        }
    }
}

/// The samples of a bitmap of four channels a pixel, `row` samples to a
/// row (at least four a pixel), taken in place to three a pixel and
/// rows end to end: the fourth channel (the one ImageIO's bitmap skips,
/// or an alpha the JPEG path drops too) goes. The buffer is the one it
/// was drawn into, so a 48 MP picture is never held twice.
pub(super) fn three_of_four<T: Copy>(
    mut samples: Vec<T>,
    width: usize,
    height: usize,
    row: usize,
) -> Option<Vec<T>> {
    let wanted = row.checked_mul(height)?;
    if row < width.checked_mul(4)? || samples.len() < wanted {
        return None;
    }
    // Every write lands at or before the read it comes from, so one
    // pass forward never overwrites a sample yet to be read.
    let mut to = 0;
    for y in 0..height {
        for x in 0..width {
            let from = y * row + x * 4;
            samples.copy_within(from..from + 3, to);
            to += 3;
        }
    }
    samples.truncate(to);
    samples.shrink_to_fit();
    Some(samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(entries: &[(&str, Value)]) -> Value {
        Value::Dict(
            entries
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    }

    fn n(v: f64) -> Value {
        Value::Number(v)
    }

    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }

    /// An iPhone's properties as ImageIO reports them, the keys it
    /// spells and the numbers as doubles.
    fn iphone() -> Value {
        dict(&[
            ("PixelWidth", n(4032.0)),
            ("PixelHeight", n(3024.0)),
            ("Orientation", n(6.0)),
            ("Depth", n(8.0)),
            ("ProfileName", t("Display P3")),
            (
                "{TIFF}",
                dict(&[
                    ("Make", t("Apple")),
                    ("Model", t("iPhone 15 Pro")),
                    ("Orientation", n(6.0)),
                    ("DateTime", t("2026:05:01 10:20:31")),
                    ("Software", t("17.4")),
                ]),
            ),
            (
                "{Exif}",
                dict(&[
                    ("ExposureTime", n(1.0 / 120.0)),
                    ("FNumber", n(1.78)),
                    ("ISOSpeedRatings", Value::List(vec![n(80.0)])),
                    ("DateTimeOriginal", t("2026:05:01 10:20:30")),
                    ("DateTimeDigitized", t("2026:05:01 10:20:30")),
                    ("OffsetTimeOriginal", t("+02:00")),
                    ("SubsecTimeOriginal", t("123")),
                    ("FocalLength", n(6.86)),
                    ("ExposureBiasValue", n(-0.3333333333333333)),
                    ("ShutterSpeedValue", n(6.906890595608519)),
                    ("Flash", n(16.0)),
                    ("LensMake", t("Apple")),
                    (
                        "LensModel",
                        t("iPhone 15 Pro back triple camera 6.86mm f/1.78"),
                    ),
                    (
                        "LensSpecification",
                        Value::List(vec![n(2.22), n(9.0), n(1.78), n(2.8)]),
                    ),
                ]),
            ),
            (
                "{GPS}",
                dict(&[
                    ("Latitude", n(37.33182)),
                    ("LatitudeRef", t("N")),
                    ("Longitude", n(122.03118)),
                    ("LongitudeRef", t("W")),
                    ("Altitude", n(12.5)),
                    ("AltitudeRef", n(0.0)),
                    ("TimeStamp", t("08:20:29.5")),
                    ("DateStamp", t("2026:05:01")),
                    ("HPositioningError", n(4.5)),
                ]),
            ),
        ])
    }

    /// The properties land where a JPEG's EXIF would: the camera, the
    /// exposure, the lens, the time, the place, and the orientation,
    /// and a probe and a shot read them as they read a JPEG's.
    #[test]
    fn an_iphone_s_properties_are_its_exif() {
        let tags = tags_of(&iphone());
        assert_eq!(
            (tags.make.as_str(), tags.model.as_str()),
            ("Apple", "iPhone 15 Pro")
        );
        assert_eq!(tags.orientation, Orientation::Rotate90);
        let exif = &tags.metadata.exif;
        assert_eq!(exif.orientation, Some(6));
        assert_eq!(exif.exposure_time, Some(Rational::new(1, 120)));
        assert_eq!(exif.fnumber, Some(Rational::new(89, 50)));
        assert_eq!(exif.focal_length, Some(Rational::new(343, 50)));
        assert_eq!(exif.exposure_bias, Some(SRational::new(-1, 3)));
        assert_eq!(exif.iso_speed_ratings, Some(80));
        assert_eq!(exif.flash, Some(16));
        assert_eq!(
            exif.date_time_original.as_deref(),
            Some("2026:05:01 10:20:30")
        );
        assert_eq!(exif.modify_date.as_deref(), Some("2026:05:01 10:20:31"));
        assert_eq!(exif.offset_time_original.as_deref(), Some("+02:00"));
        assert_eq!(exif.sub_sec_time_original.as_deref(), Some("123"));
        assert_eq!(
            exif.lens_spec,
            Some([
                Rational::new(111, 50),
                Rational::new(9, 1),
                Rational::new(89, 50),
                Rational::new(14, 5),
            ])
        );
        let gps = exif.gps.as_ref().unwrap();
        assert_eq!(gps.gps_latitude_ref.as_deref(), Some("N"));
        assert_eq!(gps.gps_longitude_ref.as_deref(), Some("W"));
        // 37.33182 degrees is 37 19' 54.552".
        assert_eq!(
            gps.gps_latitude,
            Some([
                Rational::new(37, 1),
                Rational::new(19, 1),
                Rational::new(6819, 125)
            ])
        );
        assert_eq!(gps.gps_altitude, Some(Rational::new(25, 2)));
        assert_eq!(gps.gps_altitude_ref, Some(0));
        assert_eq!(
            gps.gps_timestamp,
            Some([
                Rational::new(8, 1),
                Rational::new(20, 1),
                Rational::new(59, 2)
            ])
        );
        assert_eq!(gps.gps_date_stamp.as_deref(), Some("2026:05:01"));

        let probe = crate::decode::Probe::from_metadata(&tags.metadata);
        assert_eq!(probe.iso, Some(80));
        assert_eq!(probe.fnumber, Some(1.78));
        assert_eq!(probe.taken.as_deref(), Some("2026:05:01 10:20:30"));
        assert_eq!(probe.orientation, Orientation::Rotate90);
        let shot = crate::decode::rawler_backend::shot_of(&tags.metadata);
        assert_eq!(shot.lens_make.as_deref(), Some("Apple"));
        assert_eq!(shot.exposure_time, Some(1.0 / 120.0));
    }

    /// The size is the stored one, before the orientation turns it.
    #[test]
    fn the_stance_is_the_stored_size_and_the_tag() {
        assert_eq!(
            stance_of(&iphone()),
            (Orientation::Rotate90, Some((4032, 3024)))
        );
        // The `{TIFF}` tag stands in for a missing top-level one.
        let tiff_only = dict(&[("{TIFF}", dict(&[("Orientation", n(3.0))]))]);
        assert_eq!(stance_of(&tiff_only), (Orientation::Rotate180, None));
        // An unknown tag, a fraction, or a zero size is nothing.
        let odd = dict(&[
            ("Orientation", n(9.0)),
            ("PixelWidth", n(0.0)),
            ("PixelHeight", n(10.0)),
        ]);
        assert_eq!(stance_of(&odd), (Orientation::Normal, None));
        assert_eq!(
            stance_of(&dict(&[("Orientation", n(2.5))])).0,
            Orientation::Normal
        );
    }

    /// A file that says nothing has blank tags, as a JPEG without EXIF
    /// does, and no orientation tag of its own; a value of the wrong
    /// type is passed over, not misread.
    #[test]
    fn missing_and_mistyped_properties_are_passed_over() {
        let tags = tags_of(&dict(&[]));
        assert_eq!(tags.make, "");
        assert_eq!(tags.metadata.exif, Exif::default());
        let wrong = dict(&[(
            "{Exif}",
            dict(&[
                ("FNumber", t("f/2")),
                ("ISOSpeedRatings", n(100.0)),
                ("ExposureTime", n(-1.0)),
                ("LensModel", n(3.0)),
                ("Flash", n(70000.0)),
            ]),
        )]);
        assert_eq!(tags_of(&wrong).metadata.exif, Exif::default());
    }

    #[test]
    fn fractions_come_back_as_the_camera_wrote_them() {
        for (v, n, d) in [
            (0.004, 1, 250),
            (1.0 / 3.0, 1, 3),
            (1.78, 89, 50),
            (30.0, 30, 1),
            (0.0, 0, 1),
            (1.0 / 8000.0, 1, 8000),
        ] {
            assert_eq!(rational(v), Some(Rational::new(n, d)), "{v}");
        }
        assert_eq!(srational(-2.0 / 3.0), Some(SRational::new(-2, 3)));
        assert_eq!(rational(f64::NAN), None);
        assert_eq!(rational(-1.0), None);
        assert_eq!(rational(1e12), None);
        // An irrational is the nearest the terms allow.
        let pi = rational(std::f64::consts::PI).unwrap();
        assert!((f64::from(pi.n) / f64::from(pi.d) - std::f64::consts::PI).abs() < 1e-12);
    }

    #[test]
    fn degrees_and_times() {
        assert_eq!(
            degrees(0.5),
            Some([
                Rational::new(0, 1),
                Rational::new(30, 1),
                Rational::new(0, 1)
            ])
        );
        // A value a hair under a whole minute carries into the minute.
        assert_eq!(
            degrees(10.0 + 59.999_99 / 3600.0),
            Some([
                Rational::new(10, 1),
                Rational::new(1, 1),
                Rational::new(0, 1)
            ])
        );
        assert_eq!(degrees(f64::INFINITY), None);
        assert_eq!(degrees(-1.0), None);
        assert_eq!(
            time_of_day("23:59:07"),
            Some([
                Rational::new(23, 1),
                Rational::new(59, 1),
                Rational::new(7, 1)
            ])
        );
        assert_eq!(time_of_day("12:00"), None);
        assert_eq!(time_of_day("12:61:00"), None);
        assert_eq!(time_of_day("a:b:c"), None);
    }

    /// The head of a HEIC and of a HEIF still, a JPEG's, and an MP4's:
    /// only a HEIF brand goes to the system's decoder.
    #[test]
    fn a_heif_is_known_by_its_brands() {
        use super::super::is_heif;
        let ftyp = |major: &[u8; 4], compatible: &[&[u8; 4]]| {
            let size = 16 + 4 * compatible.len() as u32;
            let mut b = size.to_be_bytes().to_vec();
            b.extend(b"ftyp");
            b.extend(major);
            b.extend([0, 0, 0, 0]);
            for c in compatible {
                b.extend(*c);
            }
            b.extend(b"\0\0\0\x08meta");
            b
        };
        assert!(is_heif(&ftyp(b"heic", &[b"mif1", b"heic"])));
        assert!(is_heif(&ftyp(b"mif1", &[b"heic"])));
        assert!(is_heif(&ftyp(b"MiHE", &[b"miaf", b"MiHB", b"heic"])));
        assert!(!is_heif(&ftyp(b"isom", &[b"iso2", b"mp41"])));
        assert!(!is_heif(&ftyp(b"crx ", &[b"crx ", b"isom"])));
        assert!(!is_heif(&[0xFF, 0xD8, 0xFF, 0xE1]));
        assert!(!is_heif(b""));
        // A brand past the box's end is not the box's.
        let mut short = ftyp(b"isom", &[]);
        short.extend(b"heic");
        assert!(!is_heif(&short));

        // A size of 0 runs the box to the end: its compatible brands
        // are read.
        let mut to_end = 0u32.to_be_bytes().to_vec();
        to_end.extend(b"ftypisom\0\0\0\0mif1");
        assert!(is_heif(&to_end));
        // A size of 1 puts a 64-bit size first; the brands follow it.
        let mut large = 1u32.to_be_bytes().to_vec();
        large.extend(b"ftyp");
        large.extend(28u64.to_be_bytes());
        large.extend(b"heic\0\0\0\0mif1");
        assert!(is_heif(&large));
        let mut large_mp4 = 1u32.to_be_bytes().to_vec();
        large_mp4.extend(b"ftyp");
        large_mp4.extend(28u64.to_be_bytes());
        large_mp4.extend(b"isom\0\0\0\0mp41");
        assert!(!is_heif(&large_mp4));
        // An MP4 whose box says it is larger than the bytes at hand is
        // not read into the next box's bytes.
        let mut huge = 0xFFFF_FFFFu32.to_be_bytes().to_vec();
        huge.extend(b"ftypisom\0\0\0\0");
        huge.extend(b"\0\0\0\x0cheic\0\0\0\0");
        assert!(!is_heif(&huge));
        // Every cut of a good head is read without a panic, and none
        // short of the whole box says HEIF.
        let full = [&24u32.to_be_bytes()[..], b"ftypheic\0\0\0\0mif1heic"].concat();
        for n in 0..full.len() {
            assert!(!is_heif(&full[..n]), "{n}");
        }
        assert!(is_heif(&full));
    }

    /// Colors multiplied by their alpha come back straight, as a PNG
    /// keeps them, at each depth Core Graphics draws; an opaque pixel
    /// and a transparent one are left as they are.
    #[test]
    fn premultiplied_colors_come_back_straight() {
        let mut eight = [64u8, 32, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0];
        unpremultiply(&mut eight);
        assert_eq!(eight, [128, 64, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0]);
        // A straight color round trips through its premultiplied one to
        // within the rounding of the depth.
        for (color, alpha) in [(40000u16, 30000u16), (65535, 1000), (123, 65535)] {
            let pre = (f32::from(color) * f32::from(alpha) / 65535.0).round() as u16;
            let mut px = [pre, pre, pre, alpha];
            unpremultiply(&mut px);
            let off = (f32::from(px[0]) - f32::from(color)).abs();
            assert!(off <= 65535.0 / f32::from(alpha), "{color} {alpha}: {px:?}");
        }
        let mut float = [0.25f32, 0.5, 1.5, 0.5];
        unpremultiply(&mut float);
        assert_eq!(float, [0.5, 1.0, 3.0, 0.5]);
        // A buffer short of a whole pixel leaves the rest alone.
        let mut ragged = [1u8, 2, 3];
        unpremultiply(&mut ragged);
        assert_eq!(ragged, [1, 2, 3]);
    }

    /// Four samples a pixel, a padded row, to three a pixel end to end;
    /// the reference is the obvious copy into a new buffer.
    #[test]
    fn four_samples_a_pixel_become_three() {
        let (w, h, row) = (3usize, 2usize, 14usize);
        let samples: Vec<u16> = (0..(row * h) as u16).collect();
        let want: Vec<u16> = (0..h)
            .flat_map(|y| {
                (0..w).flat_map(move |x| (0..3).map(move |c| (y * row + x * 4 + c) as u16))
            })
            .collect();
        let got = three_of_four(samples, w, h, row).unwrap();
        assert_eq!(got, want);
        assert!(got.capacity() < row * h);
        let floats = three_of_four(vec![0.5f32, 0.25, 0.125, 1.0], 1, 1, 4).unwrap();
        assert_eq!(floats, [0.5, 0.25, 0.125]);
        // A row too short for its width, or a buffer short of its rows.
        assert_eq!(three_of_four(vec![0u8; 12], 2, 2, 7), None);
        assert_eq!(three_of_four(vec![0u8; 15], 2, 2, 8), None);
        assert_eq!(three_of_four(Vec::<u8>::new(), usize::MAX, 2, 8), None);
    }
}
