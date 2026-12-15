//! Resting and waking, as the policy says: [`rest`] does a [`Rest`] (lock
//! through logind, the shell's lock screen answering; turn the screen off;
//! suspend, logind waiting for the lock through the shell's sleep delay
//! inhibitor), and [`RestModule`] turns the screen on at resume if
//! [`policy::screen_on_resume`] says to.

use app::prelude::*;
use logind::{LockSession, PrepareForSleep, Suspend};

use crate::policy::{self, Rest};
use crate::screen;
use crate::settings::Settings;

pub fn rest(app: &mut App, rest: Rest) {
    if rest.lock {
        app.signal(LockSession);
    }
    if rest.screen_off {
        screen::turn_off(app);
    }
    if rest.suspend {
        app.signal(Suspend);
    }
}

/// Install after `ScreenModule`, with [`Settings`] inserted.
pub struct RestModule;

impl Module for RestModule {
    fn install(self, app: &mut App) {
        app.system(|app, e: &PrepareForSleep| {
            if e.0 {
                return;
            }
            let on = policy::screen_on_resume(&app.resource::<Settings>(), &policy::state(app));
            if on {
                screen::turn_on(app);
            }
        });
    }
}
