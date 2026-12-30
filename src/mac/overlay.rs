use super::*;
use crate::mac::notify;
use serde_json::json;

#[derive(Clone)]
pub struct Overlay;
impl Overlay {
    pub fn start(_: StopButton, size: u32, rest: Duration) -> Result<Self> {
        notify(
            "pointerConfig",
            json!({"size":size,"rest":rest.as_secs_f64()}),
        );
        Ok(Self)
    }
}
impl Pointer for Overlay {
    fn at(&self, x: i32, y: i32) {
        notify("pointer", json!([x, y]));
    }
    fn press(&self) {
        notify("click", json!(true));
    }
    fn stay(&self) {
        notify("stay", json!(true));
    }
    fn leave(&self) {
        notify("leave", json!(true));
    }
    fn bar(&self, b: Option<Bar>) {
        notify("bar", json!(b));
    }
}
