// SPDX-License-Identifier: GPL-3.0-or-later
//! A DNG's `ProfileGainTableMap`, either tag in either byte order, read
//! and, where it reads, applied to a small picture placed in its image
//! by the first four bytes. Never a panic, a map that reads holds no
//! more entries than the cap, and a picture that starts finite stays
//! finite. The tone curve's negative exposure ramp on a curve from the
//! same bytes, too.
#![no_main]

use std::sync::Arc;

use greycard_core::develop::gain_map::MapPlacement;
use greycard_core::develop::gain_table::{PlacedGainTable, apply};
use greycard_core::gain_table::{GainTableMap, MAX_ENTRIES};
use greycard_core::image::WorkingImage;
use greycard_core::tone_curve::ToneCurve;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((head, tag)) = data.split_first_chunk::<4>() else {
        return;
    };
    for (big, second) in [(false, false), (true, false), (false, true), (true, true)] {
        let Ok(map) = GainTableMap::parse(tag, big, second) else {
            continue;
        };
        let entries = u64::from(map.points_v) * u64::from(map.points_h) * u64::from(map.points_n);
        assert!(entries <= MAX_ENTRIES);
        let mut image = WorkingImage::new(5, 4);
        for (i, v) in image.data.iter_mut().enumerate() {
            *v = (i % 13) as f32 / 6.0 - 0.2;
        }
        let at = PlacedGainTable {
            map: Arc::new(map),
            area: MapPlacement {
                x: usize::from(head[0] % 8),
                y: usize::from(head[1] % 8),
                image_width: usize::from(head[2] % 32),
                image_height: usize::from(head[3] % 32),
            },
            bin: usize::from(head[0] >> 6) + 1,
        };
        apply(&mut image, &at, f32::from(head[1] as i8) / 16.0);
        assert!(image.data.iter().all(|v| v.is_finite()), "{:?}", image.data);
    }
    let points: Vec<[f32; 2]> = tag
        .as_chunks::<8>()
        .0
        .iter()
        .map(|c| {
            let f = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            [f(&c[..4]), f(&c[4..])]
        })
        .collect();
    if let Some(curve) = ToneCurve::new(&points) {
        let ramped = curve.after_negative_exposure(f32::from(head[2] as i8) / 16.0);
        assert!(ramped.table().iter().all(|v| (0.0..=1.0).contains(v)));
    }
});
