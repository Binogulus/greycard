//! A DNG's `ProfileGainTableMap` (1.6, on the raw image's IFD) and
//! `ProfileGainTableMap2` (1.7, on a camera profile's): a phone's local
//! tone mapping, as a grid of gain tables over the picture. Each point
//! of the grid holds a table of gains; a pixel's gain is read from the
//! table by a weighted sum of its color, and between the grid's points
//! and the table's entries by linear interpolation.
//!
//! The tag's layout and the lookup ([`GainTableMap::gain`]) are ported
//! from rawler (dnglab, <https://github.com/dnglab/dnglab>), LGPL-2.1,
//! copyright 2026 Daniel Vogelbacher: `decode_gain_table_map_version`
//! in `rawler/src/dng/camera_profile_tags.rs` and `GainTable::gain` in
//! `rawler/src/dng/profile_render/gain_table_map.rs`. The arithmetic
//! is his, in the same order and in the same precision, so a map reads
//! here as it reads there. The checks, the limits, and the errors are
//! ours. The DNG specification's text for the tag is not on hand;
//! rawler's reading is the reference we have.
//!
//! This product includes DNG technology under license by Adobe.
//!
//! The tag's bytes are in the file's byte order, as the rest of its
//! directory is (a Pixel's DNG is little-endian, an iPhone's
//! big-endian, and each map reads only in its file's order). The first
//! tag's layout, every field in that order:
//!
//! ```text
//! u32 MapPointsV, u32 MapPointsH
//! f64 MapSpacingV, f64 MapSpacingH    (relative to the image's size)
//! f64 MapOriginV, f64 MapOriginH      (relative to the image's size)
//! u32 MapPointsN                      (the table's entries)
//! f32 MapInputWeights[5]              (red, green, blue, min, max)
//! f32 gains[V * H * N]                (row by row, each point's table)
//! ```
//!
//! The second adds, after the weights, a u32 data type (0 u8, 1 u16,
//! 2 half float, 3 f32), an f32 gamma on the weight, and the f32 gain
//! range the integer types are scaled to; its gains are of that type.

/// The most entries a map is read with, every point's table counted: a
/// Pixel 9's is 48 x 64 x 257, about 790 thousand, and an iPhone's
/// 12 x 16 x 257. A map past this (64 MB of gains) is a damaged one.
pub const MAX_ENTRIES: u64 = 1 << 24;

/// The largest gain a map is read with, ten stops. A phone's map lifts
/// or holds a part of the picture by a stop or two (the iPhones' at hand
/// span -1.4 to +2.1 stops, 5th to 95th percentile), so a gain past
/// ten stops is a damaged map; and under it a gain times any value the
/// working picture holds stays a number, where a gain near `f32::MAX`
/// would make infinities.
pub const MAX_GAIN: f32 = 1024.0;

/// A `ProfileGainTableMap`, read and checked: every number finite, the
/// spacings and the gamma over zero, the gains from zero to
/// [`MAX_GAIN`], and as many of them as the grid and the tables ask.
#[derive(Debug, Clone, PartialEq)]
pub struct GainTableMap {
    /// The grid's points down and across, and each table's entries.
    pub points_v: u32,
    pub points_h: u32,
    pub points_n: u32,
    /// The distance between points, and the first point's position,
    /// relative to the image the map is over: 0 at its top or left
    /// edge, 1 at its bottom or right.
    pub spacing_v: f64,
    pub spacing_h: f64,
    pub origin_v: f64,
    pub origin_h: f64,
    /// The weights of red, green, blue, the smallest channel, and the
    /// largest, whose sum indexes a table.
    pub weights: [f32; 5],
    /// The power the weight is raised to before it indexes a table: 1
    /// for the first tag, which has none.
    pub gamma: f32,
    /// The gains, row by row of the grid, each point's table together.
    pub gains: Vec<f32>,
}

impl GainTableMap {
    /// A map from a `ProfileGainTableMap`'s bytes (`version2` false) or
    /// a `ProfileGainTableMap2`'s, in the byte order `big_endian` says.
    pub fn parse(data: &[u8], big_endian: bool, version2: bool) -> Result<GainTableMap, String> {
        let mut r = Reader {
            bytes: data,
            at: 0,
            big_endian,
        };
        let short = || "the map ends early".to_string();
        let points_v = r.u32().ok_or_else(short)?;
        let points_h = r.u32().ok_or_else(short)?;
        let spacing_v = r.f64().ok_or_else(short)?;
        let spacing_h = r.f64().ok_or_else(short)?;
        let origin_v = r.f64().ok_or_else(short)?;
        let origin_h = r.f64().ok_or_else(short)?;
        let points_n = r.u32().ok_or_else(short)?;
        let mut weights = [0.0f32; 5];
        for w in &mut weights {
            *w = r.f32().ok_or_else(short)?;
        }
        let (data_type, gamma, gain_min, gain_max) = if version2 {
            (
                r.u32().ok_or_else(short)?,
                r.f32().ok_or_else(short)?,
                r.f32().ok_or_else(short)?,
                r.f32().ok_or_else(short)?,
            )
        } else {
            (3, 1.0, 1.0, 1.0)
        };
        if points_v == 0 || points_h == 0 || points_n == 0 {
            return Err(format!("no points: {points_v} by {points_h} by {points_n}"));
        }
        // Checked in 64 bits: three u32s can pass even those.
        let count = u64::from(points_v)
            .checked_mul(u64::from(points_h))
            .and_then(|c| c.checked_mul(u64::from(points_n)))
            .unwrap_or(u64::MAX);
        if count > MAX_ENTRIES {
            return Err(format!(
                "{points_v} by {points_h} by {points_n} points, past the {MAX_ENTRIES} read"
            ));
        }
        let count = count as usize;
        let finite = [spacing_v, spacing_h, origin_v, origin_h]
            .iter()
            .all(|v| v.is_finite())
            && weights.iter().all(|w| w.is_finite())
            && [gamma, gain_min, gain_max].iter().all(|v| v.is_finite());
        if !finite {
            return Err("a spacing, an origin, a weight, or the gamma is not a number".into());
        }
        if spacing_v <= 0.0 || spacing_h <= 0.0 || gamma <= 0.0 {
            return Err(format!(
                "spacing {spacing_v} by {spacing_h}, gamma {gamma}: each must be over zero"
            ));
        }
        let size = match data_type {
            0 => 1,
            1 | 2 => 2,
            3 => 4,
            t => return Err(format!("data type {t}")),
        };
        if r.remaining() < count * size {
            return Err(format!(
                "{count} gains want {} bytes, {} are there",
                count * size,
                r.remaining()
            ));
        }
        let scale = |v: f32, max: f32| gain_min + v / max * (gain_max - gain_min);
        let mut gains = Vec::with_capacity(count);
        for _ in 0..count {
            let g = match data_type {
                0 => scale(f32::from(r.u8().ok_or_else(short)?), 255.0),
                1 => scale(f32::from(r.u16().ok_or_else(short)?), 65535.0),
                2 => half(r.u16().ok_or_else(short)?),
                _ => r.f32().ok_or_else(short)?,
            };
            if !(0.0..=MAX_GAIN).contains(&g) {
                return Err(format!("a gain of {g}"));
            }
            gains.push(g);
        }
        Ok(GainTableMap {
            points_v,
            points_h,
            points_n,
            spacing_v,
            spacing_h,
            origin_v,
            origin_h,
            weights,
            gamma,
            gains,
        })
    }

    /// The gain for linear ProPhoto `rgb`, exposed as the map reads it,
    /// at the relative position `u` across and `v` down the image the
    /// map is over (a pixel's middle: `(x + 0.5) / width`). rawler's
    /// `GainTable::gain`: the weight held to 0..1 (a weight that is no
    /// number reads as 0) and raised to the gamma, the table read at the
    /// weight times its entries, linearly between entries; the grid's
    /// position held to the grid, bilinearly between its points.
    pub fn gain(&self, rgb: [f32; 3], u: f32, v: f32) -> f32 {
        let (points_v, points_h, points_n) = (
            self.points_v as usize,
            self.points_h as usize,
            self.points_n as usize,
        );
        let x =
            ((u - self.origin_h as f32) / self.spacing_h as f32).clamp(0.0, (points_h - 1) as f32);
        let y =
            ((v - self.origin_v as f32) / self.spacing_v as f32).clamp(0.0, (points_v - 1) as f32);
        // A position that is no number reads as the first point.
        let (x, y) = (
            if x.is_nan() { 0.0 } else { x },
            if y.is_nan() { 0.0 } else { y },
        );
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(points_h - 1), (y0 + 1).min(points_v - 1));
        let (xf, yf) = (x - x0 as f32, y - y0 as f32);

        let [r, g, b] = rgb;
        let w = self.weights;
        let weight =
            w[0] * r + w[1] * g + w[2] * b + w[3] * r.min(g).min(b) + w[4] * r.max(g).max(b);
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let weight = if self.gamma != 1.0 {
            weight.powf(self.gamma)
        } else {
            weight
        };
        let scaled = weight * points_n as f32;
        let w0 = (scaled as usize).min(points_n - 1);
        let w1 = (w0 + 1).min(points_n - 1);
        let wf = scaled - w0 as f32;

        let entry = |y: usize, x: usize| {
            let at = (y * points_h + x) * points_n;
            lerp(self.gains[at + w0], self.gains[at + w1], wf)
        };
        lerp(
            lerp(entry(y0, x0), entry(y0, x1), xf),
            lerp(entry(y1, x0), entry(y1, x1), xf),
            yf,
        )
    }

    /// Whether every gain is one: a map that changes nothing.
    pub fn is_identity(&self) -> bool {
        self.gains.iter().all(|&g| g == 1.0)
    }
}

fn lerp(a: f32, b: f32, fract: f32) -> f32 {
    a + (b - a) * fract
}

/// An IEEE 754 half float's bits as an f32.
fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f32::from(bits & 0x3ff);
    sign * match exponent {
        0 => fraction * 2f32.powi(-24),
        31 if fraction == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + fraction / 1024.0) * 2f32.powi(e - 15),
    }
}

/// Reads off a slice in one byte order, `None` past its end.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    big_endian: bool,
}

impl<'a> Reader<'a> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let end = self.at.checked_add(N)?;
        let out: [u8; N] = self.bytes.get(self.at..end)?.try_into().ok()?;
        self.at = end;
        Some(out)
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.at)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take::<1>()?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        let b = self.take()?;
        Some(if self.big_endian {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    }

    fn u32(&mut self) -> Option<u32> {
        let b = self.take()?;
        Some(if self.big_endian {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    }

    fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }

    fn f64(&mut self) -> Option<f64> {
        let b = self.take()?;
        Some(if self.big_endian {
            f64::from_be_bytes(b)
        } else {
            f64::from_le_bytes(b)
        })
    }
}

/// A map's bytes from its parts, as a file lays out the first tag, in
/// the order `big_endian` says: for the tests here and the develop's.
#[doc(hidden)]
pub fn map_bytes(map: &GainTableMap, big_endian: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let u32b = |v: u32| {
        if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let f64b = |v: f64| {
        if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    out.extend(u32b(map.points_v));
    out.extend(u32b(map.points_h));
    for v in [map.spacing_v, map.spacing_h, map.origin_v, map.origin_h] {
        out.extend(f64b(v));
    }
    out.extend(u32b(map.points_n));
    for w in map.weights {
        out.extend(u32b(w.to_bits()));
    }
    for g in &map.gains {
        out.extend(u32b(g.to_bits()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// rawler's test map: a grid of `points` whose spacing puts the
    /// first point at 0 and the last at 1, the weight the largest
    /// channel.
    fn map(points: [u32; 3], gains: Vec<f32>) -> GainTableMap {
        GainTableMap {
            points_v: points[0],
            points_h: points[1],
            points_n: points[2],
            spacing_v: 1.0 / f64::from(points[0].max(2) - 1),
            spacing_h: 1.0 / f64::from(points[1].max(2) - 1),
            origin_v: 0.0,
            origin_h: 0.0,
            weights: [0.0, 0.0, 0.0, 0.0, 1.0],
            gamma: 1.0,
            gains,
        }
    }

    /// rawler's `gain_along_table`: the table is read at the weight
    /// times its entries, and the weight is held to 0..1.
    #[test]
    fn the_table_is_read_at_the_weight_times_its_entries() {
        let t = map([1, 1, 2], vec![2.0, 1.0]);
        assert_eq!(t.gain([0.0; 3], 0.5, 0.5), 2.0);
        assert_eq!(t.gain([0.25, 0.1, 0.0], 0.5, 0.5), 1.5);
        assert_eq!(t.gain([0.6, 0.1, 0.0], 0.5, 0.5), 1.0);
        assert_eq!(t.gain([4.0, 0.0, 0.0], 0.5, 0.5), 1.0);
        assert_eq!(t.gain([f32::NAN, 0.0, 0.0], 0.5, 0.5), 2.0);
    }

    /// rawler's `gain_across_image`: bilinear between the grid's
    /// points, at the points themselves their own gains, and past the
    /// grid its nearest edge.
    #[test]
    fn the_grid_is_read_bilinearly_and_held_at_its_edges() {
        let t = map([2, 2, 1], vec![1.0, 2.0, 3.0, 4.0]);
        assert_eq!(t.gain([0.5; 3], 0.0, 0.0), 1.0);
        assert_eq!(t.gain([0.5; 3], 1.0, 0.0), 2.0);
        assert_eq!(t.gain([0.5; 3], 0.0, 1.0), 3.0);
        assert_eq!(t.gain([0.5; 3], 1.0, 1.0), 4.0);
        assert_eq!(t.gain([0.5; 3], 0.5, 0.5), 2.5);
        assert_eq!(t.gain([0.5; 3], 0.5, 0.0), 1.5);
        assert_eq!(t.gain([0.5; 3], 2.0, 2.0), 4.0);
        assert_eq!(t.gain([0.5; 3], -1.0, 1.0), 3.0);
        assert_eq!(t.gain([0.5; 3], f32::NAN, f32::NAN), 1.0);
    }

    /// An origin and a spacing inside the image, as a phone writes
    /// them: the points sit where they say, and the margin outside the
    /// grid holds the edge's gain.
    #[test]
    fn an_inset_grid_sits_where_its_origin_says() {
        let mut t = map([1, 3, 1], vec![1.0, 2.0, 4.0]);
        t.origin_h = 0.2;
        t.spacing_h = 0.3;
        for (u, want) in [
            (0.0, 1.0),
            (0.2, 1.0),
            (0.35, 1.5),
            (0.5, 2.0),
            (0.8, 4.0),
            (1.0, 4.0),
        ] {
            assert!((t.gain([0.3; 3], u, 0.5) - want).abs() < 1e-6, "{u}");
        }
    }

    /// rawler's `gamma_of_weight`.
    #[test]
    fn the_weight_is_raised_to_the_gamma() {
        let mut t = map([1, 1, 2], vec![2.0, 1.0]);
        t.gamma = 2.0;
        assert_eq!(t.gain([0.5, 0.0, 0.0], 0.5, 0.5), 1.5);
    }

    /// Each weight reads its own term: red, green, blue, the smallest,
    /// the largest.
    #[test]
    fn each_weight_reads_its_own_term() {
        let rgb = [0.1f32, 0.2, 0.05];
        let terms = [0.1f32, 0.2, 0.05, 0.05, 0.2];
        for k in 0..5 {
            let mut t = map([1, 1, 2], vec![0.0, 1.0]);
            t.weights = [0.0; 5];
            t.weights[k] = 1.0;
            // Gains 0 and 1 over two entries: the gain is twice the
            // weight, up to one.
            assert!((t.gain(rgb, 0.5, 0.5) - 2.0 * terms[k]).abs() < 1e-6, "{k}");
        }
    }

    /// The bytes as a file lays them out read back as the map, in
    /// either byte order, and in the other order they do not read.
    #[test]
    fn a_map_reads_back_in_its_files_order() {
        let mut m = map([2, 3, 4], (0..24).map(|i| i as f32 / 8.0).collect());
        m.origin_v = 0.1;
        m.weights = [0.1, 0.2, 0.3, 0.0, 0.4];
        for big in [true, false] {
            let bytes = map_bytes(&m, big);
            assert_eq!(GainTableMap::parse(&bytes, big, false).unwrap(), m);
            assert!(GainTableMap::parse(&bytes, !big, false).is_err());
        }
    }

    /// The second tag's types: bytes and shorts scaled to the gain
    /// range, half floats as they are, and the gamma read.
    #[test]
    fn the_second_tags_types_read_to_gains() {
        let head = |data_type: u32| {
            let m = map([1, 1, 2], vec![]);
            let mut b = map_bytes(&m, true);
            b.extend(data_type.to_be_bytes());
            b.extend(2.0f32.to_be_bytes());
            b.extend(0.5f32.to_be_bytes());
            b.extend(2.5f32.to_be_bytes());
            b
        };
        let mut u8s = head(0);
        u8s.extend([0, 255]);
        let read = GainTableMap::parse(&u8s, true, true).unwrap();
        assert_eq!((read.gains.clone(), read.gamma), (vec![0.5, 2.5], 2.0));
        let mut u16s = head(1);
        u16s.extend(0u16.to_be_bytes());
        u16s.extend(65535u16.to_be_bytes());
        assert_eq!(
            GainTableMap::parse(&u16s, true, true).unwrap().gains,
            vec![0.5, 2.5]
        );
        // 1.0 and 0.5 as half floats.
        let mut halves = head(2);
        halves.extend(0x3c00u16.to_be_bytes());
        halves.extend(0x3800u16.to_be_bytes());
        assert_eq!(
            GainTableMap::parse(&halves, true, true).unwrap().gains,
            vec![1.0, 0.5]
        );
        assert!(GainTableMap::parse(&head(4), true, true).is_err());
        // The largest half float, 65504, is past the bound.
        let mut big = head(2);
        big.extend(0x3c00u16.to_be_bytes());
        big.extend(0x7bffu16.to_be_bytes());
        assert!(GainTableMap::parse(&big, true, true).is_err());
    }

    /// What a damaged map says is refused: no points, a product past the
    /// limit (and one that would wrap a u32), too few gains, a spacing
    /// at zero, a gain that is no number, under zero, or past
    /// [`MAX_GAIN`]. A gain at the bound reads.
    #[test]
    fn a_damaged_map_is_refused() {
        let good = map([2, 2, 2], vec![1.0; 8]);
        let refused = |m: &GainTableMap| GainTableMap::parse(&map_bytes(m, true), true, false);
        assert!(refused(&good).is_ok());
        let mut bound = good.clone();
        bound.gains[3] = MAX_GAIN;
        assert!(refused(&bound).is_ok());
        for bad in [
            GainTableMap {
                points_n: 0,
                gains: vec![],
                ..good.clone()
            },
            GainTableMap {
                points_v: 65536,
                points_h: 65536,
                points_n: 1,
                ..good.clone()
            },
            GainTableMap {
                points_v: 0x10001,
                points_h: 0x10000,
                points_n: 0x100,
                ..good.clone()
            },
            GainTableMap {
                points_v: u32::MAX,
                points_h: u32::MAX,
                points_n: u32::MAX,
                ..good.clone()
            },
            GainTableMap {
                gains: vec![1.0; 7],
                ..good.clone()
            },
            GainTableMap {
                spacing_h: 0.0,
                ..good.clone()
            },
            GainTableMap {
                origin_v: f64::NAN,
                ..good.clone()
            },
            GainTableMap {
                gains: vec![1.0, 1.0, f32::NAN, 1.0, 1.0, 1.0, 1.0, 1.0],
                ..good.clone()
            },
            GainTableMap {
                gains: vec![1.0, 1.0, -0.5, 1.0, 1.0, 1.0, 1.0, 1.0],
                ..good.clone()
            },
            GainTableMap {
                gains: vec![1.0, 1.0, MAX_GAIN * 2.0, 1.0, 1.0, 1.0, 1.0, 1.0],
                ..good.clone()
            },
            GainTableMap {
                gains: vec![1.0, 1.0, f32::MAX, 1.0, 1.0, 1.0, 1.0, 1.0],
                ..good.clone()
            },
        ] {
            assert!(refused(&bad).is_err(), "{bad:?}");
        }
        assert!(GainTableMap::parse(&[0; 10], true, false).is_err());
    }
}
