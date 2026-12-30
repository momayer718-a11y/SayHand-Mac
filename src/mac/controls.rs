//! Native-only controls. The WebView never receives a secret or a file path
//! through this channel. All selected settings are validated before one save.
use crate::{accounts::Accounts, config::Config, ledger::Ledger};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

static EXERCISE: AtomicBool = AtomicBool::new(false);
pub fn exercise(active: bool) {
    EXERCISE.store(active, Ordering::Release);
}
static CHECKING: AtomicBool = AtomicBool::new(false);
pub fn checking(active: bool) {
    CHECKING.store(active, Ordering::Release);
}
static SHOWING: AtomicBool = AtomicBool::new(false);
static PERMISSIONS: AtomicBool = AtomicBool::new(false);
pub fn permissions(active: bool) {
    PERMISSIONS.store(active, Ordering::Release);
}
pub fn block(active: bool) {
    SHOWING.store(active, Ordering::Release);
}
pub fn blocked() -> bool {
    CHECKING.load(Ordering::Acquire)
        || EXERCISE.load(Ordering::Acquire)
        || PERMISSIONS.load(Ordering::Acquire)
        || SHOWING.load(Ordering::Acquire)
        || crate::settings_window::is_open()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controls {
    pub daily: f64,
    pub total: f64,
    pub confirm_each: bool,
    pub fast_hold: bool,
    pub ask_first: bool,
    pub watch: bool,
    pub film: bool,
    pub resume: bool,
    pub history: bool,
}
impl Controls {
    fn from(c: &Config) -> Self {
        Self {
            daily: c.budget.daily_usd,
            total: c.budget.total_usd,
            confirm_each: c.session.confirm_each,
            fast_hold: c.session.fast_hold,
            ask_first: c.session.ask_first,
            watch: c.live.watch,
            film: c.model.film,
            resume: c.session.go_on_s > 0.0,
            history: c.memory.keep_days > 0,
        }
    }
    pub fn data(a: &Accounts) -> Result<Value> {
        let cfg = Config::load(&a.0.settings(), None, None)?.beside(&a.0.0);
        let path = PathBuf::from(&cfg.log.dir).join("costs.jsonl");
        let (total, today) = Ledger::amounts(&path);
        Ok(
            json!({"fields":Self::from(&cfg),"today":today,"all":total,"provider":cfg.provider.name,"model":cfg.provider.model,
                  "local_speech":crate::mac::speech::Pool::bundled().is_some(),
                  "speech":cfg.provider.live,"hold":crate::keys::pretty(&cfg.hotkeys.talk),"delay":cfg.session.go_on_s,"days":cfg.memory.keep_days}),
        )
    }
    pub fn save(&self, a: &Accounts) -> Result<()> {
        ensure!(
            [self.daily, self.total]
                .iter()
                .all(|v| v.is_finite() && *v >= 0.0),
            "请输入非负的美元金额 / Use a nonnegative USD amount"
        );
        let old = Config::load(&a.0.settings(), None, None)?;
        let delay = if self.resume {
            if old.session.go_on_s > 0.0 {
                old.session.go_on_s
            } else {
                3.0
            }
        } else {
            0.0
        };
        let days = if self.history {
            if old.memory.keep_days > 0 {
                old.memory.keep_days
            } else {
                7
            }
        } else {
            0
        };
        let values = [
            ("session", "ask_first", self.ask_first.to_string()),
            ("session", "confirm_each", self.confirm_each.to_string()),
            ("session", "fast_hold", self.fast_hold.to_string()),
            ("session", "go_on_s", delay.to_string()),
            ("model", "film", self.film.to_string()),
            ("live", "watch", self.watch.to_string()),
            ("memory", "keep_days", days.to_string()),
            ("budget", "daily_usd", self.daily.to_string()),
            ("budget", "total_usd", self.total.to_string()),
        ];
        a.write(
            values
                .into_iter()
                .map(|(section, key, value)| (section.to_string(), key, value))
                .collect(),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mac_preferences_and_limits_survive_relaunch_without_changing_other_sections() {
        let dir = std::env::temp_dir().join(format!("sayhand-policy-{}", std::process::id()));
        let a = Accounts(crate::prompts::Home(dir.clone()));
        a.0.prepare().unwrap();
        let old = Config::load(&a.0.settings(), None, None).unwrap();
        let mut c = Controls::from(&old);
        assert!(!c.watch && c.ask_first);
        assert!(c.fast_hold);
        c.fast_hold = false;
        c.daily = 1.25;
        c.total = 3.0;
        c.confirm_each = true;
        c.resume = false;
        c.history = false;
        c.save(&a).unwrap();
        let data = Controls::data(&a).unwrap();
        assert_eq!(data["fields"], json!(c));
        assert_eq!(data["hold"], crate::keys::pretty("right_alt"));
        assert_eq!(data["model"], old.provider.model);
        let before = std::fs::read(a.0.settings()).unwrap();
        c.daily = -10.0;
        assert!(c.save(&a).is_err());
        assert_eq!(before, std::fs::read(a.0.settings()).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
