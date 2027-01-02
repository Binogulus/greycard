//! What the Light section's Auto sets, read off a develop: one sum for
//! the button, over the picture drawn, and for a frame not open, over
//! the picture the worker made of it (`worker::export`).

use greycard_edit::auto::{Histogram, LightChanges, auto_light_kept};
use greycard_edit::{Edit, Film};
use greycard_render::finish::{Guide, Source};

/// The light Auto sets under `edit`, off a develop of it: `kind` and
/// `guide` as it landed, and `grid` its points, asked for only where
/// they are read. Under a film it is the scene printed that is read,
/// which came with the print. None, and the log says why, where there is
/// nothing to read.
pub fn of_develop(
    kind: Source,
    guide: &Guide,
    edit: &Edit,
    grid: impl FnOnce() -> Option<Vec<[f32; 3]>>,
) -> Option<LightChanges> {
    match kind {
        kind @ Source::Scene(_) => {
            let Some(grid) = grid() else {
                tracing::info!("auto light: the picture could not be read");
                return None;
            };
            let kind = kind.lifted(edit);
            let baseline = kind.baseline(&edit.light);
            let headroom = kind.auto_headroom(guide);
            let histogram = Histogram::of_pixels(&grid);
            let set = auto_light_kept(&histogram, baseline, headroom);
            tracing::info!(
                "auto light: middle {:+.2}, 0.5/50/99.5% {:+.2} {:+.2} {:+.2} stops, baseline {baseline:.2}, headroom {:.2}: {set:?}",
                histogram.trimmed_mean(0.1, 0.9),
                histogram.quantile(0.005),
                histogram.quantile(0.5),
                histogram.quantile(0.995),
                kind.headroom(),
            );
            Some(set)
        }
        // What is drawn is the print: Auto reads the scene it was made
        // of, which came with it.
        Source::Film(print) => {
            let before = guide.before_film.as_ref();
            let Some(set) = before.and_then(|b| b.auto_light(print, edit)) else {
                tracing::info!("auto light: no raw's scene under the film");
                return None;
            };
            tracing::info!("auto light: over a film's print: {set:?}");
            Some(set)
        }
        Source::Display => {
            tracing::info!("auto light: not a raw");
            None
        }
    }
}

/// Whether a develop is on the film `film` asks for, or on none as it
/// asks for none, so what Auto reads of it is what its sliders act on;
/// logged where it is not: a film just switched, or changed, whose
/// develop has not landed, the Original's scene under it, or film data
/// that is not there.
pub fn on_its_film(kind: Source, guide: &Guide, film: &Film) -> bool {
    let drawn = match kind {
        // No Auto either way, which `of_develop` says.
        Source::Display => return true,
        Source::Scene(_) => None,
        Source::Film(_) => match &guide.before_film {
            Some(before) => Some(before.stock()),
            None => return true,
        },
    };
    let asked = crate::film::stock_here(film);
    let same = asked.as_ref().map(Option::as_ref) == Some(drawn);
    if !same {
        tracing::info!("auto light: the edit's film is not the drawn picture's yet");
    }
    same
}
