//! Every power decision, as pure functions of the device's [`State`] and
//! the [`Settings`]. The modules that act (idle, the key, resume) ask here
//! and do what it says, so a change of policy is a change here, with its
//! test.
//!
//! [`State`] is the policy's every input. [`PolicyModule`] follows them
//! and raises [`StateChanged`] whenever the state does, so a new input is
//! added here alone: to [`State`], [`state`] and the module's systems.

use std::time::Duration;

use app::prelude::*;
use logind::{LockedHintChanged, Session};

use crate::inhibit::KeepAwake;
use crate::screen::{self, ScreenPowered};
use crate::settings::{PowerKeyAction, Profile, Settings};
use crate::source::PowerSource;

/// What the policy decides from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    pub locked: bool,
    pub screen_on: bool,
    pub on_battery: bool,
    /// The user keeps the screen on, from quick settings.
    pub user_holds_screen: bool,
    /// An app keeps the screen on (`org.freedesktop.ScreenSaver`).
    pub apps_hold_screen: bool,
    /// An app keeps the system running
    /// (`org.freedesktop.PowerManagement.Inhibit`).
    pub apps_hold_system: bool,
}

/// The state changed, from `was` to `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateChanged {
    pub was: State,
    pub now: State,
}
impl Signal for StateChanged {}

/// How the device rests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rest {
    /// Lock the session (through logind; the shell's lock screen answers).
    pub lock: bool,
    pub screen_off: bool,
    pub suspend: bool,
}

impl Rest {
    /// Lock and turn the screen off; the system stays up.
    pub const BLANK: Rest = Rest {
        lock: true,
        screen_off: true,
        suspend: false,
    };
}

/// [`Rest::BLANK`], locking only a session that isn't locked already.
fn blank(s: &State) -> Rest {
    Rest {
        lock: !s.locked,
        ..Rest::BLANK
    }
}

/// What a press of the power key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// Turn the screen on; its release does nothing more.
    TurnOn,
    /// Wait: the release rests ([`key`]), a hold of
    /// [`Settings::long_press`] asks for the power menu.
    AwaitRelease,
}

fn profile<'a>(settings: &'a Settings, s: &State) -> &'a Profile {
    if s.on_battery {
        &settings.battery
    } else {
        &settings.ac
    }
}

/// Sleep, as far as the device does.
fn sleep(settings: &Settings, s: &State) -> Rest {
    Rest {
        suspend: settings.suspend,
        ..blank(s)
    }
}

/// When the screen goes off without input; `None` never. A hold on the
/// screen keeps it on only while it is on: once off anyway (the power
/// key), there is nothing to keep.
pub fn idle_timeout(settings: &Settings, s: &State) -> Option<Duration> {
    if s.screen_on && (s.user_holds_screen || s.apps_hold_screen) {
        return None;
    }
    let profile = profile(settings, s);
    if s.locked {
        profile.blank_after_locked
    } else {
        profile.blank_after
    }
}

/// When the screen dims: [`dim_before`] the timeout, unlocked only (the
/// locked timeout is short); `None` never.
pub fn dim_after(settings: &Settings, s: &State) -> Option<Duration> {
    if s.locked {
        return None;
    }
    idle_timeout(settings, s).map(|t| t - dim_before(t))
}

/// How long after the screen went off for being idle idle ends (the
/// session locks); `None` at once, as when locked already.
pub fn lock_grace(settings: &Settings, s: &State) -> Option<Duration> {
    if s.locked {
        return None;
    }
    Some(profile(settings, s).lock_after).filter(|grace| !grace.is_zero())
}

/// Idle's end: sleep, unless the profile doesn't, or an app keeps the
/// system running.
pub fn idle_end(settings: &Settings, s: &State) -> Rest {
    if !profile(settings, s).sleep_when_idle || s.apps_hold_system {
        blank(s)
    } else {
        sleep(settings, s)
    }
}

/// After idle's end (`ended`: idle ran its course, and the device rested as
/// [`idle_end`] said then), with the screen still off: rest again if idle's
/// end would now suspend where it only blanked (the last app keeping the
/// system running let go). Idle keeps `ended`: it is its own course, not
/// a state others change.
pub fn rest_again(settings: &Settings, s: &State, ended: bool) -> Option<Rest> {
    if !ended || s.screen_on || !s.locked {
        return None;
    }
    let rest = idle_end(settings, s);
    rest.suspend.then_some(rest)
}

/// A press of the power key; `waking` if it is the press that wakes the
/// system (see [`crate::key`]).
pub fn press(_settings: &Settings, s: &State, waking: bool) -> Press {
    if waking || !s.screen_on {
        Press::TurnOn
    } else {
        Press::AwaitRelease
    }
}

/// The power key pressed and released with the screen on. Asked for, so an
/// app's hold doesn't stop it; logind's own inhibitors still can.
pub fn key(settings: &Settings, s: &State) -> Rest {
    match settings.power_key {
        PowerKeyAction::TurnOffScreen => blank(s),
        PowerKeyAction::Sleep => sleep(settings, s),
    }
}

/// Back from sleep: whether the screen comes on. Always, for now; a wake
/// nobody asked for (a timer, the modem) could leave it off.
pub fn screen_on_resume(_settings: &Settings, _s: &State) -> bool {
    true
}

/// How long before the timeout `blank` the screen dims: Android's
/// `min(7 s, blank / 5)`.
pub fn dim_before(blank: Duration) -> Duration {
    (blank / 5).min(Duration::from_secs(7))
}

/// The session is locked, as its `LockedHint` says; never without logind.
pub fn is_locked(app: &App) -> bool {
    app.has_resource::<Session>() && app.resource::<Session>().locked()
}

/// The device's state now.
pub fn state(app: &App) -> State {
    let keep_awake = app.resource::<KeepAwake>();
    State {
        locked: is_locked(app),
        screen_on: !screen::is_off(app),
        on_battery: app.resource::<PowerSource>().on_battery,
        user_holds_screen: keep_awake.user,
        apps_hold_screen: keep_awake.apps_hold_screen(),
        apps_hold_system: keep_awake.apps_hold_system(),
    }
}

/// The state as last told.
struct Last(State);
impl Resource for Last {}

/// Follows the policy's inputs and raises [`StateChanged`]. Install after
/// every module [`state`] reads from.
pub struct PolicyModule;

impl Module for PolicyModule {
    fn install(self, app: &mut App) {
        let now = state(app);
        app.insert_resource(Last(now));
        app.system(|app, _: &LockedHintChanged| follow(app))
            .system(|app, _: &ScreenPowered| follow(app))
            .system(|app, _: &OnChanged<PowerSource>| follow(app))
            .system(|app, _: &OnChanged<KeepAwake>| follow(app));
    }
}

/// An input changed: say how the state did, if it did.
pub fn follow(app: &mut App) {
    let now = state(app);
    let was = std::mem::replace(&mut app.resource_mut::<Last>().0, now);
    if was != now {
        app.signal(StateChanged { was, now });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    fn settings() -> Settings {
        Settings {
            suspend: true,
            ..Settings::default()
        }
    }

    fn awake() -> State {
        State {
            screen_on: true,
            on_battery: true,
            ..State::default()
        }
    }

    fn locked() -> State {
        State {
            locked: true,
            ..awake()
        }
    }

    const SLEEP: Rest = Rest {
        suspend: true,
        ..Rest::BLANK
    };

    #[test]
    fn a_screen_hold_counts_only_while_the_screen_is_on() {
        for held in [
            State {
                user_holds_screen: true,
                ..awake()
            },
            State {
                apps_hold_screen: true,
                ..awake()
            },
        ] {
            assert_eq!(idle_timeout(&settings(), &held), None);
            let dark = State {
                screen_on: false,
                locked: true,
                ..held
            };
            assert_eq!(idle_timeout(&settings(), &dark), Some(S(10)));
        }
    }

    #[test]
    fn it_dims_before_the_timeout_unlocked_only() {
        assert_eq!(dim_after(&settings(), &awake()), Some(S(53)));
        assert_eq!(dim_after(&settings(), &locked()), None);
        assert_eq!(dim_before(S(10)), S(2));
        assert_eq!(dim_before(S(600)), S(7));
    }

    #[test]
    fn it_locks_after_the_grace_or_at_once_when_locked() {
        assert_eq!(lock_grace(&settings(), &awake()), Some(S(5)));
        assert_eq!(lock_grace(&settings(), &locked()), None);
        let mut at_once = settings();
        at_once.battery.lock_after = Duration::ZERO;
        assert_eq!(lock_grace(&at_once, &awake()), None);
    }

    #[test]
    fn idle_sleeps_unless_the_system_is_held() {
        assert_eq!(idle_end(&settings(), &awake()), SLEEP);
        let held = State {
            apps_hold_system: true,
            ..awake()
        };
        assert_eq!(idle_end(&settings(), &held), Rest::BLANK);
    }

    #[test]
    fn a_locked_session_is_not_locked_again() {
        let again = |r: Rest| Rest { lock: false, ..r };
        assert_eq!(idle_end(&settings(), &locked()), again(SLEEP));
        assert_eq!(key(&settings(), &locked()), again(Rest::BLANK));
    }

    #[test]
    fn letting_go_of_the_system_sleeps_a_device_idle_only_blanked() {
        let dark = State {
            screen_on: false,
            ..locked()
        };
        assert_eq!(
            rest_again(&settings(), &dark, true),
            Some(Rest {
                lock: false,
                ..SLEEP
            })
        );
        assert_eq!(rest_again(&settings(), &dark, false), None, "not ended");
        let held = State {
            apps_hold_system: true,
            ..dark
        };
        assert_eq!(rest_again(&settings(), &held, true), None);
        let lit = State {
            screen_on: true,
            ..dark
        };
        assert_eq!(rest_again(&settings(), &lit, true), None);
    }

    #[test]
    fn a_press_turns_a_dark_screen_on_or_waits_for_its_release() {
        assert_eq!(press(&settings(), &awake(), false), Press::AwaitRelease);
        assert_eq!(press(&settings(), &awake(), true), Press::TurnOn);
        let dark = State {
            screen_on: false,
            ..awake()
        };
        assert_eq!(press(&settings(), &dark, false), Press::TurnOn);
    }

    #[test]
    fn the_key_is_not_stopped_by_holds() {
        let held = State {
            apps_hold_system: true,
            ..awake()
        };
        let mut s = settings();
        assert_eq!(key(&s, &held), Rest::BLANK);
        s.power_key = PowerKeyAction::Sleep;
        assert_eq!(key(&s, &held), SLEEP);
    }

    #[test]
    fn without_suspend_sleep_only_blanks() {
        let mut s = settings();
        s.suspend = false;
        s.power_key = PowerKeyAction::Sleep;
        assert_eq!(key(&s, &awake()), Rest::BLANK);
        assert_eq!(idle_end(&s, &awake()), Rest::BLANK);
    }

    #[test]
    fn each_power_source_has_its_profile() {
        let mut s = settings();
        s.ac.blank_after = Some(S(300));
        s.ac.sleep_when_idle = false;
        let on_ac = State {
            on_battery: false,
            ..awake()
        };
        assert_eq!(idle_timeout(&s, &on_ac), Some(S(300)));
        assert_eq!(idle_end(&s, &on_ac), Rest::BLANK);
        assert_eq!(idle_timeout(&s, &awake()), Some(S(60)));
    }
}
