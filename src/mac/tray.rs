use crate::{app::App, mac};
use serde_json::json;
use std::sync::Arc;
pub fn refresh(_: isize) {
    if let Some(a) = mac::app() {
        mac::notify(
            "state",
            json!({"paused":a.paused(),"hidden":a.hidden(),"running":a.running(),"lang":a.accounts().lang().name()}),
        );
    }
}
pub fn menu_of_the_ball(_: isize) {
    mac::notify("menu", json!(null));
}
pub fn leave(_: isize) {
    mac::notify("quit", json!(null));
}
pub fn serve(app: Arc<App>) -> anyhow::Result<()> {
    app.tray_is(1);
    refresh(1);
    mac::serve(true);
    Ok(())
}
