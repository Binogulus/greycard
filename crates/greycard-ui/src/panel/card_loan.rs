//! The window's pictures lent to the card for the open frame's
//! generative removals the card is still short of once the engine has
//! let go of what it can (issue 310): the Original's kept pictures let
//! go, a landed picture not yet up read to memory, and the viewport's
//! picture lent, a small stand-in drawn meanwhile
//! ([`greycard_viewport::render::Renderer::lend`]); and the picture put
//! up again once the worker ends the loan, before its next job reads
//! the card. The worker asks from its thread
//! ([`greycard_engine::ai::WindowCard`]) and waits, a bounded time; the
//! window does it on its own thread, through its event loop.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::worker::Developed;
use crate::{App, STATE, State};
use greycard_engine::ai::WindowLent;

/// How long the worker waits for the window's answer: a read back or a
/// send up of a 45 MP picture is a fraction of a second. A lend answered
/// late is lent all the same and taken back by the take back after it; a take back
/// answered late is done unless a newer loan came meanwhile.
const ANSWER_WAIT: Duration = Duration::from_secs(5);

/// How often a wait for the window looks whether the editor is leaving.
const LOOK_EVERY: Duration = Duration::from_millis(50);

/// How soon the window tries again while its state is held.
const BUSY_AGAIN: Duration = Duration::from_millis(50);

/// The editor is leaving: no wait for the window, whose loop is over
/// or ending ([`leaving`]).
static LEAVING: AtomicBool = AtomicBool::new(false);

/// The editor is leaving: the worker's asks of the window answer at
/// once, so a quit does not wait out [`ANSWER_WAIT`].
pub(crate) fn leaving() {
    LEAVING.store(true, Ordering::Relaxed);
}

thread_local! {
    /// The loan the window's pictures are lent for, on the window's
    /// thread: a take back of an older one does nothing.
    static LOAN: Cell<u64> = const { Cell::new(0) };
    /// The newest loan whose take back the window has seen: a lend for
    /// it or an older one, put off past it, does nothing.
    static BACK: Cell<u64> = const { Cell::new(0) };
}

/// A closure for the window's thread, run on its event loop.
type Task = Box<dyn FnOnce() + Send>;

/// How a task reaches the window's event loop: at once, or a short
/// while later. False where the loop is gone.
pub(crate) type Post = Arc<dyn Fn(Task) -> bool + Send + Sync>;

/// The window's side of the card, handed to the worker at the start.
pub(crate) struct Lender {
    app: slint::Weak<App>,
    post: Post,
    later: Post,
    wait: Duration,
    /// Set as the editor leaves ([`leaving`]): a test's own.
    leaving: &'static AtomicBool,
    /// The last loan's number.
    loan: AtomicU64,
}

impl Lender {
    /// The window's, through Slint's event loop.
    pub(crate) fn new(app: slint::Weak<App>) -> Self {
        Self::through(
            app,
            Arc::new(|task| slint::invoke_from_event_loop(task).is_ok()),
            Arc::new(|task| {
                slint::Timer::single_shot(BUSY_AGAIN, task);
                true
            }),
            ANSWER_WAIT,
            &LEAVING,
        )
    }

    /// Through `post` and `later`, waiting `wait` for an answer
    /// while `leaving` is not set: a test's own loop.
    pub(crate) fn through(
        app: slint::Weak<App>,
        post: Post,
        later: Post,
        wait: Duration,
        leaving: &'static AtomicBool,
    ) -> Self {
        Self {
            app,
            post,
            later,
            wait,
            leaving,
            loan: AtomicU64::new(0),
        }
    }
}

/// The answer on `rx` within `wait`, looked for while the editor is not
/// `leaving`.
fn answer<T>(rx: &mpsc::Receiver<T>, wait: Duration, leaving: &AtomicBool) -> Option<T> {
    let until = Instant::now() + wait;
    while !leaving.load(Ordering::Relaxed) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        match rx.recv_timeout(left.min(LOOK_EVERY)) {
            Ok(v) => return Some(v),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
        }
    }
    None
}

/// `task` on the window's state, now or once it is free: tried again
/// through `later` while something holds it.
fn on_state(later: Post, task: impl FnOnce(&mut State) + Send + 'static) {
    let Some(state) = STATE.with(|s| s.borrow().clone()) else {
        return;
    };
    let Ok(mut st) = state.try_borrow_mut() else {
        let again = later.clone();
        later(Box::new(move || on_state(again, task)));
        return;
    };
    task(&mut st);
}

impl greycard_engine::ai::WindowCard for Lender {
    fn lend(&self) -> WindowLent {
        if self.leaving.load(Ordering::Relaxed) {
            return WindowLent::default();
        }
        let loan = self.loan.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::channel();
        let app = self.app.clone();
        let asked = (self.post)(Box::new({
            let later = self.later.clone();
            move || {
                on_state(later, move |st| {
                    let freed = lend(st, loan);
                    if let Some(app) = app.upgrade() {
                        app.window().request_redraw();
                    }
                    let _ = tx.send(freed);
                })
            }
        }));
        if !asked {
            return WindowLent::default();
        }
        answer(&rx, self.wait, self.leaving).unwrap_or_else(|| {
            tracing::warn!(
                "viewport: the window did not answer the lend within {:?}; what it lends late is taken back at once",
                self.wait
            );
            WindowLent::default()
        })
    }

    fn take_back(&self) {
        if self.leaving.load(Ordering::Relaxed) {
            return;
        }
        let loan = self.loan.load(Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        let app = self.app.clone();
        let asked = (self.post)(Box::new({
            let later = self.later.clone();
            move || {
                on_state(later, move |st| {
                    if take_back(st, loan)
                        && let Some(app) = app.upgrade()
                    {
                        app.window().request_redraw();
                    }
                    let _ = tx.send(());
                })
            }
        }));
        if asked && answer(&rx, self.wait, self.leaving).is_none() {
            tracing::warn!(
                "viewport: the window's pictures not known to be up within {:?}",
                self.wait
            );
        }
    }
}

/// Lend the card the window's pictures the size of the frame for loan
/// `loan`: a landed picture not yet up (read to memory) and the
/// viewport's picture ([`greycard_viewport::render::Renderer::lend`]),
/// put up again at the take back; and the Original's kept pictures, let
/// go for good. Each is said with the bytes the card gets back. Lent
/// already (a take back still to come), what is lent is this loan's and
/// said again; nothing for a loan whose take back came first.
pub(crate) fn lend(st: &mut State, loan: u64) -> WindowLent {
    if BACK.with(Cell::get) >= loan {
        tracing::info!("viewport: the lend of loan {loan} past; it was taken back already");
        return WindowLent::default();
    }
    let started = Instant::now();
    LOAN.with(|l| l.set(loan));
    let mut freed = WindowLent::default();
    if let Some(renderer) = st.develop.renderer.as_ref()
        && renderer.lent()
    {
        freed
            .lent
            .push(("the developed picture, lent still", renderer.lent_bytes()));
        tracing::info!("viewport: the card's loan {loan} takes over the lent picture");
        return freed;
    }
    let source = st
        .develop
        .renderer
        .as_ref()
        .and_then(|r| r.developed())
        .cloned();
    let lending = st.develop.renderer.as_ref().is_some_and(|r| r.can_lend());
    let original = crate::panel::original::let_go_for_card(st, source.as_ref(), lending);
    if original > 0 {
        freed.let_go.push(("the Original's pictures", original));
    }
    if lending && let Some(bytes) = pending_to_memory(st, source.as_ref()) {
        freed.lent.push(("a picture landed, not yet up", bytes));
    }
    drop(source);
    let planes = st.develop.drawn_planes.clone();
    if let Some(renderer) = st.develop.renderer.as_mut() {
        let lent = renderer.lend();
        if !lent.is_empty() {
            // The masks' planes up again reduced, as the stand-in is.
            renderer.set_detail(planes.as_ref());
        }
        freed.lent.extend(lent);
    }
    let said: Vec<String> = freed
        .lent
        .iter()
        .chain(&freed.let_go)
        .map(|(what, b)| format!("{what} {:.2} GiB", *b as f64 / (1u64 << 30) as f64))
        .collect();
    tracing::info!(
        "viewport: lent the card {} for loan {loan}, in {:.2} s",
        if said.is_empty() {
            "nothing".to_string()
        } else {
            said.join(", ")
        },
        started.elapsed().as_secs_f64()
    );
    freed
}

/// A landed picture not yet up, a texture of its own, read to memory so
/// it lands through the lend's stand-in: its bytes, where it went.
fn pending_to_memory(st: &mut State, source: Option<&greycard_gpu::wgpu::Texture>) -> Option<u64> {
    let landed = st.develop.pending.as_mut()?;
    let Developed::Texture(texture) = &landed.image else {
        return None;
    };
    let whole = (texture.width(), texture.height());
    if source == Some(texture) || landed.full.is_some_and(|f| f != whole) {
        return None;
    }
    let halves = st.develop.renderer.as_ref()?.read_halves(texture)?;
    let bytes = u64::from(whole.0) * u64::from(whole.1) * 8;
    landed.image = Developed::Halves(Arc::new(halves));
    Some(bytes)
}

/// Put up again what [`lend`] lent for `loan`: the picture as it was,
/// or the newest that landed meanwhile; nothing where a newer picture
/// is about to land over it, which goes up in its place. True where
/// anything was lent; false too for an older loan's take back, which
/// leaves a newer loan's pictures lent.
pub(crate) fn take_back(st: &mut State, loan: u64) -> bool {
    BACK.with(|b| b.set(b.get().max(loan)));
    if LOAN.with(Cell::get) != loan {
        tracing::info!(
            "viewport: the take back of loan {loan} past; a newer loan holds the pictures"
        );
        return false;
    }
    let started = Instant::now();
    let replaced = st.develop.pending.is_some();
    let planes = st.develop.drawn_planes.clone();
    let Some(renderer) = st.develop.renderer.as_mut() else {
        return false;
    };
    let up = if replaced {
        renderer.take_back_replaced()
    } else {
        renderer.take_back(planes.as_ref())
    };
    if up {
        tracing::info!(
            "viewport: the picture {} after loan {loan}, in {:.2} s",
            if replaced {
                "left for the newer one landing"
            } else {
                "put up again"
            },
            started.elapsed().as_secs_f64()
        );
    }
    up
}

#[cfg(test)]
mod tests;
