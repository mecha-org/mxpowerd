//! Signals shared between modules. logind's (the session's lock, hints,
//! sleep) are the `logind` crate's.

use app::prelude::*;

/// Dim the screen for now (`true`), or stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetDimmed(pub bool);
impl Signal for SetDimmed {}

/// The power key was held: the shell shows its power menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerMenuRequested;
impl Signal for PowerMenuRequested {}

/// Keep the screen awake for the user (`true`), or stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetKeepAwake(pub bool);
impl Signal for SetKeepAwake {}
