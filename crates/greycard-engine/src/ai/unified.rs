//! The generative remove on a Mac's unified memory, where the card's
//! free figure is never known and [`give_back_card`] lets nothing go:
//! each
//! removal's way fitted to what the machine has free beside the editor
//! (the shelf's oldest bases let go before the way steps down), and the
//! remove's sessions given back once that memory is needed.
//!
//! The machine's way ([`greycard_ai::remove::policy`]) is chosen by its
//! size alone. On the owner's 24 GB Mac with a 102 MP frame open the
//! UNet kept with the decoder whole took the process from 13 to 22.5 GB
//! in the decoder, and the removals' sessions stayed held after, as the
//! card's give-back never runs there. A Mac swaps rather than refuse,
//! so the cost was the whole machine's, not a refusal said.
//!
//! Held to Apple's hardware ([`greycard_ai::remove::fits_room`], which
//! says why and what widening it would take): an integrated GPU on
//! Linux or Windows is left as master leaves it.

use super::*;

/// What lets the oldest bases of the shelf of frames left go for so many
/// bytes at least: how many went, and their bytes ([`Ai::set_shelf_let_go`]).
pub type ShelfLetGo = Box<dyn FnMut(u64) -> (usize, u64) + Send>;

/// When the remove's sessions are looked at on unified memory
/// ([`give_back_unified`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// The user left the frame the fills were made on (another frame
    /// opened and shown, or the editor left for the grid or the cull),
    /// with so many bytes the system says it could give without
    /// swapping.
    Left(Option<u64>),
    /// A round of the window's fills is over, with so many bytes the
    /// system says it could give without swapping
    /// ([`greycard_ai::ram::available`]).
    RoundOver(Option<u64>),
}

/// What is let go of the remove's on unified memory
/// ([`unified_release`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    /// No WebGPU session lives: ONNX Runtime's context is gone, and
    /// with it what the removals held.
    Nothing,
    /// Not needed: the sessions are kept, the next fill paying no load.
    Keep,
    /// Needed, but another model's WebGPU session is open, beside which
    /// letting the remove's go gives nothing back: kept, short of real
    /// pressure.
    Blocked,
    /// The remove's sessions, the only WebGPU ones: with none left the
    /// context goes, and everything with it.
    Remove,
    /// Under real pressure, the remove's and every other WebGPU session.
    /// Sessions outside that context (Core ML's, the CPU's) are never
    /// let go for it: they hold none of its buffers.
    RemoveAndWebGpu,
}

/// Room kept over what the open frame's work needs before the system's
/// own figure counts as pressure: the window's textures can grow between
/// the read and the next develop's landing, the same half GiB kept over
/// a model's peak on a card ([`CARD_MARGIN`]).
pub const PRESSURE_MARGIN: u64 = CARD_MARGIN;

/// What is let go of the remove's on unified memory at `moment`, with
/// `beside` free of the allowance and wanted by the open frame
/// ([`crate::memory::Beside`]), `held` about what the removals hold
/// while a WebGPU session lives (the last run's peak,
/// [`greycard_ai::remove::Remove::held`]), whether the remove's own
/// sessions live, and whether another model's WebGPU session does.
///
/// The system's figure (`available`) is read with the remove's sessions
/// held, so it counts them as taken. A round's end leaves the frame that
/// used them open, and that frame's own work is no reason to let them
/// go: a 16 GB Mac would load the UNet again for each of three single
/// removals, and the system compresses an idle UNet before it swaps.
/// So over a round they go only on real pressure, the system able to
/// give less than [`PRESSURE_MARGIN`] whatever the frame wants. On
/// leaving the frame the next frame's work does need the room now:
/// they go where the system can give less than that work wants and the
/// margin, or where what is held leaves it short even were the whole
/// shelf let go (`beside.room` and `beside.shelf` less `held` under
/// `beside.need`). Under pressure every other WebGPU session goes with
/// them; short without it, only where letting them go returns memory,
/// no other WebGPU session open. Otherwise kept: the next fill pays no
/// load the machine's way would not.
pub fn unified_release(
    moment: Moment,
    beside: crate::memory::Beside,
    held: u64,
    remove_lives: bool,
    webgpu_others: bool,
) -> Release {
    if !remove_lives && !webgpu_others {
        return Release::Nothing;
    }
    let pressed = match moment {
        Moment::Left(available) => {
            available.is_some_and(|a| a < beside.need.saturating_add(PRESSURE_MARGIN))
        }
        Moment::RoundOver(available) => available.is_some_and(|a| a < PRESSURE_MARGIN),
    };
    let short = matches!(moment, Moment::Left(_))
        && beside
            .room
            .saturating_add(beside.shelf)
            .saturating_sub(held)
            < beside.need;
    if pressed {
        if webgpu_others {
            Release::RemoveAndWebGpu
        } else {
            Release::Remove
        }
    } else if !short {
        Release::Keep
    } else if webgpu_others {
        Release::Blocked
    } else {
        Release::Remove
    }
}

/// On unified memory, where the card's free figure is never known and
/// [`give_back_card`] lets nothing go: the remove's sessions let go at
/// `moment` where [`unified_release`] says they are needed, with
/// `beside` the room (none off unified memory). Between jobs on the
/// worker, never while a merge runs, and only while what a removal
/// left is held. True when anything went; each outcome logged.
pub fn give_back_unified(
    ais: &mut [&mut Ai],
    beside: Option<crate::memory::Beside>,
    moment: Moment,
) -> bool {
    let Some(beside) = beside else {
        return false;
    };
    if !ais.iter().any(|a| a.removes_ran) {
        return false;
    }
    let Some(_hold) = give_back_lock() else {
        return false;
    };
    let remove_lives = greycard_ai::remove::unet_open()
        || ais
            .iter()
            .any(|a| a.remove.as_ref().is_some_and(Remove::holds_vae));
    #[cfg(any(test, feature = "testing"))]
    let remove_lives = remove_lives || ais.iter().any(|a| a.unet_by_test.is_some());
    let webgpu_others = ais.iter().any(|a| a.holds_other_webgpu_sessions());
    let held = ais
        .iter()
        .filter_map(|a| a.remove.as_ref())
        .map(Remove::held)
        .max()
        .unwrap_or(greycard_ai::remove::Way::FRUGAL.peak(greycard_ai::remove::MAX));
    let release = unified_release(moment, beside, held, remove_lives, webgpu_others);
    let when = match moment {
        Moment::Left(Some(a)) => {
            format!(
                "the frame left, the system able to give {} GiB",
                gib_said(a)
            )
        }
        Moment::Left(None) => "the frame left".to_string(),
        Moment::RoundOver(Some(a)) => {
            format!(
                "the fills over, the system able to give {} GiB",
                gib_said(a)
            )
        }
        Moment::RoundOver(None) => "the fills over".to_string(),
    };
    let figures = format!(
        "{} GiB free beside the editor, about {} GiB of it held by the removals, {} GiB wanted for the open frame's work",
        gib_said(beside.room),
        gib_said(held),
        gib_said(beside.need)
    );
    let said = match release {
        Release::Nothing => "no WebGPU session open, nothing held",
        Release::Keep => "the remove's sessions kept",
        Release::Blocked => {
            "the remove's sessions kept: another model's WebGPU session is open, and letting them go would give nothing back"
        }
        Release::Remove => {
            "the remove's sessions let go, the only WebGPU ones open; the next removal loads them again"
        }
        Release::RemoveAndWebGpu => {
            "the remove's sessions and every other WebGPU session let go (LaMa's, the learned denoiser's, the masks' and the depth model's where on WebGPU), none of Core ML's; the next removal loads them again"
        }
    };
    tracing::info!("unified memory, {when}: {said}; {figures}");
    match release {
        Release::Nothing => {
            for ai in ais.iter_mut() {
                ai.removes_ran = false;
            }
            return false;
        }
        Release::Keep | Release::Blocked => return false,
        Release::Remove | Release::RemoveAndWebGpu => {}
    }
    for ai in ais.iter_mut() {
        ai.remove = None;
        ai.removes_ran = false;
        if release == Release::RemoveAndWebGpu {
            ai.drop_webgpu_sessions();
            ai.refused.clear();
        }
    }
    greycard_ai::remove::let_go_unet();
    #[cfg(any(test, feature = "testing"))]
    for ai in ais.iter_mut() {
        ai.let_go_unet_by_test();
    }
    greycard_ai::runtime::trim_heap();
    true
}

impl Ai {
    /// What is free of the machine's memory beside the editor for the
    /// fills about to be made ([`crate::memory::Beside`]): on unified
    /// memory the remove's way is fitted to it
    /// ([`greycard_ai::remove::Remove::fit_to`]) and the shelf's bases
    /// let go for it ([`Ai::set_shelf_let_go`]); none to leave the
    /// machine's way, after the round.
    pub fn set_fill_room(&mut self, room: Option<crate::memory::Beside>) {
        self.fill_room = room;
    }

    /// What lets the oldest of the shelf's bases go for a removal short
    /// of room on unified memory, for so many bytes at least: how many
    /// went and their bytes. None after the round.
    pub fn set_shelf_let_go(&mut self, let_go: Option<ShelfLetGo>) {
        self.shelf_let_go = let_go;
    }

    /// Whether a removal ran since the remove's sessions were last let go.
    pub fn removes_ran(&self) -> bool {
        self.removes_ran
    }

    /// Whether a removal ran, as a test has it.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_removes_ran_by_test(&mut self, ran: bool) {
        self.removes_ran = ran;
    }

    /// The remove loaded, as a test has it.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_remove_by_test(&mut self, remove: Remove) {
        self.remove = Some(remove);
    }

    /// What the remove holds of the machine's memory between fills, for
    /// the prefetch's room where the room is fitted (`fits`,
    /// [`greycard_ai::remove::fits_room`]): its last run's peak while
    /// what a removal left is held ([`greycard_ai::remove::Remove::held`]),
    /// nothing once let go, with no remove loaded (a load that failed
    /// holds nothing), or where the room is not fitted.
    pub fn held_beside(&self, fits: bool) -> u64 {
        if !fits || !self.removes_ran {
            return 0;
        }
        self.remove
            .as_ref()
            .filter(|r| r.fits())
            .map_or(0, Remove::held)
    }

    /// The remove a removal of `patch` is about to run: loaded where it
    /// is not, or again for a Fast fill whose files came after. A test's
    /// fills load no model: one below nothing fails as a load fails.
    pub(super) fn load_remove(&mut self, patch: &Patch) -> Result<(), NoFill> {
        #[cfg(any(test, feature = "testing"))]
        if let Some(v) = self.fill_by_test {
            return if v < 0.0 {
                Err(NoFill::Failed("the model would not load".into()))
            } else {
                Ok(())
            };
        }
        if self
            .remove
            .as_ref()
            .is_some_and(|r| !(patch.fast && !r.has_fast()))
        {
            return Ok(());
        }
        let store = self.store.clone().expect("a store, asked before");
        if self.providers.is_empty() {
            self.providers = Provider::available();
        }
        // The card's memory, or the machine's on unified memory: the
        // remove keeps more open on unified memory with more.
        let machine = greycard_ai::remove::Machine::here();
        match Remove::load_on(&store, &self.providers, Some(machine)) {
            Ok(r) => {
                self.remove = Some(r);
                Ok(())
            }
            Err(e) => {
                tracing::debug!("remove model: {e}");
                Err(NoFill::Failed(e.to_string()))
            }
        }
    }

    /// The remove, loaded for a removal about to run at `size`, fitted to
    /// the room beside the editor where it is fitted, and the shelf's
    /// oldest bases let go where the way fitted, at that size's peak with
    /// what the open frame's work takes meanwhile, is still past the
    /// room: as many as cover the shortfall, no more. Elsewhere, or with
    /// no room known, the remove is as it was and nothing goes.
    pub(super) fn fit_removal(&mut self, name: &str, size: usize) {
        let Some(remove) = self.remove.as_mut() else {
            return;
        };
        let beside = self.fill_room;
        // The shelf is let go before the way is stepped down: its bases
        // are made again at rest, a way's picture is the edit's.
        remove.fit_to(
            beside.map(|b| b.room.saturating_add(b.shelf).saturating_sub(b.during)),
            size,
        );
        let way = remove.way();
        let unified = remove.fits();
        #[cfg(any(test, feature = "testing"))]
        self.ways_by_test.push(way);
        let Some(b) = beside.filter(|_| unified) else {
            return;
        };
        let short = way
            .peak(size)
            .saturating_add(b.during)
            .saturating_sub(b.room);
        if short == 0 {
            return;
        }
        let Some(let_go) = self.shelf_let_go.as_mut() else {
            return;
        };
        let (went, bytes) = let_go(short);
        tracing::info!(
            "fill {name}: {} GiB short beside the editor on unified memory: {went} of the shelf's bases let go, {} GiB",
            gib_said(short),
            gib_said(bytes)
        );
    }

    /// Whether this holds a session other than the remove's in ONNX
    /// Runtime's one WebGPU context, whose buffer cache keeps what the
    /// remove's let go: LaMa's, the learned denoiser's, a mask's
    /// model's, or the depth model's, on WebGPU. Core ML's and the
    /// CPU's are not in it.
    pub fn holds_other_webgpu_sessions(&self) -> bool {
        let web = |p: Provider| p == Provider::WebGpu;
        let pair = |(a, b): (Provider, Provider)| web(a) || web(b);
        let held = self.subject.as_ref().is_some_and(|m| web(m.provider()))
            || self.sky.as_ref().is_some_and(|m| web(m.provider()))
            || self.fill.as_ref().is_some_and(|m| web(m.provider()))
            || self
                .denoiser
                .as_ref()
                .is_some_and(|(_, d)| web(d.provider()))
            || self.sam.as_ref().is_some_and(|m| pair(m.providers()))
            || self.sam3.as_ref().is_some_and(|m| pair(m.providers()))
            || self
                .depth_session
                .as_ref()
                .is_some_and(|d| web(d.provider()));
        // A test's sessions holding the card back are WebGPU's.
        #[cfg(any(test, feature = "testing"))]
        let held = held || self.freed_by_test > 0;
        held
    }

    /// Every WebGPU session but the remove's dropped
    /// ([`Ai::holds_other_webgpu_sessions`]); Core ML's and the CPU's
    /// stay, and what any made is kept, as [`Ai::drop_sessions`] keeps it.
    fn drop_webgpu_sessions(&mut self) {
        let web = |p: Provider| p == Provider::WebGpu;
        let pair = |(a, b): (Provider, Provider)| web(a) || web(b);
        if self.subject.as_ref().is_some_and(|m| web(m.provider())) {
            self.subject = None;
        }
        if self.sky.as_ref().is_some_and(|m| web(m.provider())) {
            self.sky = None;
        }
        if self.fill.as_ref().is_some_and(|m| web(m.provider())) {
            self.fill = None;
        }
        if self
            .denoiser
            .as_ref()
            .is_some_and(|(_, d)| web(d.provider()))
        {
            self.denoiser = None;
        }
        if self.sam.as_ref().is_some_and(|m| pair(m.providers())) {
            self.sam = None;
        }
        if self.sam3.as_ref().is_some_and(|m| pair(m.providers())) {
            self.sam3 = None;
        }
        if self
            .depth_session
            .as_ref()
            .is_some_and(|d| web(d.provider()))
        {
            self.depth_session = None;
        }
        #[cfg(any(test, feature = "testing"))]
        {
            self.freed_by_test = 0;
        }
    }
}

#[cfg(test)]
mod tests;
