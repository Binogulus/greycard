//! A develop slow to land, said in the log. A reporter's "it hangs
//! generating a preview" comes with no capture of the screen: a line
//! naming the frame, its size, and what the worker was on tells us
//! whether the develop was stuck behind another job, running long, or
//! never taken. Log only; the window shows nothing new.
//!
//! The 1 s choices timer asks [`tick`]. The wait runs from the moment
//! the window says a develop is on its way (`busy`) with a frame open
//! in the editor, and ends when it is not; another frame opened
//! meanwhile starts its own wait, so a line never names a frame asked
//! for less than [`SAY`] ago, and each slow frame has its line. One
//! line a wait.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::{App, State};

/// How long a develop of the frame on screen is waited for before the
/// log says so.
pub(crate) const SAY: Duration = Duration::from_secs(10);

/// A wait for a develop of a frame: which, since when, and whether
/// it has been said.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Waited<K> {
    frame: K,
    since: Instant,
    said: bool,
}

thread_local! {
    static WAIT: RefCell<Option<Waited<PathBuf>>> = const { RefCell::new(None) };
}

/// The wait after a look at `now`, `waiting` the frame on screen when
/// a develop of it is on its way: begun, kept, begun again for
/// another frame, or ended; and whether this is the look that says
/// it.
pub(crate) fn step<K: PartialEq>(
    was: Option<Waited<K>>,
    waiting: Option<K>,
    now: Instant,
) -> (Option<Waited<K>>, bool) {
    let Some(frame) = waiting else {
        return (None, false);
    };
    let w = match was {
        Some(w) if w.frame == frame => w,
        _ => Waited {
            frame,
            since: now,
            said: false,
        },
    };
    if !w.said && now.duration_since(w.since) >= SAY {
        return (Some(Waited { said: true, ..w }), true);
    }
    (Some(w), false)
}

/// One look, from the timer: a frame open in the editor (not Cull)
/// with a develop on its way, waited for past [`SAY`], is said once.
pub(crate) fn tick(st: &State, app: &App) {
    let waiting = st
        .current
        .filter(|_| app.get_busy() && st.culling.cull.is_none())
        .map(|c| st.path_of(c).clone());
    let now = Instant::now();
    let was = WAIT.with(|w| w.borrow_mut().take());
    let (next, say) = step(was, waiting, now);
    WAIT.with(|w| *w.borrow_mut() = next);
    if !say {
        return;
    }
    let Some(c) = st.current else {
        return;
    };
    let name = st
        .path_of(c)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (w, h) = st.develop.image_size;
    let size = if w == 0 || h == 0 {
        "its size not known yet".to_string()
    } else {
        format!("{w}x{h}")
    };
    let worker = crate::WORKER.with(|w| w.borrow().clone());
    let (doing, slot) = worker.map_or((None, None), |w| w.doing());
    let doing = match doing {
        Some((what, long)) => format!("on {what} for {:.1} s", long.as_secs_f64()),
        None => "waiting for work".to_string(),
    };
    let slot = match slot {
        Some(g) => format!("generation {g} waiting in its slot"),
        None => "nothing waiting in its slot".to_string(),
    };
    tracing::warn!(
        "develop: {name} ({size}) not on screen {} s after it was asked, generation {} \
         (on screen {}); the worker is {doing}, {slot}",
        SAY.as_secs(),
        st.develop.generation,
        st.develop.drawn_generation,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wait is said once, at ten seconds, and only while it lasts:
    /// a develop that lands in time says nothing, and the next wait
    /// is timed from its own start.
    #[test]
    fn a_develop_waited_for_ten_seconds_is_said_once() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let (w, say) = step(None, Some("a"), at(0));
        assert!(!say);
        let (w, say) = step(w, Some("a"), at(9));
        assert!(!say, "at 9 s");
        let (w, say) = step(w, Some("a"), at(10));
        assert!(say, "at 10 s");
        let (w, say) = step(w, Some("a"), at(30));
        assert!(!say, "once a wait");
        let (w, say) = step(w, None, at(31));
        assert!(!say && w.is_none(), "landed");
        let (w, _) = step(w, Some("a"), at(40));
        let (w, say) = step(w, Some("a"), at(49));
        assert!(!say, "a new wait timed from its start");
        let (_, say) = step(w, Some("a"), at(50));
        assert!(say);
        let (w, say) = step(None::<Waited<&str>>, None, at(100));
        assert!(!say && w.is_none(), "nothing waited for");
    }

    /// Another frame opened while a develop is still on its way starts
    /// a wait of its own: no line names it before it has waited ten
    /// seconds itself, and a slow second frame gets its own line.
    #[test]
    fn another_frame_waits_from_its_own_ask() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let (w, _) = step(None, Some("a"), at(0));
        let (w, say) = step(w, Some("b"), at(5));
        assert!(!say);
        let (w, say) = step(w, Some("b"), at(10));
        assert!(!say, "b asked 5 s ago");
        let (w, say) = step(w, Some("b"), at(15));
        assert!(say, "b at its own 10 s");
        let (w, say) = step(w, Some("c"), at(16));
        assert!(!say);
        let (_, say) = step(w, Some("c"), at(26));
        assert!(say, "c has its own line");
    }
}
