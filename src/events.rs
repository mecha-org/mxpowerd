//! Signals shared between modules. logind's (the session's lock, hints,
//! sleep) are the `logind` crate's.

use app::prelude::*;

/// Dim the screen for now (`true`), or stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Signal)]
pub struct SetDimmed(pub bool);

/// The power key was held: the shell shows its power menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Signal)]
pub struct PowerMenuRequested;

/// Keep the screen awake for the user (`true`), or stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Signal)]
pub struct SetKeepAwake(pub bool);
