//! Only the embedded settings page can send a message to this handler.
use crate::{
    accounts::Who,
    app::App,
    audio::{self, AudioEv, Source},
    chatgpt, keys, level_meter,
    mac::notify,
    prompts,
    ui::t,
};
use base64::Engine;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

const HTML: &str = include_str!("../../assets/settings.html");
static OPEN: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicU64 = AtomicU64::new(0);
static WANTED: Mutex<&str> = Mutex::new("");
static LOGIN: Mutex<Option<tokio::task::AbortHandle>> = Mutex::new(None);
static EAR: Mutex<Option<Ear>> = Mutex::new(None);
pub fn is_open() -> bool {
    OPEN.load(Ordering::Acquire)
}
pub fn open(app: Arc<App>, page: &'static str) {
    // Never allow the model to read or interact with its own settings.
    if app.running() {
        app.pause(true);
    }
    *WANTED.lock().unwrap() = page;
    if OPEN.swap(true, Ordering::AcqRel) {
        notify("settingsFocus", json!(page));
        return;
    }
    let html = with_pictures(HTML)
        .replace(
            "const SAYS = {",
            concat!(include_str!("../../macos/Settings.js"), "\nconst SAYS = {"),
        )
        .replace("{{mac-language}}", t("zh", "en"))
        .replace(
            "</style>",
            concat!("\n", include_str!("../../macos/Settings.css"), "\n</style>"),
        )
        .replace(
            r#"if (from === "login" && view.busy"#,
            r#"if ((from === "login" || from === "key") && view.busy"#,
        )
        .replace(
            "window.chrome && window.chrome.webview",
            "window.webkit.messageHandlers.sayhand",
        )
        .replace(
            "host?.addEventListener(\"message\", (e) => SAYS[e.data.say]?.(e.data));",
            "window.receive = data => SAYS[data.say]?.(data);",
        )
        .replace(
            "\"Segoe UI Variable Text\",\"Segoe UI\",\"Microsoft YaHei UI\"",
            "-apple-system,\"PingFang SC\"",
        );
    notify("settings", json!(html))
}
pub fn close() {
    notify("settingsClose", Value::Null)
}
pub fn closed(app: &Arc<App>) {
    OPEN.store(false, Ordering::Release);
    WINDOW.fetch_add(1, Ordering::AcqRel);
    *EAR.lock().unwrap() = None;
    if let Some(l) = LOGIN.lock().unwrap().take() {
        l.abort();
    }
    app.guided(None);
    app.greet();
}
pub fn complain(text: &str) {
    eprintln!("{text}");
    notify("alert", json!(text));
}
fn say(v: Value) {
    if is_open() {
        notify("web", v)
    }
}
fn microphones() -> Vec<String> {
    names(audio::mics().into_iter().map(|m| m.1.name))
}
fn later(app: &App, f: impl Future<Output = Value> + Send + 'static) -> tokio::task::AbortHandle {
    app.runtime
        .spawn(async move { say(f.await) })
        .abort_handle()
}
fn hear(app: &App) {
    let over = Arc::new(AtomicBool::new(false));
    *EAR.lock().unwrap() = Some(Ear(over.clone()));
    let mic = app.accounts().microphone();
    std::thread::spawn(move || {
        let (tx, mut sound) = tokio::sync::mpsc::unbounded_channel();
        let level = move |e| {
            if let AudioEv::Level(l) = e {
                say(json!({"say":"level","v":loud(l)}))
            }
        };
        if over.load(Ordering::Relaxed) {
            return;
        }
        let _input = match audio::start(&Source::Mic(mic), tx, level) {
            Ok(input) => input,
            Err(e) => {
                if !over.load(Ordering::Relaxed) && is_open() {
                    complain(&format!("{e:#}"));
                }
                return;
            }
        };
        while !over.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(40));
            while sound.try_recv().is_ok() {}
        }
    });
}
pub fn shortcut(vk: u16, mods: u8) {
    match keys::name_of(vk, mods) {
        Some(key) => say(json!({"say":"key","name":keys::pretty(&key),"key":key})),
        None if vk == keys::ESC => say(json!({"say":"key","stop":true})),
        _ => say(json!({"say":"key"})),
    }
}
pub fn on(app: &Arc<App>, message: &str) {
    if !is_open() {
        return;
    }
    let Ok(m) = serde_json::from_str::<Value>(message) else {
        return;
    };
    let state = || say(json!({"say":"state","state":state_of(app,&microphones())}));
    let s = |k: &str| m[k].as_str().unwrap_or("");
    let who = Who::named(s("who"));
    match s("do") {
        "ready" => {
            // The native bridge runs on AppKit's main thread. The engine may
            // already be waiting for a Keychain decision at startup. Keep the
            // window, permissions panel and menu responsive in the meantime.
            let window = WINDOW.load(Ordering::Acquire);
            let a = app.clone();
            app.runtime.spawn_blocking(move || {
                let value = state_of(&a, &microphones());
                if WINDOW.load(Ordering::Acquire) == window {
                    say(json!({"say":"state","state":value}));
                }
            });
        }
        "set" => {
            match app.accounts().set(s("id"), s("value")) {
                Ok(()) => {
                    app.speak();
                    app.changed(false);
                    crate::tray::refresh(1);
                }
                Err(e) => complain(&format!("{e:#}")),
            }
            if s("id") == "mic" && EAR.lock().unwrap().is_some() {
                hear(app);
            }
            state()
        }
        "reset" => {
            match app.accounts().reset() {
                Ok(()) => app.changed(false),
                Err(e) => complain(&format!("{e:#}")),
            }
            state()
        }
        "connect" => {
            let Some(who) = who else { return };
            let (key, to, a) = (s("key").to_owned(), s("as").to_owned(), app.clone());
            let mut login = LOGIN.lock().unwrap();
            if let Some(l) = login.take() {
                l.abort()
            }
            *login = Some(later(app, async move {
                let first = !a.accounts().ready();
                match a.accounts().connect(who, &key, &to).await {
                    Ok(()) => connected(&a, &microphones(), s_of(who), first),
                    Err(why) => json!({"say":"failed","why":why}),
                }
            }));
        }
        "login" => {
            let (fresh, a) = (m["fresh"] == true, app.clone());
            let mut login = LOGIN.lock().unwrap();
            if let Some(l) = login.take() {
                l.abort()
            }
            *login = Some(later(app, async move {
                let first = !a.accounts().ready();
                match chatgpt::login(fresh)
                    .await
                    .and_then(|_| a.accounts().signed_in())
                {
                    Ok(()) => connected(&a, &microphones(), "plan", first),
                    Err(_) => {
                        json!({"say":"failed","why":t("登录失败，请检查账号与授权","Sign-in failed. Verify this account.")})
                    }
                }
            }));
        }
        "cancel" => {
            if let Some(l) = LOGIN.lock().unwrap().take() {
                l.abort()
            }
        }
        "cut" => {
            if let Some(w) = who {
                let a = app.clone();
                later(app, async move {
                    if let Err(e) = a.accounts().cut(w).await {
                        complain(&format!("{e:#}"))
                    }
                    a.changed(true);
                    json!({"say":"state","state":state_of(&a,&microphones())})
                });
            }
        }
        "balance" => {
            let a = app.clone();
            later(app, async move {
                json!({"say":"balance","text":a.accounts().balance().await.unwrap_or_default()})
            });
        }
        "paste" => notify("paste", Value::Null),
        "open" => show(s("what")),
        "agent" => notify("copy", json!(for_an_agent(&app.accounts().0.0))),
        "prefs" => {
            if let Err(e) = app.accounts().set_preferences(s("text")) {
                complain(&format!("{e:#}"))
            }
            state();
        }
        "forget" => {
            if let Err(e) = app.accounts().clear_history() {
                complain(&format!("{e:#}"))
            }
            state();
        }
        "hear" => {
            *EAR.lock().unwrap() = None;
            if m["on"] == true {
                hear(app);
                state();
            }
        }
        "grab" => notify("grab", json!(m["on"] == true)),
        "finish" => {
            app.guided(None);
            close()
        }
        "close" => close(),
        _ => {}
    }
}
pub fn show(what: &str) {
    let url = match what {
        "privacy" => {
            return notify(
                "alert",
                json!(t(
                    "隐私与费用\n\n离线演示在本机运行。连接账号会联系所选服务。凭据在本机加密保存，保护密钥存放在 macOS 钥匙串。\n\n执行任务时，所选服务可能收到截图、指令、语音、相关历史及偏好。默认按住右 Option 说话。直接说话可能持续发送音频，持续传屏需另行开启。关闭持续传屏后，视觉模型仍会收到任务截图。\n\n请先移开敏感窗口，在「控制与费用」设置上限。双按 Esc 可停止会话。实际费用以服务商账单为准。",
                    "Privacy and costs\n\nThe offline exercise runs on this Mac. Connecting contacts the selected service. Credentials are encrypted locally using a key stored in macOS Keychain.\n\nTasks can send screenshots, instructions, speech, relevant history and preferences to your providers. Hold Right Option to speak by default. Hands-free mode can stream audio. Continuous screen streaming is separate. Task screenshots are still sent when streaming is off.\n\nMove private windows away and set limits in Controls & costs. Press Esc twice to stop. Your provider determines final charges."
                )),
            );
        }
        "key-deepseek" => "https://platform.deepseek.com/api_keys",
        "key-api" => "https://platform.openai.com/api-keys",
        "pay-deepseek" => "https://platform.deepseek.com/top_up",
        "pay-api" => "https://platform.openai.com/settings/organization/billing/overview",
        "usage" => chatgpt::USAGE,
        _ => return,
    };
    notify("open", json!(url));
}
/// What the user gives to an AI that is to change the settings that are not in this window.
fn for_an_agent(folder: &std::path::Path) -> String {
    let (guide, settings) = (
        folder.join(t(prompts::GUIDES[0].0, prompts::GUIDES[1].0)),
        folder.join(prompts::SETTINGS),
    );
    let (guide, settings) = (guide.display(), settings.display());
    t(
        format!(
            "请帮我调整 SayHand 的设置。\n先读设置说明：{guide}\n再改设置文件：{settings}\n先问我想要什么效果，只改需要改的行，改完告诉我改了什么。保存后 SayHand 会自己重新读取。"
        ),
        format!(
            "Please help me adjust the settings of SayHand.\nRead the guide first: {guide}\nThen edit the settings file: {settings}\nAsk me what I want to achieve, change only the lines that need it, and tell me what you changed. SayHand reads the file again by itself once it is saved."
        ),
    )
}
/// A microphone whose loudness the page shows. Nothing of it is kept or sent anywhere.
struct Ear(Arc<AtomicBool>);

impl Drop for Ear {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// How far the bars go for a sound that is so loud, 0 to 1: a quiet room shows nothing.
fn loud(peak: f32) -> f32 {
    ((level_meter::db(peak) as f32 + 55.0) / 45.0).clamp(0.0, 1.0)
}
fn s_of(who: Who) -> &'static str {
    match who {
        Who::DeepSeek => "deepseek",
        Who::Plan => "plan",
        Who::Api => "api",
    }
}

/// Everything the page shows.
fn state_of(app: &App, mics: &[String]) -> Value {
    let mut s = app.accounts().state(mics);
    s["first"] = app.guiding().into();
    s["page"] = (*WANTED.lock().unwrap()).into();
    s
}

/// The same name twice is of no use: the settings know them by their names.
fn names(all: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in all {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

fn connected(app: &App, mics: &[String], who: &str, first: bool) -> Value {
    if first {
        app.first_account();
    }
    app.changed(false);
    json!({"say": "connected", "who": who, "state": state_of(app, mics)})
}
fn with_pictures(html: &str) -> String {
    let uri = |png: &[u8]| {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        )
    };
    html.replace("{{ball}}", &uri(include_bytes!("../../assets/ball.png")))
        .replace("{{pen}}", &uri(include_bytes!("../../assets/pen.png")))
        .replace("{{light}}", &uri(include_bytes!("../../assets/light.png")))
}
