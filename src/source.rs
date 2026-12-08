//! Battery or AC, as UPower's `OnBattery` says, as [`PowerSource`], whose
//! changes are [`OnChanged<PowerSource>`]. The policy picks its idle
//! profile by it.
//!
//! Without UPower, the device counts as on battery: the stricter profile.

use app::prelude::*;
use dbus::prelude::*;

const UPOWER: &str = "org.freedesktop.UPower";
const PATH: &str = "/org/freedesktop/UPower";
const INTERFACE: &str = "org.freedesktop.UPower";

/// Where the device's power comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerSource {
    pub on_battery: bool,
}
impl Resource for PowerSource {}

impl Default for PowerSource {
    fn default() -> Self {
        PowerSource { on_battery: true }
    }
}

struct Source {
    properties: MatchId,
    read: Option<CallId>,
}
impl Resource for Source {}

/// Install after `DBusModule::new().system()`.
pub struct SourceModule;

impl Module for SourceModule {
    fn install(self, app: &mut App) {
        let (properties, read) = {
            let mut dbus = app.resource_mut::<DBus>();
            let mut bus = dbus.system();
            let properties = bus.watch_properties(UPOWER, PATH, INTERFACE);
            let read = bus.object(UPOWER, PATH).get_all(INTERFACE);
            (properties, read)
        };
        app.init_resource::<PowerSource>();
        app.insert_resource(Source {
            properties,
            read: Some(read),
        });
        app.system(on_reply).system(on_signal);
    }
}

/// Take `properties`' `OnBattery`, if there and changed.
fn update(app: &mut App, properties: &PropMap) {
    let Some(Ok(on_battery)) = properties.get_as::<bool>("OnBattery") else {
        return;
    };
    if app.resource::<PowerSource>().on_battery != on_battery {
        app.resource_mut::<PowerSource>().on_battery = on_battery;
    }
}

fn on_reply(app: &mut App, e: &MethodReply) {
    if app.resource::<Source>().read != Some(e.call) {
        return;
    }
    app.resource_mut::<Source>().read = None;
    match e.result.as_ref().map(|msg| msg.body::<(PropMap,)>()) {
        Ok(Ok((properties,))) => update(app, &properties),
        _ => eprintln!("mxpowerd: no UPower: counting as on battery"),
    }
}

fn on_signal(app: &mut App, e: &SignalReceived) {
    if e.bus != BusId::System || !e.matches.contains(&app.resource::<Source>().properties) {
        return;
    }
    if let Ok((_, changed, _)) = PropertiesChanged::parse(&e.msg) {
        update(app, &changed);
    }
}
