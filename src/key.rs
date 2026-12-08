//! The power key, as the policy says: a press turns the screen on or waits
//! ([`policy::press`]); the release then rests ([`policy::key`]), and a
//! hold of [`Settings::long_press`] asks the shell for its power menu
//! instead.
//!
//! - The key (`XF86PowerOff`) is grabbed from the compositor through
//!   `mx_accelerators_v1`. Grabs are per key, so the shell keeps grabbing
//!   its own (the volume keys) beside this. Once the compositor confirms
//!   the grab, a `handle-power-key` block inhibitor has logind stop
//!   handling the key itself; without the grab, logind keeps it.
//! - With the screen off the compositor passes on nothing but grabbed keys
//!   (see [`crate::screen`]), so the press is what turns it on.
//! - The press that wakes the system, or one while it goes to sleep, is
//!   told to the policy as waking. Drivers that report the press that woke
//!   the system (the Comet's) deliver it as userspace thaws, and logind's
//!   `PrepareForSleep(false)` comes about as soon: the two reach us in
//!   either order, tens of ms apart, and resuming may have turned the
//!   screen on already ([`crate::rest`]). So which is the wake press goes
//!   by when it happened, not when it arrives: one stamped before the
//!   system was back. `mx_accelerators_v1` stamps a press with
//!   `CLOCK_MONOTONIC` in ms, when the device reported it; ours is read on
//!   `PrepareForSleep(false)`. Drivers that don't report it (the RP6's)
//!   leave nothing to tell apart.
//! - The compositor repeats a held grabbed key; only the first press until
//!   its release counts. A release without a press does nothing.

use app::prelude::*;
use logind::{Inhibit, InhibitMode, Inhibitor, PrepareForSleep, TakeInhibitor};
use ring::prelude::*;
use wayland::prelude::*;

use crate::events::PowerMenuRequested;
use crate::policy::{self, Press};
use crate::rest::rest;
use crate::screen;
use crate::settings::Settings;

const POWER: &str = "XF86PowerOff";

/// The key is ours: logind leaves it alone.
const POWER_KEY: Inhibitor = Inhibitor {
    what: Inhibit::HandlePowerKey,
    mode: InhibitMode::Block,
    why: "mxpowerd handles the power key",
};

/// Where the system is in sleeping, to tell the press that wakes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Awake,
    /// Between `PrepareForSleep(true)` and `(false)`.
    Asleep,
    /// Back since this ms of `CLOCK_MONOTONIC`, until a press from after it.
    Back(u32),
}
impl Resource for Phase {}

/// The key, from a press to its release.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PowerKey {
    #[default]
    Up,
    /// Waiting: its release rests, unless its long press timeout comes
    /// first.
    Release(Token),
    /// The press did its part, turning the screen on or, held long enough,
    /// asking for the power menu: its release does nothing.
    Spent,
}
impl Resource for PowerKey {}

struct Grab {
    accelerators: MxAcceleratorsV1,
    /// The key's action id, once granted.
    action: Option<u32>,
}
impl Resource for Grab {}

/// Install after `ScreenModule`, logind's `SessionModule` and
/// `PolicyModule`, with [`Settings`] inserted.
pub struct KeyModule;

impl Module for KeyModule {
    fn install(self, app: &mut App) {
        app.init_resource::<Phase>()
            .system(|app: &mut App, e: &PrepareForSleep| {
                *app.resource_mut::<Phase>() = if e.0 {
                    Phase::Asleep
                } else {
                    Phase::Back(monotonic_ms())
                };
            });
        let accelerators = {
            let (globals, mut wl) = app.query::<(Res<Globals>, ResMut<Wayland>)>();
            globals.bind_if_offered::<MxAcceleratorsV1>(&mut wl, 1)
        };
        let Some(accelerators) = accelerators else {
            eprintln!("mxpowerd: no mx_accelerators_v1: logind keeps the power key");
            return;
        };
        accelerators.grab(&mut app.resource_mut::<Wayland>(), POWER);
        app.insert_resource(Grab {
            accelerators,
            action: None,
        });
        app.init_resource::<PowerKey>()
            .system(on_accelerators)
            .system(on_timeout);
    }
}

fn on_accelerators(app: &mut App, e: &MxAcceleratorsV1Event) {
    use MxAcceleratorsV1Event as E;
    let grab = app.resource::<Grab>();
    let ours = |id: u32| grab.action == Some(id);
    match e {
        E::Grabbed {
            accelerators,
            accelerator,
            action_id,
        } if *accelerators == grab.accelerators && accelerator == POWER => {
            app.resource_mut::<Grab>().action = Some(*action_id);
            app.signal(TakeInhibitor(POWER_KEY));
        }
        E::GrabFailed {
            accelerators,
            accelerator,
            error,
        } if *accelerators == grab.accelerators && accelerator == POWER => {
            eprintln!(
                "mxpowerd: grabbing the power key failed ({}): logind keeps it",
                u32::from(*error)
            );
        }
        E::Pressed {
            accelerators,
            action_id,
            time,
        } if *accelerators == grab.accelerators && ours(*action_id) => pressed(app, *time),
        E::Released {
            accelerators,
            action_id,
            ..
        } if *accelerators == grab.accelerators && ours(*action_id) => released(app),
        _ => {}
    }
}

fn pressed(app: &mut App, timestamp: u32) {
    if *app.resource::<PowerKey>() != PowerKey::Up {
        // A repeat.
        return;
    }
    let waking = wakes(&mut app.resource_mut::<Phase>(), timestamp);
    let decided = policy::press(app.resource::<Settings>(), &policy::state(app), waking);
    match decided {
        Press::TurnOn => {
            screen::turn_on(app);
            *app.resource_mut::<PowerKey>() = PowerKey::Spent;
        }
        Press::AwaitRelease => {
            let hold = app.resource::<Settings>().long_press;
            let token = app.resource_mut::<Ring>().timeout(hold);
            *app.resource_mut::<PowerKey>() = PowerKey::Release(token);
        }
    }
}

fn released(app: &mut App) {
    let key = std::mem::take(&mut *app.resource_mut::<PowerKey>());
    let PowerKey::Release(hold) = key else {
        return;
    };
    app.resource_mut::<Ring>().abandon(hold);
    let decided = policy::key(app.resource::<Settings>(), &policy::state(app));
    rest(app, decided);
}

/// Whether a press at `at` (ms) comes while the system sleeps or wakes.
fn wakes(phase: &mut Phase, at: u32) -> bool {
    match *phase {
        Phase::Asleep => true,
        Phase::Back(back) if before(at, back) => true,
        Phase::Back(_) => {
            // Every press from here on is later.
            *phase = Phase::Awake;
            false
        }
        Phase::Awake => false,
    }
}

/// Whether ms timestamp `a` is no later than `b`, across the u32 wrap.
fn before(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 <= 0
}

/// Now, in ms of `CLOCK_MONOTONIC`, cut to a u32 as the key timestamps are.
fn monotonic_ms() -> u32 {
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    (ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000) as u32
}

/// The key is still held at its long press: ask for the power menu.
fn on_timeout(app: &mut App, e: &IoEvent) {
    {
        let (mut key, mut ring) = app.query::<(ResMut<PowerKey>, ResMut<Ring>)>();
        if *key != PowerKey::Release(e.token) {
            return;
        }
        *key = PowerKey::Spent;
        ring.finish(e.token);
    }
    app.signal(PowerMenuRequested);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn before_holds_across_the_wrap() {
        assert!(before(5, 10));
        assert!(before(10, 10));
        assert!(!before(11, 10));
        assert!(before(u32::MAX - 5, 10));
        assert!(!before(10, u32::MAX - 5));
    }

    #[test]
    fn any_press_while_asleep_wakes() {
        assert!(wakes(&mut Phase::Asleep, 1000));
    }

    #[test]
    fn a_press_from_before_the_system_was_back_wakes() {
        let mut phase = Phase::Back(1000);
        assert!(wakes(&mut phase, 990));
        assert_eq!(phase, Phase::Back(1000));
    }

    #[test]
    fn a_later_press_does_not_and_ends_the_check() {
        let mut phase = Phase::Back(1000);
        assert!(!wakes(&mut phase, 1010));
        assert_eq!(phase, Phase::Awake);
        assert!(!wakes(&mut phase, 990));
    }
}
