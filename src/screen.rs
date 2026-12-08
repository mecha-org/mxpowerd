//! The screen's power: every output on or off, through mecha-wayland's
//! [`OutputPower`]. The screen is off when every output the compositor has
//! reported on is off.
//!
//! - The screen's [`Power`] follows the compositor's reports and what was
//!   asked of it. Asked off, it counts as off at once: a power key pressed
//!   before the compositor answers wakes it, rather than counting as a
//!   press on a screen that is on. Each change the compositor reports goes
//!   out as [`ScreenPowered`].
//! - With every output off, the compositor delivers no input and counts
//!   none as activity, so nothing but the power key ([`crate::key`]) and
//!   waking from sleep ([`crate::rest`]) turn them back on.
//!
//! Without the global, the screen is always on.

use app::prelude::*;
use wayland::prelude::*;

/// The screen went on (`true`) or off, as the compositor reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenPowered(pub bool);
impl Signal for ScreenPowered {}

/// The screen's power: what the compositor last reported, and whether the
/// other was asked for since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Power {
    On,
    /// Asked off; the compositor still reports it on.
    TurningOff,
    Off,
    /// Asked on; the compositor still reports it off.
    TurningOn,
}

impl Power {
    /// What the compositor last reported.
    fn reported_off(self) -> bool {
        matches!(self, Power::Off | Power::TurningOn)
    }

    /// The compositor reports every output off, or not. A report against
    /// what was asked was sent before the ask, and the ask stands.
    fn report(self, off: bool) -> Power {
        match (self, off) {
            (Power::TurningOn, true) | (Power::TurningOff, false) => self,
            (_, true) => Power::Off,
            (_, false) => Power::On,
        }
    }

    /// Asked off (`true`) or on.
    fn ask(self, off: bool) -> Power {
        match (self, off) {
            (Power::Off, true) => Power::Off,
            (_, true) => Power::TurningOff,
            (Power::On, false) => Power::On,
            (_, false) => Power::TurningOn,
        }
    }
}

struct Screen {
    power: Power,
}
impl Resource for Screen {}

/// Install after `WaylandModule`; brings in `OutputPowerModule`.
pub struct ScreenModule;

impl Module for ScreenModule {
    fn install(self, app: &mut App) {
        app.add_module(OutputPowerModule);
        if !app.resource::<OutputPower>().is_available() {
            eprintln!("mxpowerd: no zwlr_output_power_manager_v1: the screen never turns off");
        }
        let power = if every_output_off(app) {
            Power::Off
        } else {
            Power::On
        };
        app.insert_resource(Screen { power });
        app.system(|app, _: &OutputPowerChanged| report(app))
            .system(|app, _: &OutputRemoved| report(app));
    }
}

/// Every output the compositor has reported on is off, and it has
/// reported on one.
fn every_output_off(app: &App) -> bool {
    let power = app.resource::<OutputPower>();
    let mut reported = app
        .resource::<Outputs>()
        .iter()
        .filter_map(|o| power.is_on(o))
        .peekable();
    reported.peek().is_some() && reported.all(|on| !on)
}

/// Whether the screen is off, or asked to be.
pub fn is_off(app: &App) -> bool {
    matches!(
        app.resource::<Screen>().power,
        Power::Off | Power::TurningOff
    )
}

/// Turn every output off.
pub fn turn_off(app: &mut App) {
    set(app, true);
}

/// Turn every output on.
pub fn turn_on(app: &mut App) {
    set(app, false);
}

fn set(app: &mut App, off: bool) {
    if !app.resource::<OutputPower>().is_available() {
        return;
    }
    let outputs: Vec<WlOutput> = app.resource::<Outputs>().iter().collect();
    for output in outputs {
        set_output_power(app, output, !off);
    }
    let mut screen = app.resource_mut::<Screen>();
    screen.power = screen.power.ask(off);
}

/// The compositor reported an output's power, or one went: tell if the
/// screen's changed.
fn report(app: &mut App) {
    let off = every_output_off(app);
    let (was, now) = {
        let mut screen = app.resource_mut::<Screen>();
        let was = screen.power;
        screen.power = was.report(off);
        (was.reported_off(), screen.power.reported_off())
    };
    if was != now {
        app.signal(ScreenPowered(!now));
    }
}

#[cfg(test)]
mod tests {
    use super::Power::{self, *};

    #[test]
    fn an_ask_waits_for_the_compositor_to_say() {
        assert_eq!(On.ask(true), TurningOff);
        assert_eq!(TurningOff.report(false), TurningOff, "said before the ask");
        assert_eq!(TurningOff.report(true), Off);
        assert_eq!(Off.ask(false), TurningOn);
        assert_eq!(TurningOn.report(true), TurningOn, "said before the ask");
        assert_eq!(TurningOn.report(false), On);
    }

    #[test]
    fn asked_back_before_the_compositor_said() {
        // Off, then on at once: the off's report doesn't count.
        let p = On.ask(true).ask(false);
        assert_eq!(p, TurningOn);
        assert_eq!(p.report(true), TurningOn);
        assert_eq!(p.report(true).report(false), On);
    }

    #[test]
    fn what_someone_else_does_is_taken_as_said() {
        assert_eq!(On.report(true), Off);
        assert_eq!(Off.report(false), On);
        assert!(Power::Off.reported_off() && TurningOn.reported_off());
        assert!(!On.reported_off() && !TurningOff.reported_off());
    }
}
