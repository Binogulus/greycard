//! GPS coordinate parsing, validation, and EXIF conversion.
//!
//! Coordinates are stored as signed decimal degrees scaled by `10^7`
//! (~1.1 cm resolution at the equator) so they implement `Eq` and `Hash`
//! cleanly without floating-point representation drift.

use ::rawler::exif::ExifGPS;
use ::rawler::formats::tiff::Rational;

/// Scale factor for fixed-point degree storage (`1e7` units per degree).
const SCALE: f64 = 10_000_000.0;

/// A validated geographic coordinate pair (latitude, longitude) in WGS84.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GpsCoord {
    lat_e7: i32,
    lon_e7: i32,
}

impl GpsCoord {
    /// Construct from decimal degrees, rejecting NaN/infinite values,
    /// out-of-range coordinates, and Null Island `(0, 0)`.
    pub fn from_degrees(lat: f64, lon: f64) -> Option<Self> {
        if !lat.is_finite() || !lon.is_finite() {
            return None;
        }
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return None;
        }
        if lat.abs() < 1e-4 && lon.abs() < 1e-4 {
            return None;
        }
        let lat_e7 = (lat * SCALE).round() as i32;
        let lon_e7 = (lon * SCALE).round() as i32;
        Some(Self { lat_e7, lon_e7 })
    }

    /// Latitude in decimal degrees (`-90.0..=90.0`).
    pub fn lat(self) -> f64 {
        f64::from(self.lat_e7) / SCALE
    }

    /// Longitude in decimal degrees (`-180.0..=180.0`).
    pub fn lon(self) -> f64 {
        f64::from(self.lon_e7) / SCALE
    }

    /// Latitude reference hemisphere (`"N"` or `"S"`).
    pub fn lat_ref(self) -> &'static str {
        if self.lat_e7 >= 0 { "N" } else { "S" }
    }

    /// Longitude reference hemisphere (`"E"` or `"W"`).
    pub fn lon_ref(self) -> &'static str {
        if self.lon_e7 >= 0 { "E" } else { "W" }
    }
}

/// User-level GPS override for export or non-destructive sidecars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpsOverride {
    /// Keep whatever GPS the source file carries.
    #[default]
    Keep,
    /// Replace (or add) GPS coordinates.
    Set(GpsCoord),
    /// Strip any GPS coordinates from the frame.
    Removed,
}

fn rational_to_f64(r: Rational) -> Option<f64> {
    if r.d == 0 {
        return None;
    }
    let v = f64::from(r.n) / f64::from(r.d);
    v.is_finite().then_some(v)
}

fn dms_rationals_to_deg(dms: [Rational; 3]) -> Option<f64> {
    let d = rational_to_f64(dms[0])?;
    let m = rational_to_f64(dms[1])?;
    let s = rational_to_f64(dms[2])?;
    Some(d + m / 60.0 + s / 3600.0)
}

/// Extract a validated coordinate from `rawler`'s parsed EXIF GPS block.
pub fn extract_exif_gps(gps: &ExifGPS) -> Option<GpsCoord> {
    let mut lat = dms_rationals_to_deg(gps.gps_latitude?)?;
    let mut lon = dms_rationals_to_deg(gps.gps_longitude?)?;

    if gps
        .gps_latitude_ref
        .as_deref()
        .is_some_and(|r| r.trim().to_ascii_uppercase().starts_with('S'))
    {
        lat = -lat.abs();
    }
    if gps
        .gps_longitude_ref
        .as_deref()
        .is_some_and(|r| r.trim().to_ascii_uppercase().starts_with('W'))
    {
        lon = -lon.abs();
    }

    GpsCoord::from_degrees(lat, lon)
}

/// Convert a signed decimal degree value into unsigned EXIF DMS rationals.
pub fn to_dms_rationals(val: f64) -> [Rational; 3] {
    let abs = val.abs();
    let deg = abs.floor();
    let min_full = (abs - deg) * 60.0;
    let min = min_full.floor();
    let sec = (min_full - min) * 60.0;
    let sec_scaled = (sec * 10_000.0).round() as u32;
    [
        Rational::new(deg as u32, 1),
        Rational::new(min as u32, 1),
        Rational::new(sec_scaled, 10_000),
    ]
}

/// Build an `ExifGPS` structure from a validated [`GpsCoord`].
pub fn to_exif_gps(coord: GpsCoord) -> ExifGPS {
    ExifGPS {
        gps_version_id: Some([2, 3, 0, 0]),
        gps_latitude_ref: Some(coord.lat_ref().to_string()),
        gps_latitude: Some(to_dms_rationals(coord.lat())),
        gps_longitude_ref: Some(coord.lon_ref().to_string()),
        gps_longitude: Some(to_dms_rationals(coord.lon())),
        ..ExifGPS::default()
    }
}

/// Format decimal degrees as a human-readable DMS string (e.g. `45 deg 27 min 51.12 sec`).
pub fn format_dms(val: f64) -> String {
    let abs = val.abs();
    let deg = abs.floor() as u32;
    let min_full = (abs - f64::from(deg)) * 60.0;
    let min = min_full.floor() as u32;
    let sec = (min_full - f64::from(min)) * 60.0;
    format!("{deg} deg {min} min {sec:.2} sec")
}

/// Parse a GPS coordinate string in DMS (`45 deg 27 min 51.12 sec` or `45° 27' 51.12"`),
/// comma-separated (`45,27,51.12` or `45,27.852`), fraction (`45/1, 27/1, 5112/100`),
/// or plain decimal format.
pub fn parse_gps_coord(coord: &str) -> Option<f64> {
    let trimmed = coord.trim();
    if trimmed.is_empty() {
        return None;
    }

    let parse_frac = |s: &str| -> Option<f64> {
        let s = s.trim();
        if let Some((n, d)) = s.split_once('/') {
            let num: f64 = n.trim().parse().ok()?;
            let den: f64 = d.trim().parse().ok()?;
            (den != 0.0 && num.is_finite() && den.is_finite()).then_some(num / den)
        } else {
            let v: f64 = s.parse().ok()?;
            v.is_finite().then_some(v)
        }
    };

    // Comma-separated (XMP / EXIF style: "45,27.852" or "45,27,51.12")
    let comma_parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
    if comma_parts.len() == 3
        && let (Some(d), Some(m), Some(s)) = (
            parse_frac(comma_parts[0]),
            parse_frac(comma_parts[1]),
            parse_frac(comma_parts[2]),
        )
    {
        return Some(d + m / 60.0 + s / 3600.0);
    }
    if comma_parts.len() == 2
        && let (Some(d), Some(m)) = (parse_frac(comma_parts[0]), parse_frac(comma_parts[1]))
    {
        return Some(d + m / 60.0);
    }

    // DMS text ("45 deg 27 min 51.12 sec" or "45° 27' 51.12\"")
    let nums: Vec<f64> = trimmed
        .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .filter(|tok| !tok.is_empty())
        .filter_map(|tok| tok.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .collect();
    if nums.len() == 3 && (trimmed.contains("deg") || trimmed.contains('°')) {
        let sign = if nums[0] < 0.0 { -1.0 } else { 1.0 };
        return Some(sign * (nums[0].abs() + nums[1] / 60.0 + nums[2] / 3600.0));
    }
    if nums.len() == 2 && (trimmed.contains("deg") || trimmed.contains('°')) {
        let sign = if nums[0] < 0.0 { -1.0 } else { 1.0 };
        return Some(sign * (nums[0].abs() + nums[1] / 60.0));
    }

    // Plain decimal
    parse_frac(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_island_and_out_of_range_rejected() {
        assert!(GpsCoord::from_degrees(0.0, 0.0).is_none());
        assert!(GpsCoord::from_degrees(0.00001, -0.00001).is_none());
        assert!(GpsCoord::from_degrees(91.0, 10.0).is_none());
        assert!(GpsCoord::from_degrees(45.0, -181.0).is_none());
        assert!(GpsCoord::from_degrees(f64::NAN, 10.0).is_none());
    }

    #[test]
    fn exif_gps_roundtrip() {
        let orig = GpsCoord::from_degrees(45.464211, 9.191383).unwrap();
        let exif = to_exif_gps(orig);
        let parsed = extract_exif_gps(&exif).unwrap();
        assert!((parsed.lat() - orig.lat()).abs() < 1e-5);
        assert!((parsed.lon() - orig.lon()).abs() < 1e-5);

        let south_west = GpsCoord::from_degrees(-33.8688, -70.6693).unwrap();
        let exif_sw = to_exif_gps(south_west);
        let parsed_sw = extract_exif_gps(&exif_sw).unwrap();
        assert!((parsed_sw.lat() - south_west.lat()).abs() < 1e-5);
        assert!((parsed_sw.lon() - south_west.lon()).abs() < 1e-5);
    }

    #[test]
    fn parses_dms_comma_and_decimal() {
        let dms = parse_gps_coord("45 deg 27 min 51.16 sec").unwrap();
        assert!((dms - 45.464211).abs() < 1e-4);

        let sym = parse_gps_coord("45° 27' 51.16\"").unwrap();
        assert!((sym - 45.464211).abs() < 1e-4);

        let comma = parse_gps_coord("45, 27, 51.16").unwrap();
        assert!((comma - 45.464211).abs() < 1e-4);

        let frac = parse_gps_coord("45/1, 27/1, 5116/100").unwrap();
        assert!((frac - 45.464211).abs() < 1e-4);

        let dec = parse_gps_coord("-12.3456").unwrap();
        assert!((dec - -12.3456).abs() < 1e-6);
    }
}
