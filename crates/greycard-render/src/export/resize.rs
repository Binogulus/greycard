//! The size an export takes, and the resize to it.

use greycard_core::image::WorkingImage;

/// The image no larger than `long_edge` on its long side, in linear
/// light, Lanczos; none when it already fits.
pub fn fit(image: &WorkingImage, long_edge: Option<u32>) -> Option<WorkingImage> {
    let (w, h) = fit_size(image.width, image.height, long_edge)?;
    fit_exact(image, w, h)
}

/// The size a frame of `size`, too large to hold within `limit`
/// pixels, is cut at instead for an export of `long_edge`: twice the
/// size [`fit`] would take it to, or as near that as `limit` allows,
/// and always larger than it, so the fit still takes it the rest of
/// the way, sharpening after it as ever, to the same size it would
/// have taken the whole frame to. None when the export asks for no
/// smaller size or for one that cannot be held either.
pub fn reduced_frame(
    size: (usize, usize),
    long_edge: Option<u32>,
    limit: usize,
) -> Option<(usize, usize)> {
    let edge = long_edge? as usize;
    let fitted = fit_size(size.0, size.1, long_edge)?;
    let (tw, th) = (fitted.0 as usize, fitted.1 as usize);
    let room = (limit as f64 / (tw as f64 * th as f64)).sqrt().min(2.0);
    let (w, h) = (
        (tw as f64 * room).floor() as usize,
        (th as f64 * room).floor() as usize,
    );
    // The floor may land the fit a pixel off the whole frame's on
    // the short side; the nearest a pixel either way on each that
    // lands on it, the floor itself first.
    let near = |n: usize| [n, n.saturating_sub(1), n + 1];
    let fits = |(w, h): (usize, usize)| {
        w.min(h) >= 1
            && w.max(h) > edge
            && w * h <= limit
            && fit_size(w, h, long_edge) == Some(fitted)
    };
    near(w)
        .into_iter()
        .flat_map(|w| near(h).map(|h| (w, h)))
        .find(|&c| fits(c))
        .or_else(|| {
            // None of those: where the limit is tight and the short
            // side narrow, the one short side that rounds to the fit's
            // at a long side may not be held with it. So each long side
            // down from there to just past the export's, the largest
            // short side held with it, among the few that round to the
            // fit's: at most `edge` long sides, four short ones each.
            let (long, short) = (tw.max(th), tw.min(th));
            let wide = size.0 >= size.1;
            let top = (long as f64 * room).floor() as usize + 1;
            (edge + 1..=top).rev().find_map(|l| {
                let most = (limit / l)
                    .min((l as f64 * (short as f64 + 0.5) / edge as f64).ceil() as usize);
                (most.saturating_sub(3)..=most)
                    .rev()
                    .map(|s| if wide { (l, s) } else { (s, l) })
                    .find(|&c| fits(c))
            })
        })
}

/// The size [`fit`] takes a picture of this size to, or none when it
/// already fits.
pub(crate) fn fit_size(width: usize, height: usize, long_edge: Option<u32>) -> Option<(u32, u32)> {
    let long = width.max(height) as u32;
    let edge = long_edge?;
    if edge >= long {
        return None;
    }
    let scale = edge as f64 / long as f64;
    let w = ((width as f64 * scale).round() as u32).max(1);
    let h = ((height as f64 * scale).round() as u32).max(1);
    Some((w, h))
}

/// `image` resampled to `w` by `h` as [`fit`] resamples it, up or down,
/// by our Lanczos3 ([`crate::lanczos`]), which keeps light over one and
/// values under zero; `None` when it is that size already.
pub fn fit_exact(image: &WorkingImage, w: u32, h: u32) -> Option<WorkingImage> {
    if (image.width as u32, image.height as u32) == (w, h) {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    Some(WorkingImage {
        width: w,
        height: h,
        data: crate::lanczos::resize(&image.data, image.width, image.height, 3, w, h),
    })
}

/// [`fit_exact`] on a plane of one channel, `width` by `height`, by
/// the same filter: what it does to each channel of a picture.
pub fn fit_exact_plane(
    data: &[f32],
    width: usize,
    height: usize,
    w: u32,
    h: u32,
) -> Option<Vec<f32>> {
    if (width as u32, height as u32) == (w, h) {
        return None;
    }
    Some(crate::lanczos::resize(
        data, width, height, 1, w as usize, h as usize,
    ))
}

#[cfg(test)]
mod tests;
