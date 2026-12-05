// SPDX-License-Identifier: GPL-3.0-or-later
//! A small DNG that carries its own render, as a phone's does
//! (`RawFrame::own_render`): a 12 by 10 mosaic written through rawler's
//! writer, with a `ProfileToneCurve` on IFD 0 and a 2 by 2 gain table
//! map, gains 1 to 2 by brightness, where the file says.

use ::rawler::cfa::{CFA, PlaneColor};
use ::rawler::decoders::Camera;
use ::rawler::dng::writer::DngWriter;
use ::rawler::dng::{
    CompressionParams, CropMode, DNG_VERSION_V1_4, DngCompression, DngPhotometricConversion,
};
use ::rawler::formats::tiff::Value;
use ::rawler::pixarray::PixU16;
use ::rawler::rawimage::{
    BlackLevel, CFAConfig, RawImage, RawPhotometricInterpretation, WhiteLevel,
};
use ::rawler::tags::DngTag;

use crate::gain_table::{GainTableMap, map_bytes};

/// Where the map is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapAt {
    /// `ProfileGainTableMap` on the raw image's SubIFD, an iPhone's way.
    RawImage,
    /// `ProfileGainTableMap2` on IFD 0, the camera profile's.
    Profile,
}

/// The map the file carries.
pub fn map() -> GainTableMap {
    GainTableMap {
        points_v: 2,
        points_h: 2,
        points_n: 2,
        spacing_v: 1.0,
        spacing_h: 1.0,
        origin_v: 0.0,
        origin_h: 0.0,
        weights: [0.0, 0.0, 0.0, 0.0, 1.0],
        gamma: 1.0,
        gains: vec![1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0],
    }
}

/// The DNG's bytes, its map kept at `at`.
pub fn own_render_dng(at: MapAt) -> Vec<u8> {
    let (w, h) = (12usize, 10usize);
    let data: Vec<u16> = (0..w * h).map(|i| 600 + (i as u16 * 37) % 900).collect();
    let cfa = CFA::new("RGGB");
    let mut camera = Camera::new();
    camera.make = "Test".into();
    camera.model = "Phone".into();
    camera.clean_make = camera.make.clone();
    camera.clean_model = camera.model.clone();
    camera.cfa = cfa.clone();
    let raw = RawImage::new(
        camera,
        PixU16::new_with(data, w, h),
        1,
        [1.0, 1.0, 1.0, f32::NAN],
        RawPhotometricInterpretation::Cfa(CFAConfig::new(&cfa, &PlaneColor::default())),
        Some(BlackLevel::new(&[100u16], 1, 1, 1)),
        Some(WhiteLevel::new(vec![4000])),
        false,
    );
    let mut file = std::io::Cursor::new(Vec::new());
    let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).expect("a writer");
    let mut main = match at {
        MapAt::RawImage => dng.subframe(0),
        MapAt::Profile => dng.subframe_on_root(0),
    };
    main.raw_image(
        &raw,
        CropMode::ActiveArea,
        DngCompression::Uncompressed,
        DngPhotometricConversion::Original,
        &CompressionParams::default(),
    )
    .expect("the raw image written");
    if at == MapAt::RawImage {
        main.ifd_mut().add_tag(
            DngTag::ProfileGainTableMap,
            Value::Undefined(map_bytes(&map(), false)),
        );
    }
    main.finalize().expect("the raw image's IFD");
    dng.load_base_tags(&raw).expect("the base tags");
    let root = dng.root_ifd_mut();
    root.add_tag(
        DngTag::ProfileToneCurve,
        Value::Float(vec![0.0, 0.0, 0.3, 0.55, 1.0, 1.0]),
    );
    if at == MapAt::Profile {
        // The second tag: the first's fields, then f32 gains (type 3),
        // a gamma of 1, and a range the f32 gains ignore.
        let map = map();
        let mut bytes = map_bytes(
            &GainTableMap {
                gains: Vec::new(),
                ..map.clone()
            },
            false,
        );
        bytes.extend(3u32.to_le_bytes());
        for v in [1.0f32, 1.0, 1.0] {
            bytes.extend(v.to_le_bytes());
        }
        for g in &map.gains {
            bytes.extend(g.to_le_bytes());
        }
        root.add_tag(DngTag::ProfileGainTableMap2, Value::Undefined(bytes));
    }
    dng.close().expect("the DNG closed");
    file.into_inner()
}
