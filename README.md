# mxpowerd

Power daemon for Mechanix OS: when the screen dims and goes off, what the power key does, when the system sleeps, and who keeps it awake. The shell keeps the lock screen and the UI (the power menu, the keep-awake tile, the list of holders).

It is a user service, a Wayland client of the compositor and a client of logind on the system bus, built on [mecha-wayland](https://github.com/mecha-org/mecha-wayland)'s `app`, `ring`, `wayland`, `dbus` and `logind` crates (one io_uring loop).

## What it does

- **Idle:** dims the screen (through [mxbrightnessd](https://github.com/mecha-org/mxbrightnessd)) 7 s before the timeout (a fifth of it if shorter), turns it off at the timeout (60 s, 10 s while locked), locks 5 s later and sleeps, through `ext-idle-notify-v1`. It sets the session's `IdleHint`.
- **Screen power:** every output on or off through `wlr-output-power-management`; on again at every resume.
- **Power key:** grabs `XF86PowerOff` through `mx_accelerators_v1` and takes logind's `handle-power-key` inhibitor. A press with the screen off turns it on; a press and release with it on locks and turns it off (or sleeps at once, see below); a hold asks the shell for its power menu. The press that wakes the system only turns the screen on. Other keys (volume) stay the shell's: grabs are per key.
- **Locking:** asks logind to lock the session (`Session.Lock`); the shell's lock screen answers. It follows the session's `LockedHint`.
- **Sleeping:** asks logind to suspend. The shell's delay inhibitor has logind wait for the lock.
- **Holds:** serves `org.freedesktop.ScreenSaver` (keep the screen on) and `org.freedesktop.PowerManagement.Inhibit` (keep the system running: the screen goes off and locks, but it doesn't suspend). A hold goes when its app lets go or leaves the bus.

## D-Bus

Session bus, name `org.mechanix.Power`, path `/org/mechanix/Power`, interface `org.mechanix.Power`. Every property emits `PropertiesChanged`.

| Member | Type | Access | Meaning |
|---|---|---|---|
| `KeepAwake` | `b` | read-write | The user keeps the screen on, from quick settings. Ignored once the screen is off. Kept across restarts and reboots (see Settings). |
| `Holders` | `a(sss)` | read | Every app's hold, as (kind, app, reason), kind `screen` or `system`, in the order they asked. |
| `PowerMenuRequested` | signal | | The power key was held: the shell shows its power menu. |

Also served on the session bus:

- `org.freedesktop.ScreenSaver` at `/org/freedesktop/ScreenSaver` and `/ScreenSaver`: `Inhibit`, `UnInhibit`, `GetActive` (the session is locked) and `ActiveChanged`.
- `org.freedesktop.PowerManagement` at `/org/freedesktop/PowerManagement/Inhibit`, interface `org.freedesktop.PowerManagement.Inhibit`: `Inhibit`, `UnInhibit`, `HasInhibit` and `HasInhibitChanged`.

```sh
busctl --user get-property org.mechanix.Power /org/mechanix/Power org.mechanix.Power Holders
busctl --user set-property org.mechanix.Power /org/mechanix/Power org.mechanix.Power KeepAwake b true
```

## Settings

The mxconfig namespace `org.mechanix.power` (`schema/org.mechanix.power.toml`) holds the user's settings, followed live:

- `screen.timeout`: seconds without input before the screen goes off (default 60, 10 to 1800). It dims a fifth of the timeout before, at most 7 s, and locks 5 s after.
- `screen.keep_awake`: the user's keep-awake, saved when it changes and applied at start.

The rest come from the service's environment until the configuration has them (a drop-in for `mxpowerd.service`):

- `MECHANIX_SUSPEND=1`: suspend when sleeping. Off by default, as not every device resumes: sleep then locks and turns the screen off, and the system stays up.
- `MECHANIX_POWER_KEY=sleep`: the key sleeps at once. Otherwise it locks and turns the screen off, and idle sleeps 10 s later.

Idle has a profile per power source (UPower's `OnBattery`): the timeouts, the lock grace, and whether idle sleeps at all. Both are the same for now.

## Code

Every decision is in `src/policy.rs`: pure functions of the device's `State` (locked, screen on, on battery, who holds what) and the `Settings`, each with its tests. The module also follows the state's inputs and raises `StateChanged`, so a new input is added there alone. The other modules gather the inputs (`screen`, `inhibit`, `source`; the session's lock comes from mecha-wayland's `logind`) or act on the decisions (`idle`, `key`, `rest`). A change of policy is a change there.

## Build

```sh
cargo test
cross build --release --target aarch64-unknown-linux-gnu
```

## Install

As root on the device:

```sh
install -m755 mxpowerd /usr/bin/
install -m644 data/mxpowerd.service /usr/lib/systemd/user/
```

`mechanix-session.target` wants it.
