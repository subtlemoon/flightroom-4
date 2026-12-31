//! Astrophotography, for the Astro tab.
//!
//! Stacking and processing are Siril's (siril.org), done by Siril itself: its
//! official, unmodified program runs beside Flightroom and is sent the same
//! commands its own scripts use (siril.rs, steps.rs, stack.rs). It stays a
//! separate program under its own license (GPL v3 or later); none of its code
//! is in here, and it must stay that way.
//!
//! What Flightroom adds on top is its own: nebulae brought out apart from the
//! stars, with sliders and a brush (nebula.rs), live.

pub mod doc;
pub mod fits;
pub mod maths;
pub mod nebula;
pub mod open;
pub mod siril;
pub mod stack;
pub mod stars;
pub mod steps;

use std::sync::atomic::{AtomicBool, Ordering};

/// Stops a long job from another thread.
#[derive(Default)]
pub struct Cancel(AtomicBool);

pub const STOPPED: &str = "Stopped";

impl Cancel {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn on(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
