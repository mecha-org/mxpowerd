//! The user's power settings, kept in the `org.mechanix.power` mxconfig
//! namespace and followed live:
//!
//! - `screen.timeout`: how long without input before the screen goes off.
//!   It is [`Profile::blank_after`](crate::settings::Profile::blank_after)
//!   on battery and on AC; the dim before it and the lock after follow from
//!   it ([`crate::policy`]). A change applies at once, or from the next
//!   input if the screen is already idle.
//! - `screen.keep_awake`: the user's keep-awake, kept across restarts and
//!   reboots. Once the namespace opens, a saved keep-awake applies
//!   ([`SetKeepAwake`]). From then on each change to [`KeepAwake::user`],
//!   from quick settings over the service, is written, and an edit to the
//!   key from anywhere else applies. The two only act on a difference, so
//!   a write coming back as a change does nothing.
//!
//! If the namespace fails to open, the defaults stand and keep-awake isn't
//! saved.

use std::time::Duration;

use app::prelude::*;
use config::mxconfig::{Edit, Event, Value};
use config::prelude::*;

use crate::events::SetKeepAwake;
use crate::inhibit::KeepAwake;
use crate::settings::Settings;

mod schema {
    use config::mxconfig;

    mxconfig::client!("schema/org.mechanix.power.toml");
}

use schema::PowerSettings;
use schema::power_settings::Change;

const KEEP_AWAKE: &str = "screen.keep_awake";
/// The timeout's bounds, as the schema has them: a value past them (from
/// a file edited by hand) is held to them.
const TIMEOUT_MIN: i64 = 10;
const TIMEOUT_MAX: i64 = 1800;

/// `None` until the namespace opens, and if it fails to or detaches.
#[derive(Default)]
struct Saved {
    config: Option<PowerSettings>,
    /// Last observed `KeepAwake::user` so app `holds` changes don't re-write.
    last_user: bool,
}
impl Resource for Saved {}

/// Install after `RingModule`, `ConfigModule` and `InhibitModule`, with
/// [`Settings`] inserted.
pub struct PersistModule;

impl Module for PersistModule {
    /// # Panics
    ///
    /// If `ConfigModule` is not installed.
    fn install(self, app: &mut App) {
        app.resource_mut::<Config>().request::<PowerSettings>();
        app.init_resource::<Saved>()
            .system(on_config)
            .system(|app, _: &OnChanged<KeepAwake>| save(app));
    }
}

fn on_config(app: &mut App, ConfigEvent(event): &ConfigEvent<PowerSettings>) {
    match event {
        Event::Opened(config) => {
            app.resource_mut::<Saved>().config = Some(config.clone());
            let screen = config.screen();
            apply_timeout(app, screen.timeout());
            apply_keep_awake(app, screen.keep_awake());
        }
        Event::Changed(change) => match change {
            Change::ScreenTimeout(secs) => apply_timeout(app, *secs),
            Change::ScreenKeepAwake(on) => apply_keep_awake(app, *on),
        },
        Event::OpenFailed(e) => {
            eprintln!("mxpowerd: settings did not open, the defaults stand: {e}");
        }
        Event::Diagnosed(diagnostics) => {
            for diagnostic in diagnostics {
                eprintln!("mxpowerd: settings: {diagnostic}");
            }
        }
        Event::WriteFailed { error, .. } => {
            eprintln!("mxpowerd: settings: keep-awake not saved: {error}");
        }
        Event::Detached(cause) => {
            app.resource_mut::<Saved>().config = None;
            eprintln!("mxpowerd: settings: no longer followed: {cause:?}");
        }
        _ => {}
    }
}

fn apply_timeout(app: &mut App, secs: i64) {
    let timeout = Duration::from_secs(secs.clamp(TIMEOUT_MIN, TIMEOUT_MAX) as u64);
    let differs = {
        let s = app.resource::<Settings>();
        [&s.battery, &s.ac]
            .iter()
            .any(|p| p.blank_after != Some(timeout))
    };
    if differs {
        let mut s = app.resource_mut::<Settings>();
        s.battery.blank_after = Some(timeout);
        s.ac.blank_after = Some(timeout);
    }
}

fn apply_keep_awake(app: &mut App, on: bool) {
    app.resource_mut::<Saved>().last_user = on;
    if app.resource::<KeepAwake>().user != on {
        app.signal(SetKeepAwake(on));
    }
}

/// The user's keep-awake is written, if it changed and differs from the saved one.
fn save(app: &mut App) {
    let on = app.resource::<KeepAwake>().user;
    let config = {
        let mut saved = app.resource_mut::<Saved>();
        if saved.last_user == on {
            return;
        }
        saved.last_user = on;
        saved.config.clone()
    };
    let Some(config) = config else {
        return;
    };
    if config.screen().keep_awake() == on {
        return;
    }
    config
        .settings()
        .write(&[Edit::set(KEEP_AWAKE, Value::Boolean(on))]);
}
