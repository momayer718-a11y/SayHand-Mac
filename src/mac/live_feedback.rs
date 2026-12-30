//! macOS Live feedback. Keep microphone amplitude separate from actual words
//! and from execution. No transcript is put into Face, the menu, or a log.
use super::*;

#[derive(Default)]
pub(super) struct Feedback {
    pub(super) captions: crate::mac::speech::Pool,
    pub(super) direct: Option<u64>,
    pub(super) cost: String,
    /// Only the masked tail is retained for the short acknowledgement.
    pub(super) submission: Option<(u64, Instant, String)>,
    pub(super) preview: Option<(u64, String)>,
    peak: f32,
    metered: Option<Instant>,
    latest: Option<(u64, usize)>,
    sent: bool,
    pub(super) pending: Option<(u64, usize)>,
    pub(super) deferred: Option<(u64, usize, u64)>,
    pub(super) advanced: Option<Instant>,
    /// WebSocket answers run to completion even after the UI has moved on.
    pub(super) retiring: Vec<u64>,
}

impl Feedback {
    /// One peak per two 40 ms input chunks. A short burst between refreshes
    /// still appears. The native view draws the envelope, never synthesized speech.
    fn meter(&mut self, now: Instant, level: f32) -> Option<i32> {
        self.peak = self.peak.max(level);
        if self
            .metered
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(75))
        {
            return None;
        }
        self.metered = Some(now);
        Some(crate::level_meter::db(std::mem::take(&mut self.peak)))
    }

    pub(super) fn reset_words(&mut self) {
        self.direct = None;
        self.submission = None;
        self.preview = None;
        self.pending = None;
        self.deferred = None;
        if self.latest.take().is_some() && ui::has_front() {
            crate::mac::notify("voiceClear", json!(true));
        }
        self.sent = false;
    }
}

impl Agent {
    pub(super) fn live_meter(&mut self, peak: f32) {
        if ui::has_front()
            && (self.always().is_some() || self.open_mic() || self.press_to_submit() && self.key_is_down())
            && self.session.as_ref().is_some_and(|s| s.up)
            && let Some(db) = self.feedback.meter(Instant::now(), peak)
        {
            crate::mac::notify("voiceMeter", json!(db));
        }
    }

    pub(super) fn live_words(&mut self) {
        self.feedback.pending = None;
        if self.feedback.deferred.take().is_some() {
            // Do not use a decision for the old text to start newer speech.
            self.put_off = None;
        }
        if !ui::has_front() || (self.always().is_none() && !self.open_mic()) {
            return;
        }
        let t = &self.task;
        self.feedback.latest = Some((t.id, t.heard.len()));
        self.feedback.sent = false;
        crate::mac::notify("voiceWords", json!(excerpt(&t.utterance)));
    }

    // Only describe what happened to this exact revision. An older job
    // finishing is never a receipt for words spoken while it was running.
    pub(super) fn live_receipt(&mut self, state: &str) {
        if !self.feedback.sent
            && self.feedback.latest == Some((self.task.id, self.task.heard.len()))
        {
            self.feedback.sent = state == "sent";
            crate::mac::notify("voiceReceipt", json!(state));
        }
    }

    pub(super) fn live_stage(&self) -> &'static str {
        let t = &self.task;
        if self.paused.is_some() {
            return "control";
        }
        if self.switching.is_some() {
            return "switch";
        }
        if self.put_off.is_some() {
            return "frame";
        }
        if self.confirm.is_some() {
            return "confirm";
        }
        if let Some(a) = &self.acting {
            if self.marking.is_some() {
                return "mark";
            }
            let action = a
                .running
                .and_then(|id| t.steps.iter().rev().find(|s| s.id == id))
                .and_then(|s| s.acts.first());
            return match action {
                Some(Action::Scroll { .. }) => "scroll",
                Some(Action::Type { .. } | Action::Hotkey { .. }) => "type",
                Some(Action::OpenApp { .. }) => "launch",
                Some(Action::Wait { .. } | Action::Pause { .. }) => "wait",
                Some(
                    Action::Click { .. } | Action::DoubleClick { .. } | Action::RightClick { .. },
                ) => "click",
                Some(Action::Move { .. } | Action::Drag { .. }) => "move",
                _ if a.idle.is_some() => "check",
                _ => "act",
            };
        }
        if t.finished.is_some() {
            return "idle";
        }
        if self
            .flights
            .values()
            .any(|f| !f.used && !f.quick && f.ahead.is_none())
        {
            return if self.dirty && self.feedback.pending.is_some() {
                "update"
            } else if self.sharp || self.closer.is_some() {
                "detail"
            } else if t.steps.last().is_some_and(|s| s.unmoved) {
                "check"
            } else {
                "locate"
            };
        }
        if t.waiting.is_some() || t.settling.is_some() || self.look.is_some() {
            return "wait";
        }
        if t.step || t.resting {
            return "user";
        }
        if self.held.is_some() || self.dirty {
            return "update";
        }
        if t.again.is_some() {
            return "retry";
        }
        if self.flights.values().any(|f| f.quick && !f.used) {
            return "plan";
        }
        "idle"
    }
}

/// Ephemeral local text only. Drop control characters and hide common
/// credentials, numeric codes and long opaque tokens before crossing the bridge.
pub(super) fn excerpt(phrase: &str) -> String {
    let lower = phrase.to_ascii_lowercase();
    if [
        "密码",
        "验证码",
        "密钥",
        "口令",
        "password",
        "passcode",
        "api key",
        "api_key",
        "secret",
        "token",
        "sk-",
    ]
    .iter()
    .any(|w| lower.contains(w))
    {
        return String::new();
    }
    let mut digits = 0;
    let mut opaque = 0;
    for c in phrase.chars() {
        if c.is_numeric() {
            digits += 1;
        }
        opaque = if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
            opaque + 1
        } else {
            0
        };
        if digits >= 4 || opaque >= 22 {
            return String::new();
        }
    }
    ui::tail(phrase.trim(), 42)
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_live_excerpt_shows_newest_words_only() {
        let long = "第一件事先打开日历，然后在右边的那个窗口查看列表，接着切到第二屏";
        assert!(excerpt(long).ends_with("切到第二屏") && !excerpt(long).contains("第一件"));
        assert_eq!(excerpt("打开\n日历"), "打开日历");
        for secret in [
            "密码是蓝色",
            "输入 123 456",
            "API KEY abc",
            "sk-abcd",
            "abcdef0123456789abcdef",
        ] {
            assert!(excerpt(secret).is_empty());
        }
    }

    #[test]
    fn mac_live_meter_keeps_short_peaks_without_rebuilding_the_face() {
        let mut f = Feedback::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        assert!(f.meter(now, 0.).unwrap() < -70);
        assert_eq!(f.meter(at(40), 0.5), None);
        assert_eq!(f.meter(at(80), 0.), Some(-6));
        assert!(f.meter(at(160), 0.).unwrap() < -70);
    }
}
