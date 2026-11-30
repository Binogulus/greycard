//! Text drawn by the renderer the window ships with, femtovg on wgpu,
//! off any window: on a platform of the test's own whose window
//! adapter renders to a texture we read back (issue 271).
//!
//! femtovg draws a glyph from its atlas with nearest sampling, at a
//! whole pixel of the canvas's own space. Drawn from an origin half a
//! pixel off, as Slint 1.19 draws a centered label in a box of odd
//! physical size, every sample falls on a texel's edge, and a GPU's
//! rounding there drops or doubles rows and columns of a glyph, one
//! glyph not as the next. The software rasterizer we test on rounds
//! nearly one way throughout, so we seldom see the dropped rows here;
//! we see instead that a hair's change in the box redraws the glyphs,
//! which a label drawn on whole pixels never does: it moves whole or
//! not at all. And we check that the letters of a centered word sit
//! level, each glyph's top and bottom rows moved by the same whole
//! pixels from the same glyph in the word drawn from a whole-pixel
//! origin; where a GPU rounds glyph by glyph, that is the check that
//! fails.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use greycard_gpu::wgpu as gpu;
use slint::platform::femtovg_renderer::FemtoVGWGPURenderer;
use slint::platform::{Platform, PlatformError, Renderer, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize};

// No edition, as the editor's own build sets none.
#[allow(deprecated)]
mod labels_ui {
    slint::slint! {
        export component Labels inherits Window {
            in property <string> family: "DejaVu Sans";
            in property <length> box-width: 81px;
            in property <length> box-height: 15px;
            background: white;
            for label[i] in ["Charcoal", "Library", "Learned denoise best", "Red-Filter Mono", "SL Shl"]: Rectangle {
                x: 4px;
                y: i * 24px;
                width: 360px;
                height: 22px;
                // `y: 0`, or a box shorter than its row is centered in it.
                // Top left: the anchor is the box's corner.
                Text {
                    x: 0;
                    y: 0;
                    width: 160px;
                    height: root.box-height;
                    text: label;
                    font-family: root.family;
                    font-size: 11px;
                    color: black;
                    vertical-alignment: top;
                }
                // Centered both ways: the anchor is half the box.
                Text {
                    x: 170px;
                    y: 0;
                    width: root.box-width + 60px;
                    height: root.box-height;
                    text: label;
                    font-family: root.family;
                    font-size: 11px;
                    color: black;
                    horizontal-alignment: center;
                    vertical-alignment: center;
                }
            }
            // The level check: each word from an origin that is a whole pixel
            // at every scale we test, and the same word centered. Spaced so
            // that columns without ink part the glyphs, in any font.
            for word[i] in ["Charcoal", "Library", "Learned denoise best", "Red-Filter Mono", "SL Shl"]: Rectangle {
                x: 20px;
                y: 140px + i * 40px;
                width: 460px;
                height: 24px;
                Text {
                    x: 0;
                    y: 0;
                    width: 210px;
                    height: 22px;
                    text: word;
                    font-family: root.family;
                    font-size: 11px;
                    letter-spacing: 3px;
                    color: black;
                    vertical-alignment: top;
                }
                Text {
                    x: 240px;
                    y: 0;
                    width: 201px;
                    height: root.box-height;
                    text: word;
                    font-family: root.family;
                    font-size: 11px;
                    letter-spacing: 3px;
                    color: black;
                    horizontal-alignment: center;
                    vertical-alignment: center;
                }
            }
        }
    }
}
use labels_ui::Labels;

struct Adapter {
    window: slint::Window,
    renderer: FemtoVGWGPURenderer,
    size: Cell<PhysicalSize>,
}

impl WindowAdapter for Adapter {
    fn window(&self) -> &slint::Window {
        &self.window
    }
    fn size(&self) -> PhysicalSize {
        self.size.get()
    }
    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }
}

struct Headless(Rc<Adapter>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

// A row of the read back a multiple of wgpu's 256 bytes.
const W: u32 = 768;
const H: u32 = 500;

fn render(adapter: &Adapter, device: &gpu::Device, queue: &gpu::Queue) -> Vec<u8> {
    let texture = device.create_texture(&gpu::TextureDescriptor {
        label: Some("text test"),
        size: gpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: gpu::TextureDimension::D2,
        format: gpu::TextureFormat::Rgba8Unorm,
        usage: gpu::TextureUsages::RENDER_ATTACHMENT | gpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    adapter
        .renderer
        .render_to_texture(&texture)
        .expect("rendering the labels");
    let row = W * 4;
    let buffer = device.create_buffer(&gpu::BufferDescriptor {
        label: Some("text test read back"),
        size: u64::from(row * H),
        usage: gpu::BufferUsages::COPY_DST | gpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        gpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: gpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(H),
            },
        },
        gpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(gpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(gpu::PollType::wait_indefinitely())
        .expect("waiting for the read back");
    rx.recv()
        .expect("map callback")
        .expect("mapping the read back");
    slice
        .get_mapped_range()
        .expect("reading the read back")
        .to_vec()
}

/// A region of the frame, in physical pixels: x, y, width, height.
type Region = (u32, u32, u32, u32);

/// The fewest pixels of `region` that differ between `a` and `b`
/// moved by a whole pixel or not at all.
fn changed(a: &[u8], b: &[u8], (x0, y0, w, h): Region) -> usize {
    let at = |p: &[u8], x: i64, y: i64| -> [u8; 4] {
        if x < 0 || y < 0 || x >= i64::from(W) || y >= i64::from(H) {
            return [255; 4];
        }
        let i = ((y * i64::from(W) + x) * 4) as usize;
        p[i..i + 4].try_into().expect("a pixel")
    };
    let mut fewest = usize::MAX;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let mut n = 0;
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    let (x, y) = (i64::from(x), i64::from(y));
                    n += usize::from(at(a, x, y) != at(b, x + dx, y + dy));
                }
            }
            fewest = fewest.min(n);
        }
    }
    fewest
}

/// The words of the level check, as the component's rows have them.
const WORDS: [&str; 5] = [
    "Charcoal",
    "Library",
    "Learned denoise best",
    "Red-Filter Mono",
    "SL Shl",
];

/// The top and bottom ink rows of each glyph in `region`, left to
/// right, the glyphs parted by columns without ink.
fn glyph_rows(p: &[u8], (x0, y0, w, h): Region) -> Vec<(i64, i64)> {
    let ink = |x: u32, y: u32| {
        let i = ((y * W + x) * 4) as usize;
        p[i..i + 3].iter().any(|&v| v < 160)
    };
    let mut glyphs = Vec::new();
    let mut glyph: Option<(i64, i64)> = None;
    for x in x0..x0 + w {
        let top = (y0..y0 + h).find(|&y| ink(x, y));
        let bottom = (y0..y0 + h).rev().find(|&y| ink(x, y));
        match top.zip(bottom) {
            Some((t, b)) => {
                let (t, b) = (i64::from(t), i64::from(b));
                glyph = Some(glyph.map_or((t, b), |(gt, gb)| (gt.min(t), gb.max(b))));
            }
            None => glyphs.extend(glyph.take()),
        }
    }
    glyphs.extend(glyph);
    glyphs
}

fn save(dir: &Option<std::path::PathBuf>, name: &str, pixels: &[u8]) {
    if let Some(dir) = dir {
        image::RgbaImage::from_raw(W, H, pixels.to_vec())
            .expect("a whole frame")
            .save(dir.join(name))
            .expect("saving the capture");
    }
}

#[test]
fn a_label_moves_whole_or_not_at_all() {
    let Some((device, queue)) = greycard_viewport::testing::device("text_pixel_grid") else {
        return;
    };
    let instance = greycard_gpu::instance();
    let adapter = Rc::new_cyclic(|weak: &Weak<Adapter>| Adapter {
        window: slint::Window::new(weak.clone() as Weak<dyn WindowAdapter>),
        renderer: FemtoVGWGPURenderer::new(instance, device.clone(), queue.clone())
            .expect("a femtovg renderer"),
        size: Cell::new(PhysicalSize::new(W, H)),
    });
    slint::platform::set_platform(Box::new(Headless(adapter.clone()))).expect("our platform");
    let labels = Labels::new().expect("the labels");
    labels.show().expect("showing the labels");
    // Where the frames go to be looked at, if anywhere.
    let out = std::env::var_os("GREYCARD_TEXT_CAPTURE_DIR").map(std::path::PathBuf::from);
    let mut redrawn = Vec::new();
    let mut tilted = Vec::new();
    // A font with hinting instructions of its own and one without.
    for family in ["Liberation Sans", "DejaVu Sans"] {
        labels.set_family(family.into());
        for scale in [1.0f32, 1.05, 1.25, 1.5] {
            adapter
                .window
                .dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
            adapter.window.dispatch_event(WindowEvent::Resized {
                size: slint::LogicalSize::new(W as f32 / scale, H as f32 / scale),
            });
            let px = |v: f32| (v * scale) as u32;
            // Odd in physical pixels, 15 at 1.0, 20 at 1.25, and 22 at 1.5:
            // centered in each from a row on a whole pixel, a label's anchor
            // is on a half pixel.
            for high in [15.0f32, 20.0, 22.0] {
                let case = format!("{family} at {scale}, box {high}");
                let stem = format!("{}-{scale:.2}-{high}", family.replace(' ', "-"));
                labels.set_box_height(high);
                let frame = render(&adapter, &device, &queue);
                save(&out, &format!("{stem}.png"), &frame);
                // Level: every glyph of the centered word sits the same whole
                // pixels below the same glyph of the word on whole pixels, at
                // its bottom row and its top.
                for (i, word) in WORDS.iter().enumerate() {
                    let y = px(140.0 + 40.0 * i as f32);
                    let whole = glyph_rows(&frame, (px(20.0), y, px(220.0), px(24.0)));
                    let centered = glyph_rows(&frame, (px(250.0), y, px(220.0), px(24.0)));
                    let bottoms: Vec<i64> = whole
                        .iter()
                        .zip(&centered)
                        .map(|(w, c)| c.1 - w.1)
                        .collect();
                    let tops: Vec<i64> = whole
                        .iter()
                        .zip(&centered)
                        .map(|(w, c)| c.0 - w.0)
                        .collect();
                    let level = |o: &[i64]| o.iter().all(|&v| v == o[0]);
                    println!("{case}, {word}: bottoms {bottoms:?}, tops {tops:?}");
                    if whole.is_empty()
                        || whole.len() != centered.len()
                        || !level(&bottoms)
                        || !level(&tops)
                    {
                        tilted.push(format!(
                            "{case}, {word}: {} glyphs, {} centered, \
                             bottoms {bottoms:?}, tops {tops:?}",
                            whole.len(),
                            centered.len()
                        ));
                    }
                }
                for d in [0.003f32, -0.003, 0.03, -0.03] {
                    labels.set_box_height(high + d);
                    let taller = render(&adapter, &device, &queue);
                    labels.set_box_height(high);
                    labels.set_box_width(81.0 + d);
                    let wider = render(&adapter, &device, &queue);
                    labels.set_box_width(81.0);
                    save(&out, &format!("{stem}-h{d}.png"), &taller);
                    save(&out, &format!("{stem}-w{d}.png"), &wider);
                    for i in 0..5u32 {
                        let top = px(i as f32 * 24.0);
                        let left = (px(4.0), top, px(160.0), px(22.0));
                        let centered = (px(174.0), top, px(200.0), px(22.0));
                        for (what, other, region) in [
                            ("top left, taller", &taller, left),
                            ("centered, taller", &taller, centered),
                            ("top left, wider", &wider, left),
                            ("centered, wider", &wider, centered),
                        ] {
                            let n = changed(&frame, other, region);
                            if n > 0 {
                                redrawn.push(format!("{case}, label {i}, {what} by {d}: {n} px"));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        tilted.is_empty(),
        "a centered word's letters not level:\n{}",
        tilted.join("\n")
    );
    assert!(
        redrawn.is_empty(),
        "labels redrawn, not moved:\n{}",
        redrawn.join("\n")
    );
}
