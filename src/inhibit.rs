//! Who keeps the device awake, which [`KeepAwake`] holds, and whose changes
//! are [`OnChanged<KeepAwake>`]:
//!
//! - The user keeps the screen on with [`SetKeepAwake`], from quick
//!   settings (through [`crate::service`]).
//! - Apps that keep the screen on (video players, presentations) ask over
//!   `org.freedesktop.ScreenSaver`, at both paths apps call:
//!   `/org/freedesktop/ScreenSaver` and `/ScreenSaver`. Its `GetActive` and
//!   `ActiveChanged` say whether the session is locked.
//! - Apps that keep the system running but let the screen go off
//!   (downloads, music) ask over `org.freedesktop.PowerManagement.Inhibit`,
//!   at `/org/freedesktop/PowerManagement/Inhibit`.
//! - `Inhibit` returns a cookie; `UnInhibit` with it lets go, and so does
//!   the app leaving the bus, watched for each app holding anything.
//!   Cookies are shared between both interfaces.
//!
//! What the holds mean is the policy's ([`crate::policy`]). Sandboxed apps
//! ask through the portal, which needs a backend: not served yet.

use app::prelude::*;
use dbus::prelude::*;
use logind::LockedHintChanged;

use crate::events::SetKeepAwake;
use crate::policy::is_locked;

const SCREEN_SAVER: &str = "org.freedesktop.ScreenSaver";
const SCREEN_SAVER_PATHS: [&str; 2] = ["/org/freedesktop/ScreenSaver", "/ScreenSaver"];
const POWER_MANAGEMENT: &str = "org.freedesktop.PowerManagement";
const POWER_MANAGEMENT_INTERFACE: &str = "org.freedesktop.PowerManagement.Inhibit";
const POWER_MANAGEMENT_PATH: &str = "/org/freedesktop/PowerManagement/Inhibit";

/// What a hold keeps awake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The screen (`org.freedesktop.ScreenSaver`).
    Screen,
    /// The system (`org.freedesktop.PowerManagement.Inhibit`).
    System,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Screen => "screen",
            Kind::System => "system",
        }
    }
}

/// One app's inhibit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    pub kind: Kind,
    /// The app's unique bus name.
    pub owner: String,
    /// The name it gave.
    pub app: String,
    pub reason: String,
    cookie: u32,
}

/// Who keeps the device awake.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeepAwake {
    /// The user keeps the screen on, from quick settings.
    pub user: bool,
    /// The apps' inhibits, in the order they asked.
    pub holds: Vec<Hold>,
}
impl Resource for KeepAwake {}

impl KeepAwake {
    /// An app keeps the screen on.
    pub fn apps_hold_screen(&self) -> bool {
        self.holds.iter().any(|h| h.kind == Kind::Screen)
    }

    /// An app keeps the system running.
    pub fn apps_hold_system(&self) -> bool {
        self.holds.iter().any(|h| h.kind == Kind::System)
    }
}

struct Inhibits {
    /// One export per ScreenSaver path.
    screen_saver: Vec<ExportId>,
    power_management: Option<ExportId>,
    next_cookie: u32,
    /// Each app holding anything, by unique name, watched for leaving the
    /// bus.
    watched: Vec<(String, OwnerWatch)>,
}
impl Resource for Inhibits {}

/// Install after `DBusModule::new().session()` and logind's
/// `SessionModule`.
pub struct InhibitModule;

impl Module for InhibitModule {
    fn install(self, app: &mut App) {
        let inhibit = |spec: InterfaceSpec| {
            spec.method("Inhibit", "ss", "u")
                .method("UnInhibit", "u", "")
        };
        let inhibits = {
            let mut dbus = app.resource_mut::<DBus>();
            let mut bus = dbus.session();
            let export = |bus: &mut Bus, path: &'static str, spec: InterfaceSpec| {
                bus.export(path, spec)
                    .inspect_err(|e| eprintln!("mxpowerd: exporting {path}: {e:?}"))
                    .ok()
            };
            let screen_saver = SCREEN_SAVER_PATHS
                .into_iter()
                .filter_map(|path| {
                    let spec = inhibit(InterfaceSpec::new(SCREEN_SAVER))
                        .method("GetActive", "", "b")
                        .signal("ActiveChanged", "b");
                    export(&mut bus, path, spec)
                })
                .collect();
            let power_management = export(
                &mut bus,
                POWER_MANAGEMENT_PATH,
                inhibit(InterfaceSpec::new(POWER_MANAGEMENT_INTERFACE))
                    .method("HasInhibit", "", "b")
                    .signal("HasInhibitChanged", "b"),
            );
            bus.request_name(SCREEN_SAVER, NameFlags::DO_NOT_QUEUE);
            bus.request_name(POWER_MANAGEMENT, NameFlags::DO_NOT_QUEUE);
            Inhibits {
                screen_saver,
                power_management,
                next_cookie: 1,
                watched: Vec::new(),
            }
        };
        app.insert_resource(inhibits);
        app.init_resource::<KeepAwake>()
            .system(on_call)
            .system(on_vanished)
            .system(|app, e: &LockedHintChanged| {
                let mut dbus = app.resource_mut::<DBus>();
                let mut bus = dbus.session();
                for path in SCREEN_SAVER_PATHS {
                    bus.emit_signal(path, SCREEN_SAVER, "ActiveChanged", &(e.0,));
                }
            })
            .system(|app, e: &SetKeepAwake| {
                if app.resource::<KeepAwake>().user != e.0 {
                    app.resource_mut::<KeepAwake>().user = e.0;
                }
            });
    }
}

fn on_call(app: &mut App, e: &MethodCallReceived) {
    let kind = {
        let inhibits = app.resource::<Inhibits>();
        if inhibits.screen_saver.contains(&e.export) {
            Kind::Screen
        } else if inhibits.power_management == Some(e.export) {
            Kind::System
        } else {
            return;
        }
    };
    match e.call.member().as_str() {
        "Inhibit" => {
            let Ok((name, reason)) = e.call.args::<(String, String)>() else {
                return;
            };
            let owner = e
                .call
                .sender()
                .map(|s| s.as_str().to_owned())
                .unwrap_or_default();
            let cookie = {
                let mut inhibits = app.resource_mut::<Inhibits>();
                let cookie = inhibits.next_cookie;
                inhibits.next_cookie = cookie.checked_add(1).unwrap_or(1);
                cookie
            };
            app.resource_mut::<DBus>().reply(&e.call, &(cookie,));
            watch(app, &owner);
            let system_was = app.resource::<KeepAwake>().apps_hold_system();
            app.resource_mut::<KeepAwake>().holds.push(Hold {
                kind,
                owner,
                app: name,
                reason,
                cookie,
            });
            system_changed(app, system_was);
        }
        "UnInhibit" => {
            let Ok((cookie,)) = e.call.args::<(u32,)>() else {
                return;
            };
            app.resource_mut::<DBus>().reply(&e.call, &());
            release(app, |h| h.cookie == cookie);
        }
        "GetActive" => {
            let active = is_locked(app);
            app.resource_mut::<DBus>().reply(&e.call, &(active,));
        }
        "HasInhibit" => {
            let held = app.resource::<KeepAwake>().apps_hold_system();
            app.resource_mut::<DBus>().reply(&e.call, &(held,));
        }
        _ => {}
    }
}

/// Watch `owner` leave the bus, if not yet. One that left before the
/// watch is in place is said gone at once, so its holds go too.
fn watch(app: &mut App, owner: &str) {
    if app
        .resource::<Inhibits>()
        .watched
        .iter()
        .any(|(o, _)| o == owner)
    {
        return;
    }
    let Ok(name) = BusName::new(owner) else {
        return;
    };
    let watch = app.resource_mut::<DBus>().session().watch_owner(name);
    app.resource_mut::<Inhibits>()
        .watched
        .push((owner.to_owned(), watch));
}

/// Drop the holds `which` picks, and stop watching apps left holding
/// nothing. Touches [`KeepAwake`] only if something goes.
fn release(app: &mut App, which: impl Fn(&Hold) -> bool) {
    if !app.resource::<KeepAwake>().holds.iter().any(&which) {
        return;
    }
    let system_was = app.resource::<KeepAwake>().apps_hold_system();
    app.resource_mut::<KeepAwake>().holds.retain(|h| !which(h));
    {
        let (mut inhibits, mut dbus, keep_awake) =
            app.query::<(ResMut<Inhibits>, ResMut<DBus>, Res<KeepAwake>)>();
        inhibits.watched.retain(|(owner, watch)| {
            let holding = keep_awake.holds.iter().any(|h| &h.owner == owner);
            if !holding {
                dbus.session().unwatch_owner(*watch);
            }
            holding
        });
    }
    system_changed(app, system_was);
}

/// An app holding something left the bus: its holds go with it.
fn on_vanished(app: &mut App, e: &OwnerChanged) {
    if e.owner.is_some() {
        return;
    }
    let owner = app
        .resource::<Inhibits>()
        .watched
        .iter()
        .find(|(_, watch)| *watch == e.watch)
        .map(|(owner, _)| owner.clone());
    if let Some(owner) = owner {
        release(app, |h| h.owner == owner);
    }
}

/// Say whether the system is held, if that changed from `was`.
fn system_changed(app: &mut App, was: bool) {
    let now = app.resource::<KeepAwake>().apps_hold_system();
    if was != now && app.resource::<Inhibits>().power_management.is_some() {
        app.resource_mut::<DBus>().session().emit_signal(
            POWER_MANAGEMENT_PATH,
            POWER_MANAGEMENT_INTERFACE,
            "HasInhibitChanged",
            &(now,),
        );
    }
}

#[cfg(test)]
mod tests {
    use dbus::fake::FakeBus;

    use super::*;

    fn call(
        sender: &'static str,
        path: &'static str,
        iface: &'static str,
        member: &'static str,
    ) -> Message {
        Message::method_call(path, member)
            .with_interface(iface)
            .with_sender(sender)
    }

    fn fake() -> FakeBus {
        let mut f = FakeBus::new();
        f.app.add_module(InhibitModule);
        f.turn();
        f.received();
        f
    }

    fn cookie(f: &mut FakeBus) -> u32 {
        f.turn();
        let (cookie,) = f
            .expect(MessageKind::MethodReturn)
            .body::<(u32,)>()
            .unwrap();
        cookie
    }

    fn holds(f: &FakeBus) -> Vec<(Kind, String)> {
        let ka = f.app.resource::<KeepAwake>();
        ka.holds.iter().map(|h| (h.kind, h.app.clone())).collect()
    }

    fn vanish(f: &mut FakeBus, name: &str) {
        f.send(
            Message::signal(
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "NameOwnerChanged",
            )
            .with_sender("org.freedesktop.DBus")
            .with_body(&(name, name, "")),
        );
        f.turn();
    }

    #[test]
    fn screen_and_system_holds_until_let_go_or_their_app_leaves() {
        let mut f = fake();
        f.send(
            call(":1.5", "/ScreenSaver", SCREEN_SAVER, "Inhibit").with_body(&("mpv", "Playing")),
        );
        let video = cookie(&mut f);
        f.send(
            call(
                ":1.6",
                POWER_MANAGEMENT_PATH,
                POWER_MANAGEMENT_INTERFACE,
                "Inhibit",
            )
            .with_body(&("qbittorrent", "Downloading")),
        );
        cookie(&mut f);
        assert_eq!(
            holds(&f),
            [
                (Kind::Screen, "mpv".into()),
                (Kind::System, "qbittorrent".into())
            ]
        );
        let ka = f.app.resource::<KeepAwake>().clone();
        assert!(ka.apps_hold_screen() && ka.apps_hold_system());

        f.send(call(":1.5", "/ScreenSaver", SCREEN_SAVER, "UnInhibit").with_body(&(video,)));
        f.turn();
        assert_eq!(holds(&f), [(Kind::System, "qbittorrent".into())]);

        vanish(&mut f, ":1.9");
        assert_eq!(holds(&f).len(), 1, "someone else left");
        vanish(&mut f, ":1.6");
        assert!(holds(&f).is_empty());
        assert!(f.app.resource::<Inhibits>().watched.is_empty());
    }

    #[test]
    fn an_app_gone_before_its_hold_is_watched_lets_go() {
        let mut f = fake();
        // It asked, then left before the watch was in place.
        f.gone.push(":1.7".into());
        f.send(
            call(":1.7", "/ScreenSaver", SCREEN_SAVER, "Inhibit").with_body(&("mpv", "Playing")),
        );
        cookie(&mut f);
        f.turn();
        assert!(holds(&f).is_empty());
        assert!(f.app.resource::<Inhibits>().watched.is_empty());
    }
}
