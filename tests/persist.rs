use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use app::prelude::*;
use config::mxconfig::host::Roots;
use config::mxconfig::{Source, Table};
use config::prelude::*;
use mxpowerd::events::SetKeepAwake;
use mxpowerd::inhibit::KeepAwake;
use mxpowerd::persist::PersistModule;
use mxpowerd::settings::Settings;
use ring::prelude::*;
use tempfile::TempDir;

/// A source over its own roots in a tempdir: no env, so tests run in parallel.
fn source(dir: &TempDir) -> Source {
    let base = dir.path();
    Source::with_roots(Roots {
        schema_dirs: vec![base.join("schemas")],
        vendor_dir: Some(base.join("vendor")),
        admin_dir: Some(base.join("admin")),
        user_dir: Some(base.join("user")),
        lock_dir: Some(base.join("run")),
        manifest_dir: Some(base.join("manifests")),
        serving: None,
    })
}

fn user_file(dir: &TempDir) -> PathBuf {
    dir.path().join("user/mechanix/power/config.toml")
}

fn write_user(dir: &TempDir, text: &str) {
    let path = user_file(dir);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// The keep-awake saved in `dir`, if any.
fn saved(dir: &TempDir) -> Option<bool> {
    let text = fs::read_to_string(user_file(dir)).ok()?;
    let table: Table = text.parse().unwrap();
    table.get("screen")?.get("keep_awake")?.as_bool()
}

/// The module over `dir`'s files, the namespace opened. `KeepAwake`
/// follows `SetKeepAwake`, as `InhibitModule` has it.
fn app(dir: &TempDir) -> App {
    let mut app = App::new();
    app.add_module(RingModule::default())
        .add_module(ConfigModule::new().with_source(source(dir)))
        .init_resource::<KeepAwake>()
        .init_resource::<Settings>()
        .system(|app, e: &SetKeepAwake| {
            if app.resource::<KeepAwake>().user != e.0 {
                app.resource_mut::<KeepAwake>().user = e.0;
            }
        })
        .add_module(PersistModule);
    run_for(&mut app, Duration::from_millis(50));
    app
}

/// Tick and turn, as the runner does, for `limit` of real time.
fn run_for(app: &mut App, limit: Duration) {
    let timer = app.resource_mut::<Ring>().timeout(limit);
    loop {
        app.tick();
        Ring::turn(app);
        if app.resource_mut::<Ring>().finish(timer).is_some() {
            return;
        }
    }
}

/// Run until `done` holds, or panic after a second.
fn run_until(app: &mut App, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(1);
    while !done(app) {
        assert!(Instant::now() < end, "timed out");
        run_for(app, Duration::from_millis(5));
    }
}

fn user(app: &App) -> bool {
    app.resource::<KeepAwake>().user
}

#[test]
fn a_saved_keep_awake_applies_at_start() {
    let dir = TempDir::new().unwrap();
    write_user(&dir, "[screen]\nkeep_awake = true\n");
    let mut app = app(&dir);
    run_until(&mut app, user);
}

#[test]
fn turning_it_on_and_off_is_saved() {
    let dir = TempDir::new().unwrap();
    let mut app = app(&dir);
    app.signal(SetKeepAwake(true));
    run_until(&mut app, |_| saved(&dir) == Some(true));
    app.signal(SetKeepAwake(false));
    run_until(&mut app, |_| saved(&dir) == Some(false));
    assert!(!user(&app));
}

#[test]
fn an_edit_elsewhere_applies() {
    let dir = TempDir::new().unwrap();
    write_user(&dir, "[screen]\nkeep_awake = true\n");
    let mut app = app(&dir);
    run_until(&mut app, user);
    write_user(&dir, "[screen]\nkeep_awake = false\n");
    run_until(&mut app, |app| !user(app));
}

/// The screen goes off after the timeout, on battery and on AC alike.
fn blank_after(app: &App) -> (Option<Duration>, Option<Duration>) {
    let s = app.resource::<Settings>();
    (s.battery.blank_after, s.ac.blank_after)
}

#[test]
fn the_timeout_is_followed() {
    let dir = TempDir::new().unwrap();
    write_user(&dir, "[screen]\ntimeout = 120\n");
    let mut app = app(&dir);
    let two_minutes = Some(Duration::from_secs(120));
    run_until(&mut app, |app| {
        blank_after(app) == (two_minutes, two_minutes)
    });
    write_user(&dir, "[screen]\ntimeout = 30\n");
    let half_a_minute = Some(Duration::from_secs(30));
    run_until(&mut app, |app| {
        blank_after(app) == (half_a_minute, half_a_minute)
    });
}

#[test]
fn the_timeout_defaults_to_a_minute() {
    let dir = TempDir::new().unwrap();
    let mut app = app(&dir);
    let minute = Some(Duration::from_secs(60));
    run_until(&mut app, |app| blank_after(app) == (minute, minute));
}

/// A file edited by hand can't take it past the schema's bounds.
#[test]
fn the_timeout_stays_within_bounds() {
    let dir = TempDir::new().unwrap();
    write_user(&dir, "[screen]\ntimeout = 1\n");
    let mut app = app(&dir);
    run_for(&mut app, Duration::from_millis(50));
    let (battery, _) = blank_after(&app);
    assert!(
        battery.is_some_and(|t| t >= Duration::from_secs(10)),
        "{battery:?}"
    );
}
