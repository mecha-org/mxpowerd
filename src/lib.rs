//! mxpowerd: the session's power policy. When the screen dims and goes
//! off, what the power key does, when the system sleeps, and who keeps it
//! awake. The shell keeps the lock screen and the UI.
//!
//! Every decision is [`policy`]'s, a pure function of the device's state
//! and the [`settings`]. The other modules gather that state (the screen,
//! the holds, the power source; the session's lock is mecha-wayland's
//! `logind`) or act on what the policy decides (idle's timers, the key,
//! [`rest`]).

pub mod brightness;
pub mod events;
pub mod idle;
pub mod inhibit;
pub mod key;
pub mod persist;
pub mod policy;
pub mod rest;
pub mod screen;
pub mod service;
pub mod settings;
pub mod source;
