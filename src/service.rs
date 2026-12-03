//! The `org.mechanix.Power` service on the session bus, at
//! `/org/mechanix/Power`, interface `org.mechanix.Power`:
//!
//! - `KeepAwake` (`b`, read-write): the user keeps the screen on, from
//!   quick settings. A `Set` becomes [`SetKeepAwake`]; the property changes
//!   when [`KeepAwake`] does.
//! - `Holders` (`a(sss)`, read): every app's inhibit, as (kind, app,
//!   reason), kind `screen` or `system` (see [`crate::inhibit`]), in the
//!   order they asked.
//! - `PowerMenuRequested`: the power key was held; the shell shows its
//!   power menu.
//!
//! Without the name the daemon has no purpose: it is asked for without
//! queueing, and failing to own it, or losing the session bus, stops the
//! daemon with a failure.

use app::prelude::*;
use dbus::prelude::*;
use ring::prelude::*;

use crate::events::{PowerMenuRequested, SetKeepAwake};
use crate::inhibit::KeepAwake;

/// `RequestName`'s answer when the name is now ours.
const PRIMARY_OWNER: u32 = 1;

pub const NAME: &str = "org.mechanix.Power";
pub const PATH: &str = "/org/mechanix/Power";
pub const INTERFACE: &str = "org.mechanix.Power";

const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";

struct Service {
    export: ExportId,
    /// Asking for the name.
    request: CallId,
}
impl Resource for Service {}

/// Install after `DBusModule::new().session()` and `InhibitModule`.
pub struct ServiceModule;

impl Module for ServiceModule {
    fn install(self, app: &mut App) {
        let spec = InterfaceSpec::new(INTERFACE)
            .property("KeepAwake", "b", Access::ReadWrite, Value::Bool(false))
            .property(
                "Holders",
                "a(sss)",
                Access::Read,
                holders(&KeepAwake::default()),
            )
            .signal("PowerMenuRequested", "");
        let (export, request) = {
            let mut dbus = app.resource_mut::<DBus>();
            let mut bus = dbus.session();
            let export = bus
                .export(PATH, spec)
                .expect("mxpowerd: export the power object");
            (export, bus.request_name(NAME, NameFlags::DO_NOT_QUEUE))
        };
        app.insert_resource(Service { export, request });
        app.system(on_name_reply)
            .system(on_disconnected)
            .system(on_set)
            .system(on_keep_awake)
            .system(|app, _: &PowerMenuRequested| {
                app.resource_mut::<DBus>().session().emit_signal(
                    PATH,
                    INTERFACE,
                    "PowerMenuRequested",
                    &(),
                );
            });
    }
}

fn on_name_reply(app: &mut App, e: &MethodReply) {
    if e.call != app.resource::<Service>().request {
        return;
    }
    let owned = match &e.result {
        Ok(msg) => matches!(msg.body::<(u32,)>(), Ok((PRIMARY_OWNER,))),
        Err(_) => false,
    };
    if !owned {
        eprintln!("mxpowerd: could not own {NAME}");
        app.signal(Stop::Failure);
    }
}

fn on_disconnected(app: &mut App, e: &BusDisconnected) {
    if e.bus == BusId::Session {
        eprintln!("mxpowerd: the session bus went away");
        app.signal(Stop::Failure);
    }
}

/// `Holders` for `keep_awake`.
fn holders(keep_awake: &KeepAwake) -> Value {
    Value::Array {
        elem: Signature::new("(sss)").expect("a struct signature"),
        items: keep_awake
            .holds
            .iter()
            .map(|h| {
                Value::Struct(vec![
                    Value::Str(h.kind.as_str().into()),
                    Value::Str(h.app.clone()),
                    Value::Str(h.reason.clone()),
                ])
            })
            .collect(),
    }
}

fn on_set(app: &mut App, e: &PropertySetRequested) {
    if e.export != app.resource::<Service>().export {
        return;
    }
    let on = match (e.name.as_str(), &e.value) {
        ("KeepAwake", Value::Bool(on)) => *on,
        _ => {
            let text = format!("{} cannot be {:?}", e.name, e.value);
            app.resource_mut::<DBus>()
                .reply_error(&e.call, INVALID_ARGS, &text);
            return;
        }
    };
    app.resource_mut::<DBus>().reply(&e.call, &());
    app.signal(SetKeepAwake(on));
}

fn on_keep_awake(app: &mut App, _: &OnChanged<KeepAwake>) {
    let export = app.resource::<Service>().export;
    let (user, holders) = {
        let keep_awake = app.resource::<KeepAwake>();
        (keep_awake.user, holders(keep_awake))
    };
    let mut dbus = app.resource_mut::<DBus>();
    let mut bus = dbus.session();
    // The library stores each value and sends nothing for an unchanged one.
    for (name, value) in [("KeepAwake", Value::Bool(user)), ("Holders", holders)] {
        bus.set_property_value(export, name, value)
            .expect("mxpowerd: a property of the power object");
    }
}
