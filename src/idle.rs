//! Idle: after a while without input, the screen dims, goes off, the
//! session locks a little later, and the device rests. How long, and how it
//! rests, is the policy's ([`crate::policy`]); this keeps the timers.
//!
//! - One ext-idle-notify notification at the policy's timeout for the
//!   state now, and one at its dim time, which has mxbrightnessd dim the
//!   screen ([`SetDimmed`]) until any input, or until it goes off. The
//!   level stays as it was.
//! - When the state changes ([`StateChanged`]) and the times with it, they
//!   are made again, with the screen on or off (the power key turns it off
//!   before the lock lands, and the locked timeout then applies), except
//!   while idle: then they wait for the next activity, so the idle period
//!   and its hint carry on.
//! - `idled` turns the screen off ([`crate::screen`]) and raises the
//!   session's `IdleHint`. Idle ends the policy's grace later, unless the
//!   screen is back on by then (a quick wake after a timeout asks for
//!   nothing), or at once: the device rests as the policy says. If the
//!   state then changes with the screen still off, it rests again if the
//!   policy says so ([`policy::rest_again`]).
//! - The screen coming back on, however it does, starts the timer over:
//!   the input in the dark that led there was not activity.
//!
//! Without ext-idle-notify, nothing goes off on its own.

use std::time::Duration;

use app::prelude::*;
use logind::SetIdleHint;
use ring::prelude::*;
use wayland::prelude::*;

use crate::events::SetDimmed;
use crate::policy::{self, StateChanged};
use crate::rest::rest;
use crate::screen::{self, ScreenPowered};
use crate::settings::Settings;

/// The timeout and the dim time, as notified.
type Times = (Option<Duration>, Option<Duration>);

struct Idle {
    notifier: Option<ExtIdleNotifierV1>,
    seat: WlSeat,
    /// Idle at the timeout.
    notification: Option<ExtIdleNotificationV1>,
    is_idle: bool,
    /// Idle at the dim time.
    dim: Option<ExtIdleNotificationV1>,
    /// The times the notifications were made for.
    times: Times,
    /// The state changed while idle: remake the notifications at the next
    /// activity.
    stale: bool,
    /// The wait from the screen going off to idle's end, while it runs.
    grace: Option<Token>,
    /// Idle ran its course, until the next activity.
    ended: bool,
}
impl Resource for Idle {}

/// Install after `ScreenModule` and the modules
/// [`policy::state`] reads from, before `PolicyModule`, with `WlSeat` bound
/// and [`Settings`] inserted.
pub struct IdleModule;

impl Module for IdleModule {
    fn install(self, app: &mut App) {
        let notifier = {
            let (globals, mut wl) = app.query::<(Res<Globals>, ResMut<Wayland>)>();
            globals.bind_if_offered::<ExtIdleNotifierV1>(&mut wl, 1)
        };
        if notifier.is_none() {
            eprintln!("mxpowerd: no ext_idle_notifier_v1: the screen never goes off on its own");
        }
        let seat = *app.resource::<WlSeat>();
        app.insert_resource(Idle {
            notifier,
            seat,
            notification: None,
            is_idle: false,
            dim: None,
            times: (None, None),
            stale: false,
            grace: None,
            ended: false,
        });
        // A daemon that died idle left the hint up. One that died dimmed
        // let go of the dim as it left the bus.
        app.signal(SetIdleHint(false));
        renotify(app);
        app.system(on_idle)
            .system(on_timeout)
            .system(on_state_changed)
            .system(|app, _: &OnChanged<Settings>| retime(app))
            .system(|app, e: &ScreenPowered| {
                if e.0 {
                    // Back on within the grace: idle doesn't end.
                    end_grace(app);
                    renotify(app);
                    return;
                }
                // Off, it needs no dim, and comes back on at its level.
                app.signal(SetDimmed(false));
                if app.resource::<Idle>().notification.is_none() {
                    // Kept on while on: no longer.
                    renotify(app);
                }
            });
    }
}

/// `d` in ms for ext-idle-notify, at least 1.
fn ms(d: Duration) -> u32 {
    u32::try_from(d.as_millis()).unwrap_or(u32::MAX).max(1)
}

/// The policy's times for the state now.
fn times(app: &App) -> Times {
    let (settings, state) = (app.resource::<Settings>(), policy::state(app));
    (
        policy::idle_timeout(settings, &state),
        policy::dim_after(settings, &state),
    )
}

/// Make the notifications for the state now, dropping the old. The session
/// is active again: logind counts an idle period from when the hint went
/// up, so it must come down whenever the timer starts over.
fn renotify(app: &mut App) {
    let was_idle = {
        let (mut idle, mut wl) = app.query::<(ResMut<Idle>, ResMut<Wayland>)>();
        for n in [idle.notification.take(), idle.dim.take()]
            .into_iter()
            .flatten()
        {
            n.destroy(&mut wl);
        }
        idle.stale = false;
        idle.ended = false;
        std::mem::take(&mut idle.is_idle)
    };
    if was_idle {
        app.signal(SetIdleHint(false));
    }
    // The brightness client skips a repeat.
    app.signal(SetDimmed(false));
    let (timeout, dim) = times(app);
    let (mut idle, mut wl) = app.query::<(ResMut<Idle>, ResMut<Wayland>)>();
    idle.times = (timeout, dim);
    let Some(notifier) = idle.notifier else {
        return;
    };
    let seat = idle.seat;
    let mut notify = |after: Option<Duration>| {
        after.map(|after| notifier.get_idle_notification(&mut wl, ms(after), seat))
    };
    idle.notification = notify(timeout);
    idle.dim = notify(dim);
}

/// The state changed. The screen going on or off is handled as it is
/// reported ([`ScreenPowered`]). With it off after idle's end, the device
/// may rest again. Otherwise the times may have changed: they apply from
/// now, or from the next activity while idle.
fn on_state_changed(app: &mut App, e: &StateChanged) {
    if e.was.screen_on != e.now.screen_on {
        return;
    }
    let ended = app.resource::<Idle>().ended;
    if !e.now.screen_on
        && let Some(again) = policy::rest_again(app.resource::<Settings>(), &e.now, ended)
    {
        // Once: the end it followed is spent.
        app.resource_mut::<Idle>().ended = false;
        rest(app, again);
        return;
    }
    retime(app);
}

/// The times may have changed (the state did, or the settings): they
/// apply from now, or from the next activity while idle.
fn retime(app: &mut App) {
    if app.resource::<Idle>().is_idle {
        app.resource_mut::<Idle>().stale = true;
    } else if times(app) != app.resource::<Idle>().times {
        renotify(app);
    }
}

fn on_idle(app: &mut App, e: &ExtIdleNotificationV1Event) {
    let (n, idled) = match e {
        ExtIdleNotificationV1Event::Idled { idle_notification } => (*idle_notification, true),
        ExtIdleNotificationV1Event::Resumed { idle_notification } => (*idle_notification, false),
    };
    if app.resource::<Idle>().dim == Some(n) {
        // Any input brightens it again; nothing dims a screen that is off.
        let dim = idled && !screen::is_off(app);
        app.signal(SetDimmed(dim));
        return;
    }
    if app.resource::<Idle>().notification != Some(n) {
        return;
    }
    app.resource_mut::<Idle>().is_idle = idled;
    app.signal(SetIdleHint(idled));
    if !idled {
        if app.resource::<Idle>().stale {
            renotify(app);
        }
        return;
    }
    let grace = policy::lock_grace(app.resource::<Settings>(), &policy::state(app));
    screen::turn_off(app);
    end_grace(app);
    match grace {
        None => end(app),
        Some(grace) => {
            let token = app.resource_mut::<Ring>().timeout(grace);
            app.resource_mut::<Idle>().grace = Some(token);
        }
    }
}

/// Idle's end: rest as the policy says.
fn end(app: &mut App) {
    let decided = policy::idle_end(app.resource::<Settings>(), &policy::state(app));
    app.resource_mut::<Idle>().ended = true;
    rest(app, decided);
}

/// Call off the grace, if one runs.
fn end_grace(app: &mut App) {
    if let Some(t) = app.resource_mut::<Idle>().grace.take() {
        app.resource_mut::<Ring>().abandon(t);
    }
}

/// The grace is up with the screen still off: idle ends.
fn on_timeout(app: &mut App, e: &IoEvent) {
    {
        let (mut idle, mut ring) = app.query::<(ResMut<Idle>, ResMut<Ring>)>();
        if idle.grace != Some(e.token) {
            return;
        }
        idle.grace = None;
        ring.finish(e.token);
    }
    end(app);
}
