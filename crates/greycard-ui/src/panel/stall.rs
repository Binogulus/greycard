//! A watch for a window that stops drawing while its input goes on: a
//! press that no frame follows.
//!
//! On Wayland every frame Slint presents asks the compositor for a
//! frame callback (`pre_present_notify`), and winit 0.30 hands out no
//! `RedrawRequested` until that callback comes. A compositor that never
//! sends it (a window covered on a monitor not in use, under mutter)
//! leaves the window deaf to the eye: clicks are handled, timers fire,
//! and nothing is drawn, until the callback comes. Nothing here can
//! end it; this only says so in the log, with what the window knew.
//!
//! The winit hook (`window_events`, through `side_buttons`) tells us
//! of each press, each `RedrawRequested` (a minimized window's held
//! ones too), and each change of focus or occlusion; the
//! rendering notifier of each frame drawn. The 1 s choices timer asks
//! [`tick`], which after a second asks for one redraw (a press on a
//! spot that changes nothing draws none), and after three says which
//! of two stalls it is: winit delivered no redraw, or it delivered
//! some and none was drawn (the surface skipped them: occluded, timed
//! out, or outdated, which Slint's renderer keeps to itself). The next
//! frame says how long the stall lasted. Each hook is a few `Cell`s;
//! nothing allocates or logs while the window is well, but for the
//! frame count a run's first two minutes say every ten seconds.

use std::cell::Cell;
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::App;

/// How old a press with no frame since is before we ask for a redraw.
const NUDGE: Duration = Duration::from_secs(1);
/// How old before we say so, once the redraw was asked for.
const SAY: Duration = Duration::from_secs(3);
/// How long unfocused before the focus coming back is said, so a stall
/// can be lined up with the user's return.
const AWAY: Duration = Duration::from_secs(60);

/// A press no frame has followed yet, and the counts as it came.
#[derive(Debug, Clone, Copy)]
struct Pending {
    at: Instant,
    redraws: u64,
    frames: u64,
    nudged: bool,
}

#[derive(Default)]
struct Watch {
    /// `RedrawRequested` events delivered, and the last one's time.
    redraws: Cell<u64>,
    last_redraw: Cell<Option<Instant>>,
    /// Frames drawn (the rendering notifier's `BeforeRendering`), and
    /// the last one's time.
    frames: Cell<u64>,
    last_frame: Cell<Option<Instant>>,
    press: Cell<Option<Pending>>,
    /// The press of a stall said, until a frame ends it.
    stalled: Cell<Option<Instant>>,
    /// The last focus and occlusion winit reported, and since when.
    focused: Cell<Option<(bool, Instant)>>,
    occluded: Cell<Option<(bool, Instant)>>,
    /// Frames that drew the viewport anew, and those a scope readback's
    /// re-request asked for, for the frame count's line.
    viewport: Cell<u64>,
    readbacks: Cell<u64>,
    /// When counting began, and the counts as the current span began.
    counting: Cell<Option<(Instant, Span)>>,
}

/// The counts as a span of the frame count began.
#[derive(Debug, Clone, Copy)]
struct Span {
    at: Instant,
    frames: u64,
    viewport: u64,
    readbacks: u64,
}

/// Frames drawn over a span, said in the log.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Count {
    pub(crate) seconds: f64,
    pub(crate) frames: u64,
    pub(crate) viewport: u64,
    pub(crate) readbacks: u64,
}

/// The frame count's span for the first two minutes from launch, each
/// said whatever its count, so a run that climbs fast is decided in
/// its first seconds; after, the minute's span, said only at a rate a
/// window at rest never draws (five a second).
const EARLY_SPAN: Duration = Duration::from_secs(10);
const EARLY: Duration = Duration::from_secs(120);
const LATE_SPAN: Duration = Duration::from_secs(60);
const LATE_RATE_SAID: f64 = 5.0;
/// Slack for a timer that fires a little before its span is full.
const SPAN_SLACK: Duration = Duration::from_millis(500);

thread_local! {
    static WATCH: Watch = Watch::default();
}

/// What the timer does about the press waiting for a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Nothing yet.
    Rest,
    /// A frame came: the press is done with.
    Clear,
    /// Ask for one redraw.
    Nudge,
    /// Say the stall.
    Say(Stall),
}

/// Which stall: winit delivered no `RedrawRequested` since the press,
/// or it delivered some and none was drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stall {
    NoneDelivered,
    NoneDrawn,
}

/// The rule, for a press `age` old with `delivered` redraws and
/// `drawn` frames since, and whether a redraw was asked for it.
pub(crate) fn step(age: Duration, delivered: u64, drawn: u64, nudged: bool) -> Step {
    if drawn > 0 {
        Step::Clear
    } else if !nudged {
        if age >= NUDGE {
            Step::Nudge
        } else {
            Step::Rest
        }
    } else if age >= SAY {
        Step::Say(if delivered == 0 {
            Stall::NoneDelivered
        } else {
            Stall::NoneDrawn
        })
    } else {
        Step::Rest
    }
}

/// A press of any button over the window. The first since the last
/// frame is the one timed; none while a stall said is still on.
pub(crate) fn pressed(now: Instant) {
    WATCH.with(|w| {
        if w.press.get().is_none() && w.stalled.get().is_none() {
            w.press.set(Some(Pending {
                at: now,
                redraws: w.redraws.get(),
                frames: w.frames.get(),
                nudged: false,
            }));
        }
    });
}

/// winit handed the window a `RedrawRequested`.
pub(crate) fn redraw_delivered(now: Instant) {
    WATCH.with(|w| {
        w.redraws.set(w.redraws.get() + 1);
        w.last_redraw.set(Some(now));
    });
}

/// A frame is being drawn; a stall said is over.
pub(crate) fn frame_drawn(now: Instant) {
    WATCH.with(|w| {
        w.frames.set(w.frames.get() + 1);
        w.last_frame.set(Some(now));
        if let Some(at) = w.stalled.take() {
            tracing::info!(
                "window: drawing again after {:.1} s",
                now.saturating_duration_since(at).as_secs_f64()
            );
        }
    });
}

/// winit's focus, said when it comes back after a minute away.
pub(crate) fn focused(on: bool, now: Instant) {
    WATCH.with(|w| {
        let was = w.focused.get();
        if was.is_some_and(|(f, _)| f == on) {
            return;
        }
        if let Some((false, since)) = was {
            let away = now.saturating_duration_since(since);
            if on && away > AWAY {
                tracing::info!(
                    "window: focused again after {:.0} s away",
                    away.as_secs_f64()
                );
            }
        }
        w.focused.set(Some((on, now)));
    });
}

/// winit's occlusion, said at each change. winit 0.30 reports none on
/// Wayland (it reads no xdg_toplevel `suspended` state); X11, Windows,
/// and macOS do.
pub(crate) fn occluded(on: bool, now: Instant) {
    WATCH.with(|w| {
        let was = w.occluded.get();
        if was.is_some_and(|(o, _)| o == on) {
            return;
        }
        match was {
            Some((_, since)) => tracing::info!(
                "window: occluded {on} (was {} for {:.0} s)",
                !on,
                now.saturating_duration_since(since).as_secs_f64()
            ),
            None => tracing::info!("window: occluded {on}"),
        }
        w.occluded.set(Some((on, now)));
    });
}

/// A frame that drew the viewport anew.
pub(crate) fn viewport_drawn() {
    WATCH.with(|w| w.viewport.set(w.viewport.get() + 1));
}

/// A frame asked for by a scope readback still in flight.
pub(crate) fn readback_asked() {
    WATCH.with(|w| w.readbacks.set(w.readbacks.get() + 1));
}

impl Watch {
    fn span(&self, at: Instant) -> Span {
        Span {
            at,
            frames: self.frames.get(),
            viewport: self.viewport.get(),
            readbacks: self.readbacks.get(),
        }
    }

    /// The frame count's look at `now`: the span's count when it is
    /// full and to be said. A full span begins the next whether said or
    /// not; the first look begins counting.
    fn count_at(&self, now: Instant) -> Option<Count> {
        let Some((start, span)) = self.counting.get() else {
            self.counting.set(Some((now, self.span(now))));
            return None;
        };
        let early = span.at.saturating_duration_since(start) < EARLY;
        let length = if early { EARLY_SPAN } else { LATE_SPAN };
        let elapsed = now.saturating_duration_since(span.at);
        if elapsed + SPAN_SLACK < length {
            return None;
        }
        self.counting.set(Some((start, self.span(now))));
        let count = Count {
            seconds: elapsed.as_secs_f64(),
            frames: self.frames.get() - span.frames,
            viewport: self.viewport.get() - span.viewport,
            readbacks: self.readbacks.get() - span.readbacks,
        };
        // Over the span the frames came in, at the rate said.
        (early || count.frames as f64 >= LATE_RATE_SAID * count.seconds).then_some(count)
    }
}

/// The count's words, the start of its line in the log.
pub(crate) fn said(c: &Count) -> String {
    format!(
        "window: {} frames in the last {:.0} s, {} drawing the viewport, {} for a scope readback",
        c.frames, c.seconds, c.viewport, c.readbacks
    )
}

/// Begins the frame count at launch and keeps it on a timer of its own,
/// so a window that stops drawing still gets its line. The timer only
/// reads and logs: nothing it does marks the window dirty.
pub(crate) fn count_frames(app: &App, state: &std::rc::Rc<crate::Shared>) -> slint::Timer {
    WATCH.with(|w| {
        let _ = w.count_at(Instant::now());
    });
    let (app_weak, state) = (app.as_weak(), state.clone());
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, EARLY_SPAN, move || {
        let Some(c) = WATCH.with(|w| w.count_at(Instant::now())) else {
            return;
        };
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        let pictures = state
            .try_borrow()
            .map(|st| st.views.thumb_run.is_some())
            .unwrap_or(false);
        tracing::info!(
            "{}; grid {}, busy {}, queue busy {}, pictures coming {pictures}, status \"{}\"",
            said(&c),
            app.get_grid_open(),
            app.get_busy(),
            app.get_queue_busy(),
            app.get_status(),
        );
    });
    timer
}

/// The timer's look at the press waiting for a frame: see the module.
pub(crate) fn tick(app: &App) {
    tick_at(app, Instant::now(), &|| app.window().request_redraw());
}

/// [`tick`] at `now`, asking for a redraw through `redraw`; what it did.
pub(crate) fn tick_at(app: &App, now: Instant, redraw: &dyn Fn()) -> Step {
    WATCH.with(|w| {
        let Some(mut press) = w.press.get() else {
            return Step::Rest;
        };
        let age = now.saturating_duration_since(press.at);
        let delivered = w.redraws.get() - press.redraws;
        let drawn = w.frames.get() - press.frames;
        let step = step(age, delivered, drawn, press.nudged);
        match step {
            Step::Rest => {}
            Step::Clear => w.press.set(None),
            Step::Nudge => {
                press.nudged = true;
                w.press.set(Some(press));
                redraw();
            }
            Step::Say(stall) => {
                w.press.set(None);
                w.stalled.set(Some(press.at));
                say(w, app, now, age, delivered, stall);
            }
        }
        step
    })
}

/// The stall's line, with what the window knew.
fn say(w: &Watch, app: &App, now: Instant, age: Duration, delivered: u64, stall: Stall) {
    let ago = |t: Option<Instant>| match t {
        Some(t) => format!(
            "{:.1} s ago",
            now.saturating_duration_since(t).as_secs_f64()
        ),
        None => "never".to_owned(),
    };
    let state = |s: Option<(bool, Instant)>| match s {
        Some((b, t)) => format!(
            "{b} for {:.0} s",
            now.saturating_duration_since(t).as_secs_f64()
        ),
        None => "unknown".to_owned(),
    };
    let what = match stall {
        Stall::NoneDelivered => "winit delivered no redraw".to_owned(),
        Stall::NoneDrawn => format!("winit delivered {delivered} redraws and none was drawn"),
    };
    tracing::info!(
        "window: a press {:.1} s ago and no frame since: {what}; last redraw delivered {}, \
         last frame {}; focused {}, occluded {}, popups {}, menu-up {}, sheet open {}",
        age.as_secs_f64(),
        ago(w.last_redraw.get()),
        ago(w.last_frame.get()),
        state(w.focused.get()),
        state(w.occluded.get()),
        crate::panel::side_buttons::popups(app),
        app.get_menu_up(),
        app.invoke_sheet_open(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;
    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// The frame count is said every 10 s for two minutes from launch,
    /// frames or none, then each minute at five frames a second or more;
    /// a quiet minute is not said but still begins the next.
    #[test]
    fn the_frame_count_is_said_every_ten_seconds_then_each_busy_minute() {
        let w = Watch::default();
        let t0 = Instant::now();
        let frames = |n: u64| w.frames.set(w.frames.get() + n);
        assert_eq!(w.count_at(t0), None, "the first look begins counting");
        let mut said = Vec::new();
        // The timer every 10 s, a little late; frames only in the third
        // span, so the others are zero-frame spans.
        for k in 1..=12 {
            if k == 3 {
                frames(7);
            }
            let c = w.count_at(t0 + S(10 * k) + MS(20)).expect("said");
            said.push(c.frames);
            assert!((c.seconds - 10.0).abs() < 0.1, "{c:?}");
        }
        assert_eq!(said, [0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // From two minutes, minute spans: the 10 s looks between say
        // nothing, an idle minute is not said, a busy one is.
        let at = |s: u64| t0 + S(s) + MS(20);
        for s in [130, 140, 150, 160, 170] {
            assert_eq!(w.count_at(at(s)), None);
        }
        frames(10);
        assert_eq!(w.count_at(at(180)), None, "a quiet minute");
        for s in [190, 200, 210, 220, 230] {
            assert_eq!(w.count_at(at(s)), None);
        }
        frames(600);
        let c = w.count_at(at(240)).expect("a busy minute is said");
        assert_eq!(c.frames, 600);
        assert!((c.seconds - 60.0).abs() < 0.1, "{c:?}");
    }

    /// The scope readback's re-requests are counted apart and said.
    #[test]
    fn the_readback_re_requests_are_said() {
        let t0 = Instant::now();
        WATCH.with(|w| {
            let _ = w.count_at(t0);
        });
        for _ in 0..4 {
            frame_drawn(t0);
            readback_asked();
        }
        frame_drawn(t0);
        viewport_drawn();
        let c = WATCH.with(|w| w.count_at(t0 + S(10))).expect("said");
        assert_eq!(
            said(&c),
            "window: 5 frames in the last 10 s, 1 drawing the viewport, 4 for a scope readback"
        );
    }

    /// A frame ends the wait at any age; one redraw is asked for after
    /// a second; the stall is said at three, after the ask, by what
    /// winit delivered.
    #[test]
    fn the_rule() {
        assert_eq!(step(MS(500), 0, 0, false), Step::Rest);
        assert_eq!(step(MS(500), 0, 1, false), Step::Clear);
        assert_eq!(step(S(10), 4, 1, true), Step::Clear);
        assert_eq!(step(MS(1000), 0, 0, false), Step::Nudge);
        // A late timer asks first, whatever the age.
        assert_eq!(step(S(30), 0, 0, false), Step::Nudge);
        assert_eq!(step(MS(2500), 0, 0, true), Step::Rest);
        assert_eq!(step(S(3), 0, 0, true), Step::Say(Stall::NoneDelivered));
        assert_eq!(step(S(3), 2, 0, true), Step::Say(Stall::NoneDrawn));
    }

    /// Through the window's own hook: a press, no frame, one redraw
    /// asked for and no second, the stall said once, and a frame after
    /// it ends it so the next press is timed again. A press a frame
    /// follows asks for nothing.
    #[test]
    fn one_redraw_asked_for_a_press_no_frame_follows() {
        use slint::winit_030::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
        let app = crate::testing::window(1);
        let mut hook = crate::panel::side_buttons::SideButtons::default();
        let asked = Cell::new(0);
        let redraw = || asked.set(asked.get() + 1);
        let press = |hook: &mut crate::panel::side_buttons::SideButtons| {
            hook.event(
                &app,
                &WindowEvent::MouseInput {
                    device_id: DeviceId::dummy(),
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                },
            );
        };
        // A press a frame follows.
        let t0 = Instant::now();
        press(&mut hook);
        hook.event(&app, &WindowEvent::RedrawRequested);
        frame_drawn(t0);
        assert_eq!(tick_at(&app, t0 + S(5), &redraw), Step::Clear);
        assert_eq!(tick_at(&app, t0 + S(9), &redraw), Step::Rest);
        assert_eq!(asked.get(), 0);
        // A press none follows.
        let t0 = Instant::now();
        press(&mut hook);
        assert_eq!(tick_at(&app, t0 + MS(300), &redraw), Step::Rest);
        assert_eq!(tick_at(&app, t0 + MS(1300), &redraw), Step::Nudge);
        assert_eq!(asked.get(), 1);
        // More presses, and the redraw asked for never comes.
        press(&mut hook);
        assert_eq!(tick_at(&app, t0 + MS(2300), &redraw), Step::Rest);
        assert_eq!(
            tick_at(&app, t0 + MS(3300), &redraw),
            Step::Say(Stall::NoneDelivered)
        );
        assert_eq!(asked.get(), 1, "one redraw asked for");
        // Said once: the presses during the stall are not timed.
        press(&mut hook);
        assert_eq!(tick_at(&app, t0 + S(20), &redraw), Step::Rest);
        assert_eq!(asked.get(), 1);
        // The frame ends it; the next press is timed, and this time
        // winit delivers a redraw that is not drawn.
        frame_drawn(t0 + S(30));
        let t1 = Instant::now();
        press(&mut hook);
        assert_eq!(tick_at(&app, t1 + MS(1100), &redraw), Step::Nudge);
        hook.event(&app, &WindowEvent::RedrawRequested);
        assert_eq!(
            tick_at(&app, t1 + MS(3100), &redraw),
            Step::Say(Stall::NoneDrawn)
        );
        assert_eq!(asked.get(), 2);
    }
}
