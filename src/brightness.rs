//! Dimming through mxbrightnessd: [`SetDimmed`] calls its `Dim` or
//! `Undim`, once per change. The level stays; mxbrightnessd only lowers the
//! backlight, until we undim or leave the bus. A daemon that starts (again)
//! while we are dimmed is asked again.
//!
//! Without mxbrightnessd, nothing dims: the screen stays as it is.

use app::prelude::*;
use dbus::prelude::*;

use crate::events::SetDimmed;

const BRIGHTNESS: &str = "org.mechanix.Brightness";
const PATH: &str = "/org/mechanix/Brightness";
const INTERFACE: &str = "org.mechanix.Brightness";

struct Brightness {
    /// Dimmed, as last asked.
    dimmed: bool,
    /// Who owns mxbrightnessd's name.
    owner: OwnerWatch,
}
impl Resource for Brightness {}

/// Install after `DBusModule::new().session()`.
pub struct BrightnessModule;

impl Module for BrightnessModule {
    fn install(self, app: &mut App) {
        let owner = app.resource_mut::<DBus>().session().watch_owner(BRIGHTNESS);
        app.insert_resource(Brightness {
            dimmed: false,
            owner,
        });
        app.system(|app, e: &SetDimmed| {
            if std::mem::replace(&mut app.resource_mut::<Brightness>().dimmed, e.0) != e.0 {
                call(app, e.0);
            }
        })
        .system(on_owner_changed);
    }
}

fn call(app: &mut App, dim: bool) {
    let method = if dim { "Dim" } else { "Undim" };
    app.resource_mut::<DBus>()
        .session()
        .send_no_reply(MethodCall::new(BRIGHTNESS, PATH, INTERFACE, method));
}

/// A new daemon holds no dim of ours.
fn on_owner_changed(app: &mut App, e: &OwnerChanged) {
    let brightness = app.resource::<Brightness>();
    if e.watch == brightness.owner && brightness.dimmed && e.owner.is_some() {
        call(app, true);
    }
}
