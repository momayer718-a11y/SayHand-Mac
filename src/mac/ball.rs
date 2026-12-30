/// Whether there is anything behind the ball.
#[derive(Clone, Debug, PartialEq)]
pub enum Engine {
    /// Nothing to work with yet: there is no ball.
    Off,
    Starting,
    On,
    /// It could not start: what to say, what the button beside it says, and why.
    Trouble {
        text: String,
        button: String,
        why: String,
    },
}

/// What the user wants.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    Press(Press),
    /// The button beside this was pressed.
    Mend(Trouble),
    /// This was typed.
    Line(String),
}
use crate::{
    mac::notify,
    overlay::{Bar, Overlay, Pointer, Press, StopButton},
    trouble::Trouble,
    ui::Front,
};
use serde_json::json;
use std::sync::Mutex;
use std::time::Duration;
pub static TROUBLE: Mutex<Option<Trouble>> = Mutex::new(None);

#[derive(Clone)]
pub struct Ball;
impl Ball {
    pub fn start(_: StopButton, _: impl Fn(Wish) + Send + 'static) -> anyhow::Result<Self> {
        Ok(Self)
    }
    pub fn hide(&self, yes: bool) {
        notify("hidden", json!(yes));
    }
    pub fn engine(&self, e: Engine) {
        let data = match e {
            Engine::Trouble { text, button, why } => {
                json!({"error":text,"button":button,"detail":why})
            }
            Engine::Off => json!({"state":"off"}),
            Engine::Starting => json!({"state":"starting"}),
            Engine::On => json!({"state":"on"}),
        };
        notify("engine", data);
    }
    pub fn pressed(&self, p: Press) {
        if matches!(p, Press::Stop) {
            notify("stop", json!(true))
        }
    }
    pub fn from(&self, _: (f32, f32), _: f32) {
        self.hide(false);
    }
    pub fn hint(&self, t: &str) {
        notify("note", json!(t));
    }
    pub fn told(&self, f: Front) {
        match f {
            Front::Face(f) => notify("face", json!(f)),
            Front::Done => notify("done", json!(true)),
            Front::Note(n) => self.hint(&n),
            Front::Trouble(e) => {
                *TROUBLE.lock().unwrap() = e;
                notify(
                    "trouble",
                    json!(e.map(|v| json!({"error":v.text(),"button":v.button()}))),
                );
            }
        }
    }
    pub fn pointer(&self, size: u32, rest: Duration) {
        let _ = Overlay::start(Default::default(), size, rest);
    }
    pub fn quit(&self) {
        self.leave();
    }
}
impl Pointer for Ball {
    fn at(&self, x: i32, y: i32) {
        Overlay.at(x, y)
    }
    fn press(&self) {
        Overlay.press()
    }
    fn stay(&self) {
        Overlay.stay()
    }
    fn leave(&self) {
        Overlay.leave()
    }
    fn bar(&self, b: Option<Bar>) {
        Overlay.bar(b)
    }
}
