//! A crop let past the picture's edge (`Geometry::past_edge`): what of
//! the frame the picture does not cover is written exactly black in
//! every format, the picture beside it is not darkened by it, a pixel
//! the edge runs through keeps its share of the picture, an edit
//! held on the picture renders as it did, and the border's Match takes
//! its mean from the picture alone.

use super::*;
use greycard_edit::geometry::{Crop, Geometry};

/// A flat mid grey, `w` by `h`.
fn flat(w: usize, h: usize) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    image.data.fill(0.18);
    image
}

/// An edit turned ten degrees whose crop is the whole plane: its
/// corners past the turned picture's edge.
fn past(past_edge: bool) -> greycard_edit::Edit {
    greycard_edit::Edit {
        geometry: Geometry {
            angle: 10.0,
            crop: Some(Crop::of([0.0, 0.0, 1.0, 1.0])),
            past_edge,
            ..Geometry::default()
        },
        ..greycard_edit::Edit::default()
    }
}

/// `image` framed by `edit`'s geometry and rendered, as the export
/// does it.
fn rendered(image: &WorkingImage, edit: &greycard_edit::Edit, settings: &Settings) -> Rendered {
    let framed = crate::geometry::apply(image, &edit.geometry).unwrap();
    render_framed(
        &framed,
        framed.width as f32,
        framed.width as f32,
        edit,
        &greycard_edit::NoStores,
        (image.width as u32, image.height as u32),
        settings,
        &Default::default(),
        1.0,
        None,
        finish::Source::SCENE,
        None,
        None,
    )
}

/// Whether the center of frame pixel `x, y` of `edit` on a `w` by `h`
/// source is on the source: the reference the export's rows are held
/// to.
fn on_picture(edit: &greycard_edit::Edit, (w, h): (f32, f32), x: usize, y: usize) -> bool {
    let g = &edit.geometry;
    let f = g.frame(w, h, None);
    let s = g.to_source(
        (f.origin.0 + x as f32 + 0.5, f.origin.1 + y as f32 + 0.5),
        w,
        h,
    );
    s.0 >= 0.0 && s.1 >= 0.0 && s.0 < w && s.1 < h
}

fn settings(format: Format, space: Space) -> Settings {
    Settings {
        format,
        space: space.into(),
        quality: 100,
        ..Settings::default()
    }
}

/// How much of pixel `x, y` of `edit`'s frame, written `scale` frame
/// pixels a pixel, the picture covers: the reference the export's edge
/// is held to.
fn share(edit: &greycard_edit::Edit, (w, h): (f32, f32), scale: f32, x: usize, y: usize) -> f32 {
    let g = &edit.geometry;
    let f = g.frame(w, h, None);
    let at = (
        f.origin.0 + (x as f32 + 0.5) * scale,
        f.origin.1 + (y as f32 + 0.5) * scale,
    );
    crate::geometry::covered(g, (w, h), at, scale)
}

/// Every pixel the picture misses whole is exactly zero, in a dithered
/// PNG, a 16-bit TIFF, and a grey export; every one it covers whole is
/// the picture's grey; and one the edge runs through keeps its share of
/// that grey, so the edge is smooth along its length. The rows of the
/// pixels whose centers are on the picture are named.
#[test]
fn empty_pixels_are_exact_zeros_in_every_format() {
    let image = flat(96, 64);
    let edit = past(true);
    let size = (96.0, 64.0);
    for (format, space) in [
        (Format::Png, Space::Srgb),
        (Format::Tiff, Space::Srgb),
        (Format::Png, Space::GreyGamma22),
        (Format::Tiff, Space::GreyGamma22),
    ] {
        let r = rendered(&image, &edit, &settings(format, space));
        assert_eq!((r.width, r.height), (96, 64));
        let rows = r.picture.clone().expect("some of the frame is empty");
        let n = if r.is_grey() { 1 } else { 3 };
        let levels: Vec<f32> = match &r.pixels {
            Pixels::Eight(p) => p.iter().map(|&v| f32::from(v) / 255.0).collect(),
            Pixels::Sixteen(p) => p.iter().map(|&v| f32::from(v) / 65535.0).collect(),
        };
        let lit = levels[(32 * 96 + 48) * n];
        assert!(lit > 0.3, "{format:?} {lit}");
        let (mut empty, mut covered, mut edge) = (0, 0, 0);
        for y in 0..64 {
            for x in 0..96 {
                let px = &levels[(y * 96 + x) * n..(y * 96 + x + 1) * n];
                assert_eq!(
                    on_picture(&edit, size, x, y),
                    (x as u32) >= rows[y].0 && (x as u32) < rows[y].1,
                    "{format:?} {x} {y}"
                );
                let k = share(&edit, size, 1.0, x, y);
                if k >= 1.0 {
                    covered += 1;
                    // No black drawn in over the edge by anything on
                    // the way: a flat picture is flat to its edge.
                    assert!(
                        px.iter().all(|v| (v - lit).abs() < 0.012),
                        "{format:?} {x} {y} {px:?} {lit}"
                    );
                } else if k <= 0.0 {
                    empty += 1;
                    assert!(px.iter().all(|&v| v == 0.0), "{format:?} {x} {y} {px:?}");
                } else {
                    edge += 1;
                    // Its share of the grey's light, under the sRGB
                    // curve: to the level where that is the file's.
                    if space == Space::Srgb {
                        let want = finish::encode(finish::decode(lit) * k);
                        assert!(
                            px.iter().all(|v| (v - want).abs() < 0.012),
                            "{format:?} {x} {y} {px:?} {lit} {k}"
                        );
                    } else {
                        assert!(
                            px.iter().all(|&v| v > 0.0 && v < lit),
                            "{format:?} {x} {y} {px:?} {lit} {k}"
                        );
                    }
                }
            }
        }
        assert!(
            empty > 200 && covered > 4000 && edge > 60,
            "{empty} {covered} {edge}"
        );
    }
}

/// The same at a smaller size with the output sharpen on: the resize
/// and the sharpen read across the edge, and still nothing is drawn in
/// over it or left in the empty pixels, and the edge is each pixel's
/// share at the size written.
#[test]
fn the_edge_is_clean_through_a_resize_and_a_sharpen() {
    let image = flat(192, 128);
    let mut edit = past(true);
    edit.output_sharpen = greycard_edit::OutputSharpen {
        enabled: true,
        amount: 1.0,
        radius: 1.0,
        threshold: 0.0,
    };
    let s = Settings {
        long_edge: Some(96),
        ..settings(Format::Tiff, Space::Srgb)
    };
    let r = rendered(&image, &edit, &s);
    assert_eq!((r.width, r.height), (96, 64));
    assert!(r.picture.is_some());
    let Pixels::Sixteen(p) = &r.pixels else {
        panic!("sixteen bits asked for");
    };
    let lit = p[(32 * 96 + 48) * 3];
    let mut edge = 0;
    for y in 0..64usize {
        for x in 0..96usize {
            let px = &p[(y * 96 + x) * 3..(y * 96 + x + 1) * 3];
            let k = share(&edit, (192.0, 128.0), 2.0, x, y);
            if k <= 0.0 {
                assert_eq!(px, [0, 0, 0], "{x} {y}");
            } else {
                edge += usize::from(k < 1.0);
                let want = finish::encode(finish::decode(f32::from(lit) / 65535.0) * k) * 65535.0;
                assert!(
                    px.iter().all(|&v| (f32::from(v) - want).abs() < 400.0),
                    "{x} {y} {px:?} {lit} {k}"
                );
            }
        }
    }
    assert!(edge > 60, "{edge}");
}

/// An edit held on the picture, the same crop stored, renders the
/// largest frame that fits, covers every pixel of it, and names no
/// rows; and a frame let past the edge that the picture covers whole
/// is the held one's to the byte.
#[test]
fn a_held_edit_renders_as_before() {
    let image = flat(96, 64);
    let r = rendered(&image, &past(false), &settings(Format::Tiff, Space::Srgb));
    assert!(r.picture.is_none());
    assert!(r.width < 96 && r.height < 64);
    let Pixels::Sixteen(p) = &r.pixels else {
        panic!("sixteen bits asked for");
    };
    assert!(p.iter().all(|&v| v > 20000));

    let mut ramp = WorkingImage::new(96, 64);
    for (i, px) in ramp.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        *px = [
            0.05 + (i % 96) as f32 / 400.0,
            0.1,
            0.05 + (i / 96) as f32 / 300.0,
        ];
    }
    let inside = |past_edge| greycard_edit::Edit {
        geometry: Geometry {
            angle: 10.0,
            crop: Some(Crop::of([0.3, 0.3, 0.4, 0.4])),
            past_edge,
            ..Geometry::default()
        },
        ..greycard_edit::Edit::default()
    };
    let s = settings(Format::Tiff, Space::Srgb);
    let (held, free) = (
        rendered(&ramp, &inside(false), &s),
        rendered(&ramp, &inside(true), &s),
    );
    assert!(free.picture.is_none());
    let (Pixels::Sixteen(a), Pixels::Sixteen(b)) = (&held.pixels, &free.pixels) else {
        panic!("sixteen bits asked for");
    };
    assert_eq!(a, b);
}

/// The border's Match is the picture's mean, not darkened by the black
/// beside it; and the band leaves no rows behind it.
#[test]
fn match_takes_its_mean_from_the_picture_alone() {
    let image = flat(96, 64);
    let s = Settings {
        border: Some(crate::border::Border {
            width: 0.05,
            color: crate::border::Color::Match,
        }),
        ..settings(Format::Tiff, Space::Srgb)
    };
    let mut r = rendered(&image, &past(true), &s);
    let Pixels::Sixteen(p) = &r.pixels else {
        panic!("sixteen bits asked for");
    };
    let lit = p[(32 * 96 + 48) * 3];
    border(&mut r, &s);
    assert!(r.picture.is_none());
    let Pixels::Sixteen(p) = &r.pixels else {
        panic!("sixteen bits asked for");
    };
    let band = p[0];
    assert!(
        (i32::from(band) - i32::from(lit)).abs() < 300,
        "{band} {lit}"
    );
}
