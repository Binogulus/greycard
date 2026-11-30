//! Shift's click with a brush in hand: a straight stroke from where the
//! last stroke ended to the click, as Photoshop, Lightroom, GIMP, and
//! darktable draw one (issue 177). Shift's drag still pans.
//!
//! The segment is an ordinary stroke of two points, the brush's size,
//! feather, flow, and erase as the panel has them: the raster stamps
//! between any two points at its spacing, so it is what a perfectly
//! straight drag would have painted, and the sidecar holds it as any
//! stroke. Its points are in the picture's units, where a crop, a
//! Straighten, and the zoom are all straight lines' maps, so it is
//! straight on the view too. Each is a stroke of its own, so one step
//! of the history, and the next Shift click goes on from its end.
//!
//! Only this tool's strokes are drawn on from: a mask brush's drawn
//! since it was taken (`Placing::drawn`), a repair's drawn since its
//! tool was taken on this frame ([`Session`]); leaving the frame ends
//! the session.
//! An undo takes the end back to the stroke before, or to none, and a
//! Shift click with no end is a dab.

use std::rc::Rc;

use greycard_edit::brush::Stroke;
use greycard_edit::mask::Shape;
use greycard_edit::retouch::Method as RetouchMethod;
use slint::ComponentHandle;

use crate::panel::edit::read_edit;
use crate::panel::viewport::view_to_source;
use crate::{App, Shared, State};

/// A frame by its key, none for a window with no frame open.
type Frame = Option<crate::versions::Key>;

/// The strokes the repair tool in hand has drawn on the open frame
/// since it was taken.
pub(crate) struct Session {
    method: RetouchMethod,
    frame: Frame,
    /// Heal's and Clone's patches, by id, in the order drawn.
    patches: Vec<u64>,
    /// How many of the Fill's painted strokes were there before.
    fill_from: Option<usize>,
}

fn here(st: &State) -> Frame {
    st.current.and_then(|c| st.key_of(c))
}

/// A repair tool taken or put down: nothing to draw on from.
pub(crate) fn taken(st: &mut State) {
    st.develop.straight = None;
}

/// Another frame open: the repair tool's session is over, so coming
/// back draws no line on from a stroke made before leaving.
pub(crate) fn frame_moved(st: &mut State) {
    if st
        .develop
        .straight
        .as_ref()
        .is_some_and(|s| s.frame != here(st))
    {
        st.develop.straight = None;
    }
}

/// The session of the tool in hand on the open frame, begun anew when
/// either is not the one it was.
fn session(st: &mut State) -> Option<&mut Session> {
    let method = st.develop.retouching?;
    let frame = here(st);
    let same = st
        .develop
        .straight
        .as_ref()
        .is_some_and(|s| s.method == method && s.frame == frame);
    if !same {
        st.develop.straight = Some(Session {
            method,
            frame,
            patches: Vec::new(),
            fill_from: None,
        });
    }
    st.develop.straight.as_mut()
}

/// A Heal or Clone patch `id` begun.
pub(crate) fn patch_pressed(st: &mut State, id: u64) {
    if let Some(s) = session(st) {
        s.patches.push(id);
    }
}

/// A Fill stroke about to be painted: the strokes before the session's
/// first are not its own, nor any an undo or an Esc took back.
pub(crate) fn fill_pressed(st: &mut State) {
    let n = crate::panel::painted::len(st);
    if let Some(s) = session(st) {
        s.fill_from = Some(s.fill_from.map_or(n, |f| f.min(n)));
    }
}

/// Where the repair tool's last stroke this session ended.
fn repair_end(st: &State) -> Option<(f32, f32)> {
    let method = st.develop.retouching?;
    let s = st
        .develop
        .straight
        .as_ref()
        .filter(|s| s.method == method && s.frame == here(st))?;
    if method == RetouchMethod::Fill {
        return crate::panel::painted::end_after(st, s.fill_from?);
    }
    let patches = &st.develop.edit.retouch.patches;
    s.patches
        .iter()
        .rev()
        .find_map(|id| patches.iter().find(|p| p.id == *id))
        .and_then(|p| p.strokes().last()?.0.last().copied())
        .map(|p| (p[0], p[1]))
}

/// Where the mask brush's last stroke since it was taken ended.
fn brush_end(st: &State) -> Option<(f32, f32)> {
    let p = st.develop.placing.as_ref().filter(|p| p.kind.is_brush())?;
    let c = st
        .develop
        .edit
        .adjustments
        .get(p.index)?
        .mask
        .components
        .get(p.component?)?;
    let Shape::Brush { strokes } = &c.shape else {
        return None;
    };
    // Only a stroke this brush drew: after an undo of its last, the
    // one before it if that was its too; after a redo, or with the
    // brush taken again over strokes it found, none.
    let last = strokes.last()?;
    if !p.drawn.iter().rev().any(|s| s == last) {
        return None;
    }
    last.points.last().map(|p| (p[0], p[1]))
}

/// The straight stroke from `from` to `to` with the brush as the panel
/// has it: its two ends, a dab where they meet.
pub(crate) fn segment(app: &App, from: (f32, f32), to: (f32, f32)) -> Stroke {
    let mut stroke = crate::panel::mask::stroke_from(app, from);
    if to != from {
        stroke.points.push([to.0, to.1]);
    }
    stroke
}

/// The segment to `at` begun as a press at the last end and a drag
/// here would have it, for the release to finish. False with no end.
fn begin(st: &mut State, app: &App, at: (f32, f32)) -> bool {
    if let Some(method) = st.develop.retouching {
        let Some(end) = repair_end(st) else {
            return false;
        };
        crate::panel::mask::repair_pressed(st, app, method, end);
        if method == RetouchMethod::Fill {
            crate::panel::painted::dragged(st, at, 0.0);
        } else if at != end
            && let Some(p) = st
                .develop
                .patch_stroke
                .and_then(|i| st.develop.edit.retouch.patches.get_mut(i))
        {
            p.points.push([at.0, at.1]);
        }
        return true;
    }
    let Some(end) = brush_end(st) else {
        return false;
    };
    // The panel's look to its target first, as a press does.
    st.develop.edit = read_edit(app, &st.develop.edit, st.develop.target);
    let stroke = segment(app, end, at);
    let Some(placing) = st.develop.placing.as_mut() else {
        return false;
    };
    let Some(Shape::Brush { strokes }) = placing.component.and_then(|c| {
        st.develop
            .edit
            .adjustments
            .get_mut(placing.index)
            .and_then(|a| a.mask.components.get_mut(c))
            .map(|c| &mut c.shape)
    }) else {
        return false;
    };
    strokes.push(stroke);
    placing.from = end;
    placing.boxed = false;
    true
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    let (state, app_weak) = (state.clone(), app.as_weak());
    app.on_place_segment(move |x, y| {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        let begun = {
            let mut st = state.borrow_mut();
            let at = view_to_source(&st, &app, x, y);
            begin(&mut st, &app, at)
        };
        // With no end, a dab: the click a press and its release are.
        if !begun {
            app.invoke_place_pressed(x, y, false);
        }
        app.invoke_place_released();
        app.window().request_redraw();
    });
}
