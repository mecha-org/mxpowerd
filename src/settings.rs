//! What the policy ([`crate::policy`]) works from. Plain values for now,
//! from the service's environment until the configuration has them:
//!
//! - `MECHANIX_SUSPEND=1`: the device suspends when it sleeps. Off by
//!   default, as not every device resumes: sleep then locks and turns the
//!   screen off, and the system stays up.
//! - `MECHANIX_POWER_KEY=sleep`: the key sleeps at once; otherwise it locks
//!   and turns the screen off, and idle sleeps soon after.
//!
//! Idle has one [`Profile`] per power source. Both are the same for now;
//! they are separate so that on AC can differ later without touching the
//! code that uses them.

use std::time::Duration;

use app::prelude::*;

/// What a press and release of the power key does while the screen is on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PowerKeyAction {
    /// Lock and turn the screen off; idle sleeps soon after, at its locked
    /// timeout ([`Profile::blank_after_locked`]).
    #[default]
    TurnOffScreen,
    /// Lock, turn the screen off and sleep at once.
    Sleep,
}

/// Idle, for one power source.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// Turn the screen off after this long without input; `None` never.
    pub blank_after: Option<Duration>,
    /// [`Profile::blank_after`], while locked: with the screen off already,
    /// as after the power key, when the system sleeps.
    pub blank_after_locked: Option<Duration>,
    /// Lock this long after the screen went off for being idle; zero locks
    /// as it goes off.
    pub lock_after: Duration,
    /// Sleep at idle's end. Off, idle only locks and turns the screen off.
    pub sleep_when_idle: bool,
}

impl Default for Profile {
    /// Android's: off after a minute, locked 5 s later.
    fn default() -> Self {
        Profile {
            blank_after: Some(Duration::from_secs(60)),
            blank_after_locked: Some(Duration::from_secs(10)),
            lock_after: Duration::from_secs(5),
            sleep_when_idle: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The device suspends when it sleeps; off, sleep locks and turns the
    /// screen off.
    pub suspend: bool,
    pub power_key: PowerKeyAction,
    /// Held this long, the power key asks for the power menu.
    pub long_press: Duration,
    /// Idle on battery.
    pub battery: Profile,
    /// Idle on AC.
    pub ac: Profile,
}
impl Resource for Settings {}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            suspend: false,
            power_key: PowerKeyAction::default(),
            long_press: Duration::from_millis(500),
            battery: Profile::default(),
            ac: Profile::default(),
        }
    }
}

impl Settings {
    /// The defaults, with the environment's overrides.
    pub fn from_env() -> Settings {
        let var = |name| std::env::var(name).ok();
        Settings {
            suspend: var("MECHANIX_SUSPEND").as_deref() == Some("1"),
            power_key: match var("MECHANIX_POWER_KEY").as_deref() {
                Some("sleep") => PowerKeyAction::Sleep,
                _ => PowerKeyAction::default(),
            },
            ..Settings::default()
        }
    }
}
