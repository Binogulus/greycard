//! A slider's drag, timed for the log. While a slider moves the
//! window draws its preview on the card the worker shares and asks the
//! worker for nothing until it rests, so a slow drag is slow frames:
//! each waits on the card behind whatever was submitted ahead of it.
//! A report of sliders gone slow comes with no capture of the screen;
//! one line at the end of each drag gives its render times (from a move
//! to the card having run the frame that drew it), their count, median,
//! and worst, which tells a slow card from one held by other work.
//! Log only; the window shows nothing new.
//!
//! [`moved`] is told of each move of a control on the frame, [`drawn`]
//! of each frame that drew the viewport anew, and the 1 s choices timer
//! asks [`tick`], which says the drag once the controls have rested for
//! [`REST`] and every frame's time is in (or [`GIVE_UP`] has passed).

use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the controls rest before a drag is over: the save's own
/// rest (`edit::SAVE_MS`).
pub(crate) const REST: Duration = Duration::from_millis(crate::panel::edit::SAVE_MS);

/// How long past the rest a frame's time is waited for before the drag
/// is said without it.
pub(crate) const GIVE_UP: Duration = Duration::from_secs(5);

/// The render times come in from whichever thread polls the device.
type Times = Arc<Mutex<Vec<f64>>>;

/// A drag under way, or at rest and not yet said.
#[derive(Debug)]
pub(crate) struct Drag {
    began: Instant,
    last_move: Instant,
    moves: u32,
    /// The first move no frame has drawn yet.
    waiting: Option<Instant>,
    /// Frames that drew a move, whose time is asked of the card.
    asked: usize,
    times: Times,
}

impl Drag {
    fn new(now: Instant) -> Self {
        Self {
            began: now,
            last_move: now,
            moves: 0,
            waiting: None,
            asked: 0,
            times: Times::default(),
        }
    }

    /// A move at `now`.
    pub(crate) fn moved(&mut self, now: Instant) {
        self.moves += 1;
        self.last_move = now;
        self.waiting.get_or_insert(now);
    }

    /// A frame drew the viewport anew: the moves since the last are on
    /// it, and `ask` hands the card a call for when it has run it.
    pub(crate) fn drawn(&mut self, ask: impl FnOnce(Box<dyn FnOnce() + Send>)) {
        let Some(from) = self.waiting.take() else {
            return;
        };
        self.asked += 1;
        let times = self.times.clone();
        ask(Box::new(move || {
            if let Ok(mut t) = times.lock() {
                t.push(from.elapsed().as_secs_f64() * 1e3);
            }
        }));
    }

    /// Whether the drag is over at `now`: at rest, and every frame's
    /// time in or given up on.
    pub(crate) fn over(&self, now: Instant) -> bool {
        let rest = now.saturating_duration_since(self.last_move);
        rest >= REST && (self.times_in() >= self.asked || rest >= REST + GIVE_UP)
    }

    fn times_in(&self) -> usize {
        self.times.lock().map_or(0, |t| t.len())
    }

    /// The drag's line in the log.
    pub(crate) fn said(&self) -> String {
        let mut times = self.times.lock().map(|t| t.clone()).unwrap_or_default();
        times.sort_by(f64::total_cmp);
        let over = self
            .last_move
            .saturating_duration_since(self.began)
            .as_secs_f64();
        let mut line = format!(
            "slider drag: {} over {over:.1} s, {} drawn",
            counted(self.moves as usize, "move"),
            counted(self.asked, "frame")
        );
        match times.as_slice() {
            [] => line += ", no render time",
            t => {
                let median = if t.len() % 2 == 1 {
                    t[t.len() / 2]
                } else {
                    (t[t.len() / 2 - 1] + t[t.len() / 2]) / 2.0
                };
                line += &format!(
                    ", render times median {median:.0} ms, worst {:.0} ms",
                    t[t.len() - 1]
                );
            }
        }
        let missing = self.asked.saturating_sub(times.len());
        if missing > 0 {
            line += &format!(
                "; {missing} still on the card {:.0} s after the last move",
                (REST + GIVE_UP).as_secs_f64()
            );
        }
        line
    }
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

/// A control on the frame moved at `now`: a drag begins, or goes on.
/// One over and not yet said is said first.
pub(crate) fn moved(now: Instant) {
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        if d.as_ref()
            .is_some_and(|drag| now.saturating_duration_since(drag.last_move) >= REST)
            && let Some(done) = d.take()
        {
            say(&done);
        }
        d.get_or_insert_with(|| Drag::new(now)).moved(now);
    });
}

/// A frame drew the viewport anew; `ask` hands the card a call for
/// when it has run the frame (`Renderer::when_done`).
pub(crate) fn drawn(ask: impl FnOnce(Box<dyn FnOnce() + Send>)) {
    DRAG.with(|d| {
        if let Some(drag) = d.borrow_mut().as_mut() {
            drag.drawn(ask);
        }
    });
}

/// The timer's look: a drag at rest has the card asked what it has
/// finished (`poll`), and once over is said.
pub(crate) fn tick(now: Instant, poll: impl FnOnce()) {
    let at_rest = DRAG.with(|d| {
        d.borrow()
            .as_ref()
            .is_some_and(|drag| now.saturating_duration_since(drag.last_move) >= REST)
    });
    if !at_rest {
        return;
    }
    poll();
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        if d.as_ref().is_some_and(|drag| drag.over(now))
            && let Some(done) = d.take()
        {
            say(&done);
        }
    });
}

/// `n` of `what`, in the plural but for one.
fn counted(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// The drag's line, for a drag: a single move (a click on a slider's
/// track, a switch) is none.
fn say(drag: &Drag) {
    if drag.moves > 1 {
        tracing::info!("{}", drag.said());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// Each frame that draws a move is timed from the first move not yet
    /// drawn to the card having run it; a frame with no move since the
    /// last is not timed; the line gives the count, the median, and the
    /// worst.
    #[test]
    fn a_drag_says_its_render_times() {
        let t0 = Instant::now();
        let mut drag = Drag::new(t0);
        let calls: RefCell<Vec<Box<dyn FnOnce() + Send>>> = RefCell::default();
        let ask = |f: Box<dyn FnOnce() + Send>| calls.borrow_mut().push(f);
        drag.moved(t0);
        drag.moved(t0 + MS(5));
        drag.drawn(ask);
        drag.drawn(ask);
        assert_eq!(calls.borrow().len(), 1, "no move since: not timed");
        drag.moved(t0 + MS(20));
        drag.drawn(ask);
        drag.moved(t0 + MS(40));
        drag.drawn(ask);
        assert_eq!(drag.asked, 3);
        assert!(!drag.over(t0 + MS(40) + REST), "times still to come");
        for f in calls.borrow_mut().drain(..) {
            f();
        }
        assert!(drag.over(t0 + MS(40) + REST));
        assert!(!drag.over(t0 + MS(40) + REST - MS(1)), "not at rest");
        let line = drag.said();
        assert!(
            line.starts_with(
                "slider drag: 4 moves over 0.0 s, 3 frames drawn, render times median "
            ),
            "{line}"
        );
        assert!(line.contains(" ms, worst "), "{line}");
        assert!(!line.contains("still on the card"), "{line}");
    }

    /// A frame the card has not run by the give-up is said as still on
    /// it; a drag with no frame says so.
    #[test]
    fn a_frame_not_run_is_said_as_still_on_the_card() {
        let t0 = Instant::now();
        let mut drag = Drag::new(t0);
        drag.moved(t0);
        drag.drawn(|_| {});
        assert!(!drag.over(t0 + REST));
        assert!(drag.over(t0 + REST + GIVE_UP));
        assert_eq!(
            drag.said(),
            "slider drag: 1 move over 0.0 s, 1 frame drawn, no render time; \
             1 still on the card 6 s after the last move"
        );
    }

    /// The median and the worst, by known times.
    #[test]
    fn the_median_and_the_worst() {
        let t0 = Instant::now();
        let mut drag = Drag::new(t0);
        drag.moved(t0);
        drag.asked = 4;
        *drag.times.lock().unwrap() = vec![40.0, 10.0, 1630.0, 20.0];
        assert_eq!(
            drag.said(),
            "slider drag: 1 move over 0.0 s, 4 frames drawn, render times median 30 ms, \
             worst 1630 ms"
        );
    }
}
