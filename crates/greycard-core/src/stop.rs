//! A stop flag for work nobody may want by the time it ends: set once
//! by whoever decides the work is not wanted, read by the work between
//! its stages and inside its long loops. A clone shares the flag.
//!
//! The flag says nothing of why: a consumer that stops on it returns
//! its own "stopped" outcome, which is never a failure, never cached,
//! and never shown.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A cheap, cloneable stop flag. Once stopped it stays stopped.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    /// A flag not yet set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the work to stop at its next check.
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether the work has been asked to stop.
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clone shares the flag, and a set flag stays set.
    #[test]
    fn a_clone_sees_the_stop() {
        let stop = Stop::new();
        let other = stop.clone();
        assert!(!other.is_stopped());
        stop.stop();
        assert!(other.is_stopped());
        stop.stop();
        assert!(stop.is_stopped());
        assert!(!Stop::new().is_stopped(), "a new flag is its own");
    }
}
