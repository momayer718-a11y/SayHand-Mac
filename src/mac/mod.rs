//! AppKit runs on the process main thread. No borrowed strings or pixel buffers
//! survive a bridge call. Swift enqueues immutable UI messages on the main queue.
pub mod controls;
pub mod endpoints;
pub mod model_check;
pub mod practice;
pub mod shortcuts;
pub(crate) mod speech;
pub mod storage;
pub(crate) mod timing;
use crate::{
    app::App,
    ball::Wish,
    displays::{self, Display},
    input_hook::GuardEv,
    overlay::Press,
};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    ffi::{CStr, CString, c_char},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, Weak, atomic::Ordering},
};

unsafe extern "C" {
    fn sh_native_version() -> u32;
    fn sh_run(gui: bool);
    fn sh_notify(name: *const c_char, data: *const c_char);
    fn sh_query(name: *const c_char) -> *mut c_char;
    fn sh_test_input() -> bool;
    fn sh_calibrate() -> bool;
    fn sh_probe() -> bool;
}
pub fn home() -> Option<PathBuf> {
    std::env::var_os("SAYHAND_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            Some(
                PathBuf::from(std::env::var_os("HOME")?)
                    .join("Library/Application Support/SayHand"),
            )
        })
}
pub fn instance(dir: &Path) -> Result<std::fs::File> {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("app.lock"))?;
    f.try_lock()
        .context("SayHand 已运行，请从菜单栏打开 / SayHand is already running")?;
    Ok(f)
}
static APP: OnceLock<Weak<App>> = OnceLock::new();
pub fn register(app: &Arc<App>) {
    let _ = APP.set(Arc::downgrade(app));
}
pub fn app() -> Option<Arc<App>> {
    APP.get().and_then(Weak::upgrade)
}

pub fn launch() -> Result<()> {
    // Apply before starting any threads. Logs, preferences, task records,
    // snapshots and backups are private to the current macOS user.
    unsafe {
        libc::umask(0o077);
    }
    if unsafe { sh_native_version() } != 1 {
        bail!("Native ABI mismatch")
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("mac-practice") => practice::launch(
            args.iter().any(|a| a == "--verify"),
            args.iter().any(|a| a == "--en"),
        ),
        Some("permissions") => {
            print_permissions();
            Ok(())
        }
        Some("mac-keychain-test") => storage::keychain_test(),
        Some("mac-guard-test") => crate::input_hook::guard_check::run(),
        Some("mac-input-test") => {
            if !unsafe { sh_test_input() } {
                bail!("PID input test failed")
            }
            Ok(())
        }
        Some("mac-calibrate") => {
            if !unsafe { sh_calibrate() } {
                bail!("Calibration failed")
            }
            Ok(())
        }
        Some("mac-self-test") => {
            if !unsafe { sh_probe() } {
                bail!("Native smoke test failed");
            }
            println!("Swift bridge · display geometry · keyboard mapping · renderer OK");
            Ok(())
        }
        Some("mic") if args.iter().any(|s| s == "--wav") => crate::program(),
        Some("run" | "cursor" | "annotate-demo" | "mic")
            if !args.iter().any(|a| a == "--sim" || a == "--png") =>
        {
            let worker = std::thread::spawn(|| {
                let r = std::panic::catch_unwind(crate::program);
                notify("quit", Value::Null);
                r.unwrap_or_else(|_| Err(anyhow::anyhow!("Engine exited unexpectedly")))
            });
            serve(false);
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("Engine panicked"))?
        }
        _ => crate::program(),
    }
}
pub fn serve(gui: bool) {
    unsafe { sh_run(gui) }
}
pub fn notify(name: &str, payload: Value) {
    let name = CString::new(name).unwrap();
    let s = CString::new(payload.to_string()).unwrap();
    unsafe { sh_notify(name.as_ptr(), s.as_ptr()) }
}
pub fn query(name: &str) -> Value {
    let Ok(s) = CString::new(name) else {
        return Value::Null;
    };
    unsafe {
        let p = sh_query(s.as_ptr());
        if p.is_null() {
            return Value::Null;
        }
        let v = serde_json::from_slice(CStr::from_ptr(p).to_bytes()).unwrap_or(Value::Null);
        libc::free(p.cast());
        v
    }
}
pub fn print_permissions() {
    println!("macOS permissions: {}", query("permissions"));
}
pub fn online() -> bool {
    query("env")["online"].as_bool().unwrap_or(true)
}
pub fn chinese() -> bool {
    query("env")["zh"].as_bool().unwrap_or(false)
}
pub fn list() -> Vec<Display> {
    let ds = query("displays");
    displays::sorted(
        ds.as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| {
                Some(Display {
                    x: d["x"].as_i64()? as i32,
                    y: d["y"].as_i64()? as i32,
                    w: d["w"].as_u64()? as u32,
                    h: d["h"].as_u64()? as u32,
                    scale: 100,
                    primary: d["primary"].as_bool()?,
                })
            })
            .collect(),
    )
}
pub fn front(ds: &[Display]) -> (u64, Option<usize>) {
    let v = query("front");
    let r = |k: &str| v[k].as_i64().unwrap_or_default() as i32;
    (
        v["id"].as_u64().unwrap_or(0),
        displays::holding(ds, (r("x"), r("y"), r("right"), r("bottom"))),
    )
}
fn command(action: &str, value: &str) {
    use crate::{settings_window as settings, tray};
    if action == "invalidated" {
        crate::input_hook::invalidate();
        return;
    }
    let Some(app) = app() else { return };
    if controls::blocked() && matches!(action, "resume" | "typed" | "yes" | "talk" | "toggle") {
        return;
    }
    match action {
        "settings" => app.settings(match value {
            "account" => "account",
            "prefs" => "prefs",
            "talk" => "talk",
            _ => "",
        }),
        "exercise" => {
            controls::exercise(value == "1");
            if value == "1" {
                crate::input_hook::invalidate();
                app.pause(true);
            }
        }
        "accessOpen" => {
            controls::permissions(true);
            app.pause(true);
        }
        "accessClosed" => controls::permissions(false),
        "controls" => {
            controls::block(true);
            app.pause(true);
            let a = app.clone();
            app.runtime
                .spawn_blocking(move || match controls::Controls::data(&a.accounts()) {
                    Ok(d) => notify("controls", d),
                    Err(e) => {
                        controls::block(false);
                        settings::complain(&format!("{e:#}"))
                    }
                });
        }
        "modelCheckBegin" => {
            controls::checking(true);
            crate::input_hook::invalidate();
            app.pause(true);
        }
        "modelCheckEnd" => controls::checking(false),
        "modelCheckRun" => {
            let a = app.clone();
            app.runtime.spawn(async move {
                let result = match crate::config::Config::load(&a.accounts().0.settings(), None, None) {
                    Ok(cfg) => model_check::run(&cfg.beside(&a.accounts().0.0)).await,
                    Err(_) => Err(anyhow::anyhow!(crate::ui::t("请先检查设置文件", "Check your settings file"))),
                };
                notify("modelReport", json!(result.unwrap_or_else(|e| e.to_string())));
            });
        }
        "controlsClosed" => controls::block(false),
        "controlsSave" => {
            let result = serde_json::from_str::<controls::Controls>(value)
                .map_err(anyhow::Error::from)
                .and_then(|c| c.save(&app.accounts()));
            match result {
                Ok(()) => {
                    app.changed(true);
                    notify("controlsSaved", Value::Null);
                }
                Err(e) => notify("controlsError", json!(format!("{e:#}"))),
            }
        }
        "web" => settings::on(&app, value),
        "webClosed" => settings::closed(&app),
        "typed" => {
            if !value.trim().is_empty() {
                app.wish(Wish::Line(value.trim().into()))
            }
        }
        "typing" => {
            crate::type_box::OPEN.store(value == "1", Ordering::Release);
            if value == "1" {
                crate::input_hook::dispatch(GuardEv::Front(Press::Ball));
            }
        }
        "pause" => app.pause(true),
        "resume" => {
            if app.running() {
                app.hide(false);
                app.pause(false)
            } else {
                app.changed(true)
            }
        }
        "toggle" => app.pause(!app.paused()),
        "hide" => {
            app.wish(Wish::Press(Press::Hide));
            tray::refresh(1);
        }
        "show" => {
            app.hide(false);
            tray::refresh(1);
        }
        "stop" => crate::input_hook::dispatch(GuardEv::Halt),
        "yes" => crate::input_hook::dispatch(GuardEv::Confirm),
        "no" => crate::input_hook::dispatch(GuardEv::Refuse),
        "talk" => crate::input_hook::dispatch(GuardEv::Talk(value == "1")),
        "retry" => {
            let why = *crate::ball::TROUBLE.lock().unwrap();
            if !app.running() {
                let a = app.clone();
                app.runtime.spawn_blocking(move || {
                    let ready = a.accounts().ready();
                    if !a.running() {
                        if ready { a.changed(true) } else { a.settings("account") }
                    }
                });
            } else if let Some(why) = why {
                app.wish(Wish::Mend(why))
            } else {
                app.guard(GuardEv::Again)
            }
        }
        "folder" => notify("folder", json!(app.accounts().0.0)),
        "reload" => app.changed(true),
        "quit" => {
            crate::input_hook::invalidate();
            app.quit()
        }
        "state" => tray::refresh(1),
        "shortcut" => {
            if let Ok(v) = serde_json::from_str::<Value>(value) {
                settings::shortcut(
                    v["key"].as_u64().unwrap_or(0) as u16,
                    v["mods"].as_u64().unwrap_or(0) as u8,
                )
            }
        }
        "permissionsChanged" => {
            if !app.guiding() {
                app.changed(true)
            }
        }
        "attention" => notify("note", json!(value)),
        _ => {}
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sh_command(action: *const c_char, value: *const c_char) {
    if action.is_null() || value.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(|| unsafe {
        command(
            &CStr::from_ptr(action).to_string_lossy(),
            &CStr::from_ptr(value).to_string_lossy(),
        )
    });
}
