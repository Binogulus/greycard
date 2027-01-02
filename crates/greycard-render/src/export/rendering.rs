//! The working image finished for an export's settings, and the border
//! and the mark laid on it.

use anyhow::Result;
use greycard_core::develop::sharpen;
use greycard_core::image::WorkingImage;

use super::format::Format;
use super::resize::{fit, fit_exact};
use super::sample::{DITHER_JPEG_QUALITY, dithered, grey_sample, luma};
use super::settings::Settings;
use crate::finish;
use crate::watermark::Channel;

pub enum Pixels {
    Eight(Vec<u8>),
    Sixteen(Vec<u16>),
}

/// A finished picture, interleaved RGB, or one channel in a grey space.
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// The pixels of each row the picture covers, first and one past
    /// the last, where a crop past the picture's edge
    /// (`Geometry::past_edge`) leaves the rest empty and black; none
    /// when the picture covers every pixel. The border's Match takes
    /// its mean from these alone, and leaves none behind it.
    pub picture: Option<Vec<(u32, u32)>>,
}

impl Rendered {
    /// Whether it is one channel.
    pub fn is_grey(&self) -> bool {
        let samples = match &self.pixels {
            Pixels::Eight(p) => p.len(),
            Pixels::Sixteen(p) => p.len(),
        };
        samples == self.width as usize * self.height as usize
    }
}

/// The working image, already through the edit's geometry, finished
/// for `settings`: resized in linear light if asked and sharpened
/// after it, then the viewport's transform into the output space,
/// the local adjustments placed by the developed picture's size
/// `source`, their learned masks from `learned` by adjustment id and
/// component and their Depth shapes from its depth map. `clip_level` is the develop's: the value a channel is
/// clipped at or above, which the sharpen leaves alone.
///
/// `kind` says whether the image is a raw's scene or a picture
/// already rendered, which takes no baseline and no display curve.
///
/// `guide` is the tone equalizer's plane, the worker's own, made from
/// the developed picture before the geometry; it is read through
/// the same mapping the masks are, so the export and the viewport read
/// one plane at one place and the resize below cannot move it.
///
/// `white` is the develop's white and the profile it was resolved
/// through, which the masks' own white balances are made matrices
/// from (`finish::Local::of`), as the viewport makes them.
///
/// `loader` reads the look's table the edit names, as the viewport's
/// is read.
// The picture, the edit and its loader, and each plane the develop made.
#[allow(clippy::too_many_arguments)]
pub fn render(
    image: &WorkingImage,
    edit: &greycard_edit::Edit,
    loader: &dyn greycard_edit::Loader,
    source: (u32, u32),
    settings: &Settings,
    learned: &finish::Learned,
    clip_level: f32,
    guide: Option<&finish::Guide>,
    kind: finish::Source,
    white: Option<&greycard_edit::WhiteShift>,
    detail: Option<(&crate::detail::BandImages, &crate::detail::DetailMeta)>,
) -> Rendered {
    render_framed(
        image,
        image.width as f32,
        image.width as f32,
        edit,
        loader,
        source,
        settings,
        learned,
        clip_level,
        guide,
        kind,
        white,
        detail,
    )
}

/// [`render`] of an image that stands for a framed picture `framed`
/// pixels wide, which it may be smaller than: the frame's own picture
/// already reduced, as the pictures kept of an edit are made, so the
/// masks, the guide plane and the vignette are placed by the frame and
/// not by the reduced copy's pixels.
///
/// `full_framed` is the frame's width at the full-size develop, which
/// `framed` is when the image was not reduced before it: what the
/// color mean's span is measured against ([`finish::finish_reaching`]).
///
/// `detail` is the masks' bands ([`crate::detail::DetailPlanes`])
/// brought into the frame as `image` was, the same size as it: they
/// are resized here with the picture, by the same filter.
// The picture, the edit and its loader, and each plane the develop made.
#[allow(clippy::too_many_arguments)]
pub fn render_framed(
    image: &WorkingImage,
    framed: f32,
    full_framed: f32,
    edit: &greycard_edit::Edit,
    loader: &dyn greycard_edit::Loader,
    source: (u32, u32),
    settings: &Settings,
    learned: &finish::Learned,
    clip_level: f32,
    guide: Option<&finish::Guide>,
    kind: finish::Source,
    white: Option<&greycard_edit::WhiteShift>,
    detail: Option<(&crate::detail::BandImages, &crate::detail::DetailMeta)>,
) -> Rendered {
    // The file's own curve, each pixel encoded for it as the finish
    // hands it over: a grey space's taken to one channel there, so
    // nothing more of the frame is held than its samples. Eight bits
    // are dithered on that curve where the settings ask, sixteen only
    // rounded.
    let space = settings.file_space();
    let grey = settings.space.is_grey();
    let dither = settings.dither
        && (settings.format != Format::Jpeg || settings.quality >= DITHER_JPEG_QUALITY);
    let eight = |v: f32, x: usize, y: usize, c: usize| {
        if dither {
            dithered(v, x, y, c)
        } else {
            u8::from_f32(v * 255.0)
        }
    };
    macro_rules! finished {
        ($encode:expr) => {
            finish_framed(
                image,
                framed,
                full_framed,
                edit,
                loader,
                source,
                settings,
                learned,
                clip_level,
                guide,
                kind,
                white,
                detail,
                $encode,
            )
        };
    }
    let (pixels, (width, height), picture) = match settings.format {
        Format::Tiff | Format::JpegXl if grey => {
            let (p, size, picture) = finished!(|px, _, _| [grey_sample::<u16>(px, &space)]);
            (Pixels::Sixteen(p), size, picture)
        }
        _ if grey => {
            let (p, size, picture) =
                finished!(|px, x, y| [eight(space.recode(0, luma(px)), x, y, 0)]);
            (Pixels::Eight(p), size, picture)
        }
        Format::Tiff | Format::JpegXl => {
            let (p, size, picture) =
                finished!(|px: [f32; 3], _, _| [0, 1, 2]
                    .map(|k| (space.recode(k, px[k]) * 65535.0).round() as u16));
            (Pixels::Sixteen(p), size, picture)
        }
        Format::Jpeg | Format::Png | Format::Tiff8 | Format::WebP => {
            let (p, size, picture) = finished!(|px: [f32; 3], x, y| [0, 1, 2].map(|k| eight(
                space.recode(k, px[k]),
                x,
                y,
                k
            )));
            (Pixels::Eight(p), size, picture)
        }
    };
    Rendered {
        width,
        height,
        pixels,
        picture,
    }
}

/// A frame's rows of picture: in each, the first pixel and one past
/// the last ([`Rendered::picture`]).
type PictureRows = Vec<(u32, u32)>;

/// The pixels of each row of a `width` by `height` frame whose
/// centers are on the picture, first and one past the last, where
/// `on_picture` says which are. The picture is convex in the frame (a
/// rectangle through a perspective), so a row's are one run.
fn picture_rows(
    width: usize,
    height: usize,
    on_picture: impl Fn(usize, usize) -> bool + Sync,
) -> PictureRows {
    use rayon::prelude::*;
    (0..height)
        .into_par_iter()
        .map(|y| {
            let first = (0..width).find(|&x| on_picture(x, y));
            let Some(first) = first else {
                return (0, 0);
            };
            let last = (first..width)
                .rev()
                .find(|&x| on_picture(x, y))
                .unwrap_or(first);
            (first as u32, last as u32 + 1)
        })
        .collect()
}

/// [`render_framed`]'s picture, each output pixel, three channels under
/// the sRGB curve, encoded into `N` samples by `encode`; and its size.
// The picture, the edit and its loader, and each plane the develop made.
#[allow(clippy::too_many_arguments)]
pub(super) fn finish_framed<T: Copy + Default + Send, const N: usize>(
    image: &WorkingImage,
    framed: f32,
    full_framed: f32,
    edit: &greycard_edit::Edit,
    loader: &dyn greycard_edit::Loader,
    source: (u32, u32),
    settings: &Settings,
    learned: &finish::Learned,
    clip_level: f32,
    guide: Option<&finish::Guide>,
    kind: finish::Source,
    white: Option<&greycard_edit::WhiteShift>,
    detail: Option<(&crate::detail::BandImages, &crate::detail::DetailMeta)>,
    encode: impl Fn([f32; 3], usize, usize) -> [T; N] + Sync,
) -> (Vec<T>, (u32, u32), Option<PictureRows>) {
    let settings = settings.for_edit(edit);
    let settings = &*settings;
    // The picture from before the Detail section, when it came with
    // the bands: what the range masks read, through the resize with
    // the picture.
    let reads = edit
        .adjustments
        .iter()
        .any(|a| a.enabled && a.mask.reads_picture());
    let sample = detail
        .and_then(|(d, _)| d.sample.as_deref())
        .filter(|_| reads)
        .filter(|s| {
            crate::detail::fits((s.width, s.height), image.width, image.height, "the export")
        });
    // The size the resize takes the picture to, none when it keeps its
    // own.
    let size = settings.resized(image.width, image.height);
    // The bands with the picture through its resize, when one reads
    // them and they are the picture's size.
    let detail = detail
        .filter(|_| {
            edit.adjustments
                .iter()
                .any(|a| a.enabled && !a.mask.is_empty() && a.look.detail.enabled)
        })
        .filter(|(d, _)| {
            crate::detail::fits(
                (d.width(), d.height()),
                image.width,
                image.height,
                "the export",
            )
        });
    let mut detail_fitted = detail
        .and_then(|(d, meta)| d.fit(size, sample.is_some(), image, meta.sharpened, meta.pedestal));
    let sample_fitted = match &detail_fitted {
        Some(d) => d.sample.clone(),
        None => sample
            .zip(size)
            .and_then(|(s, (w, h))| fit_exact(s, w, h).map(std::sync::Arc::new)),
    };
    let fitted;
    // Without that picture the range masks read the one from before
    // the output sharpen, so an export at any size samples the stage
    // the viewport does (`finish::sample`); kept only when one reads it.
    let unsharpened;
    let mut sampled = sample_fitted.as_deref().or(sample);
    let image = match size.and_then(|(w, h)| fit_exact(image, w, h)) {
        Some(mut f) => {
            // At the scene's exposure, as the capture sharpen reads a
            // merge's levels.
            if let Some(options) = settings
                .sharpen
                .options()
                .map(|o| o.at_headroom(kind.headroom()))
            {
                if reads && sampled.is_none() {
                    unsharpened = f.clone();
                    sampled = Some(&unsharpened);
                }
                // The picture on the sharpen's other side, output
                // sharpened alike, so the masks' Sharpen of one reaches
                // it after this step as before it.
                let (sharpened, pedestal) = detail.map_or((false, options.pedestal()), |(_, m)| {
                    (m.sharpened, m.pedestal)
                });
                let other = detail_fitted
                    .as_ref()
                    .and_then(|d| d.sharpen.as_ref())
                    .filter(|d| (d.width, d.height) == (f.width, f.height))
                    .map(|d| crate::detail::other_side(&f, d, sharpened, pedestal));
                sharpen::sharpen(&mut f, &options, None, clip_level);
                if let (Some(mut other), Some(d)) = (other, detail_fitted.as_mut()) {
                    sharpen::sharpen(&mut other, &options, None, clip_level);
                    d.sharpen = Some(crate::detail::delta_between(
                        &f, &other, sharpened, pedestal,
                    ));
                }
            }
            fitted = f;
            &fitted
        }
        None => image,
    };
    let global = finish::Baked::global(edit, kind)
        .with_profile_tone(crate::profile_tone::ProfileTone::of(edit, loader));
    // The light that acts: with its section off, no exposure. Over a
    // film's print, what the film took of the scene.
    let stops = global.source.baseline(&global.light) + global.light.exposure + kind.region_stops();
    let (sw, sh) = (source.0 as f32, source.1 as f32);
    let locals: Vec<finish::Local> = edit
        .adjustments
        .iter()
        .take(finish::MAX_LOCALS)
        .map(|a| {
            let rasters = finish::rasterize(&a.mask, sh / sw, |i| learned.get(&(a.id, i)).cloned());
            let mut local =
                finish::Local::of(a, sh / sw, rasters, white).with_depth(learned.depth.as_ref());
            // A mask nothing could make: nothing it would have kept
            // out of is changed.
            local.hold_back(|_, _| false);
            if local.enabled
                && let Some(p) = guide.and_then(|g| g.picture.as_ref())
            {
                local.refine(p, sh / sw, global.light.exposure, stops);
            }
            local
        })
        .collect();
    // A pixel of the image, through the resize and the frame, to the
    // source, in units of the source's width.
    let frame = edit.geometry.frame(sw, sh, None);
    let scale = framed / image.width as f32;
    let reach = image.width as f32 / full_framed;
    let position = |x: usize, y: usize| {
        let r = (
            frame.origin.0 + (x as f32 + 0.5) * scale,
            frame.origin.1 + (y as f32 + 0.5) * scale,
        );
        let s = edit.geometry.to_source(r, sw, sh);
        (s.0 / sw, s.1 / sw)
    };
    // The vignette over the frame as written, whatever its size.
    let vignette = edit.vignette;
    let (iw, ih) = (image.width as f32, image.height as f32);
    let stops = |x: usize, y: usize| {
        if vignette.is_off() {
            0.0
        } else {
            vignette.amount * vignette.at((x as f32 + 0.5) / iw, (y as f32 + 0.5) / ih, iw / ih)
        }
    };
    // The grain's one field over the frame as written: the picture's,
    // or at its Size and kind for the masks alone where only a mask's
    // share lays it on; the finish scales it by the masks' shares at
    // each pixel (`finish::grain_share`).
    let grain =
        finish::grain_drawn(&finish::picture_grain(edit, global.source), &locals).map(|(g, _)| g);
    let frame_at = |x: usize, y: usize| {
        let noise = grain.map(|g| g.at((x as f32 + 0.5) / iw, (y as f32 + 0.5) / ih, iw / ih));
        (stops(x, y), noise)
    };
    let m = settings.space.matrix();
    // The look table, read once for the whole image; the viewport is
    // handed the same one (the loader keeps it), so the two agree.
    // A look at no strength is no look, and skipping it here spares
    // the finish a branch a pixel.
    // A table fitted under another display curve is no look here, as
    // it is none in the viewport (`LookLut::look_under`).
    // A table of ours is not laid over a camera profile's own curve
    // (`look::over_profile_curve`), as the viewport does not lay it.
    // A film's print takes the look's place, as it takes the curve's.
    let look = edit
        .look_lut
        .look_under(loader, edit.display_curve)
        .filter(|_| !global.source.is_film())
        .filter(|l| !l.is_off())
        .filter(|l| global.profile_curve().is_none() || greycard_edit::look::over_profile_curve(l));
    // The plane is only read where a shift asks for it; the pixel's
    // own luminance is the same answer when none does, and skipping it
    // spares the finish a lookup a pixel. A plane with nothing in it
    // is no plane, as `Renderer::set_guide` also has it, and the same
    // fallback is the right answer for it.
    let guide = guide
        .filter(|g| !g.data.is_empty())
        .filter(|_| reads_guide(edit))
        .map(|g| (g, sw));
    let detail = detail.map(|(d, meta)| (detail_fitted.as_ref().unwrap_or(d), meta));
    // Where a crop past the picture's edge leaves the frame empty. The
    // picture ran on as its edge there until now
    // (`geometry::sample_of`); here, after everything that reads a
    // pixel's neighbors, each pixel keeps the share of it the picture
    // covers (`geometry::covered`), by the very map the masks are
    // placed with, so the edge is where they have it at any size and
    // smooth along its length. A pixel the picture misses whole is
    // written black, exactly, whatever the file's curve and with no
    // dither; one it covers whole is as it was.
    //
    // The frame's corners on the source is the whole frame on it: the
    // picture is convex in the frame. Else the rows of pixels whose
    // centers are on it tell which pixels need counting: one whose
    // eight neighbors' centers are on it with its own is covered
    // whole, convex again.
    let on_source = |x: f32, y: f32| {
        let r = (frame.origin.0 + x * scale, frame.origin.1 + y * scale);
        let s = edit.geometry.to_source(r, sw, sh);
        s.0 >= 0.0 && s.1 >= 0.0 && s.0 < sw && s.1 < sh
    };
    let spans = (edit.geometry.past_edge
        && ![(0.0, 0.0), (iw, 0.0), (0.0, ih), (iw, ih)]
            .iter()
            .all(|&(x, y)| on_source(x, y)))
    .then(|| {
        picture_rows(image.width, image.height, |x, y| {
            on_source(x as f32 + 0.5, y as f32 + 0.5)
        })
    });
    let share = |x: usize, y: usize| {
        let Some(rows) = &spans else {
            return 1.0;
        };
        let within = x > 0
            && y > 0
            && y + 1 < image.height
            && (y - 1..=y + 1).all(|r| (x as u32) > rows[r].0 && (x as u32) + 1 < rows[r].1);
        if within {
            return 1.0;
        }
        let at = (
            frame.origin.0 + (x as f32 + 0.5) * scale,
            frame.origin.1 + (y as f32 + 0.5) * scale,
        );
        crate::geometry::covered(&edit.geometry, (sw, sh), at, scale)
    };
    let encode = |px: [f32; 3], x: usize, y: usize| {
        let k = share(x, y);
        if k <= 0.0 {
            [T::default(); N]
        } else if k >= 1.0 {
            encode(px, x, y)
        } else {
            // Mixed with the black in light, as everything else in the
            // pipeline mixes, not in the curve's values.
            encode(
                px.map(|v| crate::finish::encode(crate::finish::decode(v) * k)),
                x,
                y,
            )
        }
    };
    let pixels = finish::finish_encoded(
        image,
        reach,
        sampled,
        &global,
        &locals,
        position,
        frame_at,
        guide,
        detail,
        look.as_ref(),
        &m,
        encode,
    );
    // The rows the picture's own are in, for a mean taken of it alone
    // (the border's Match); none when every pixel's center is on it.
    let picture = spans.filter(|rows| {
        rows.iter()
            .any(|&(a, b)| a != 0 || b as usize != image.width)
    });
    (pixels, (image.width as u32, image.height as u32), picture)
}

/// What the finish is handed for a frame, before any pixel goes
/// through it: the picture through the resize (never the sharpen), in
/// the linear working space, with the guide plane's value and the
/// vignette's stops at each of its pixels. For a measurement that
/// emulates the finish on a block's means rather than finishing the
/// whole picture again for every setting tried
/// (`--fit-lightroom`).
pub struct Scene {
    pub image: WorkingImage,
    /// The guide at each pixel, none when no shift reads it or the
    /// frame has no plane; the plane's range beside it.
    pub guide: Option<Vec<f32>>,
    pub range: [f32; 2],
    /// The vignette's stops at each pixel, zero where it is off.
    pub stops: Vec<f32>,
}

/// [`render`]'s picture, guide and vignette before the finish, as
/// [`Scene`] has them: the same resize, the same mapping of a pixel to
/// the source and the same reading of the plane, so a block's mean of
/// these is what the finish would have read over that block.
pub fn scene_framed(
    image: &WorkingImage,
    edit: &greycard_edit::Edit,
    source: (u32, u32),
    settings: &Settings,
    guide: Option<&finish::Guide>,
) -> Scene {
    let fitted;
    let image = match fit(image, settings.long_edge) {
        Some(f) => {
            fitted = f;
            &fitted
        }
        None => image,
    };
    let (sw, sh) = (source.0 as f32, source.1 as f32);
    let frame = edit.geometry.frame(sw, sh, None);
    let scale = sw / image.width as f32;
    let position = |x: usize, y: usize| {
        let r = (
            frame.origin.0 + (x as f32 + 0.5) * scale,
            frame.origin.1 + (y as f32 + 0.5) * scale,
        );
        let s = edit.geometry.to_source(r, sw, sh);
        (s.0 / sw, s.1 / sw)
    };
    let plane = guide
        .filter(|g| !g.data.is_empty())
        .filter(|_| reads_guide(edit));
    let (w, h) = (image.width, image.height);
    let guide_at = plane.map(|g| {
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = position(x, y);
                out.push(g.at(u * sw, v * sw, finish::guide_luminance(image.pixel(x, y))));
            }
        }
        out
    });
    let vignette = edit.vignette;
    let (iw, ih) = (w as f32, h as f32);
    let mut stops = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            stops.push(if vignette.is_off() {
                0.0
            } else {
                vignette.amount * vignette.at((x as f32 + 0.5) / iw, (y as f32 + 0.5) / ih, iw / ih)
            });
        }
    }
    Scene {
        image: image.clone(),
        guide: guide_at,
        range: plane.map_or([0.0, 0.0], |g| g.range),
        stops,
    }
}

/// Add the settings' border, if any, round a rendered picture: on the
/// finished, encoded pixels, after the resize and the sharpening,
/// before the watermark and the file's encode. The picture grows by
/// the band on every side.
pub fn border(rendered: &mut Rendered, settings: &Settings) {
    let Some(border) = &settings.border else {
        return;
    };
    let (w, h) = (rendered.width, rendered.height);
    let space = settings.file_space();
    // The band is no part of the picture's rows, so they end here.
    let picture = rendered.picture.take();
    let picture = picture.as_deref();
    let (width, height) = match &mut rendered.pixels {
        Pixels::Eight(p) => {
            let (out, ow, oh) = border.apply_in(p, w, h, picture, |k, l| space.recode(k, l));
            *p = out;
            (ow, oh)
        }
        Pixels::Sixteen(p) => {
            let (out, ow, oh) = border.apply_in(p, w, h, picture, |k, l| space.recode(k, l));
            *p = out;
            (ow, oh)
        }
    };
    rendered.width = width;
    rendered.height = height;
}

/// Lay the settings' watermark, if any, over a rendered picture: on
/// the finished, encoded pixels, after the resize and the sharpening,
/// before the file's encode.
pub fn mark(rendered: &mut Rendered, settings: &Settings) -> Result<()> {
    let Some(mark) = &settings.watermark else {
        return Ok(());
    };
    let (w, h) = (rendered.width, rendered.height);
    let space = settings.file_space();
    let start = std::time::Instant::now();
    match &mut rendered.pixels {
        Pixels::Eight(p) => mark.apply(p, w, h, &space)?,
        Pixels::Sixteen(p) => mark.apply(p, w, h, &space)?,
    }
    tracing::debug!(
        "watermark on {w}x{h} in {:.3} s",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}

/// Whether an exposure shift or the whites is set, in the
/// picture's own look or in a local adjustment that acts: the only
/// things that read the guide plane. The shifts read its regions;
/// whites, a white point on the pixel's own luminance, reads only the
/// frame's range from it, where its pivot sits.
pub fn reads_guide(edit: &greycard_edit::Edit) -> bool {
    let set = |t: &greycard_edit::Tone| {
        t.highlights != 0.0 || t.midtones != 0.0 || t.shadows != 0.0 || t.whites != 0.0
    };
    set(&edit.look().light.effective().tone)
        || edit.adjustments.iter().any(|a| {
            a.enabled
                && a.strength() > 0.0
                && !a.mask.is_empty()
                && set(&a.look.light.effective().tone)
        })
}

#[cfg(test)]
mod tests;
