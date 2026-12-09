use std::process::ExitCode;

use app::prelude::*;
use config::prelude::*;
use dbus::prelude::*;
use logind::SessionModule;
use mxpowerd::brightness::BrightnessModule;
use mxpowerd::idle::IdleModule;
use mxpowerd::inhibit::InhibitModule;
use mxpowerd::key::KeyModule;
use mxpowerd::persist::PersistModule;
use mxpowerd::policy::PolicyModule;
use mxpowerd::rest::RestModule;
use mxpowerd::screen::ScreenModule;
use mxpowerd::service::ServiceModule;
use mxpowerd::settings::Settings;
use mxpowerd::source::SourceModule;
use ring::prelude::*;
use wayland::prelude::*;

fn main() -> ExitCode {
    let mut app = App::new();
    app.insert_resource(Settings::from_env());
    app.add_module(RingModule::default())
        .add_module(DBusModule::new().system().session())
        .add_module(WaylandModule::new().bind::<WlSeat>())
        .add_module(ConfigModule::new())
        // The policy's inputs.
        .add_module(SessionModule::default())
        .add_module(SourceModule)
        .add_module(InhibitModule)
        .add_module(PersistModule)
        .add_module(ScreenModule)
        // What acts on its decisions.
        .add_module(ServiceModule)
        .add_module(BrightnessModule)
        .add_module(RestModule)
        .add_module(KeyModule)
        .add_module(IdleModule)
        .add_module(PolicyModule);
    app.run()
}
