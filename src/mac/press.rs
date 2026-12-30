//! A held key is one independent utterance. The order in which network
//! callbacks arrive must never become the order of the user's commands.
use super::*;

const RECEIPT: Duration = Duration::from_millis(4500);

#[derive(Default)]
pub(super) struct Recording {
    pub(super) writer: Option<AbortHandle>,
    pub(super) released: Option<Instant>,
    preview: Option<String>,
    queued: bool,
    urgent: bool,
}

impl Drop for Recording {
    fn drop(&mut self) {
        // Also closes the streaming order's reply channel. Do not retry a
        // canceled recording as an HTTP request in the background.
        if let Some(writer) = self.writer.take() {
            writer.abort();
        }
    }
}

fn urgent(words: &str) -> bool {
    // "指出复制按钮，不要点击" is an ordinary new instruction. Only a
    // leading correction or an explicit stop can supersede earlier turns.
    phrases::ends_in_stop(words) || phrases::begins_correction(words)
}

fn ready(t: &Talk) -> bool {
    t.held.is_none() && t.words.is_some()
}

impl Agent {
    pub(super) fn preview_press(&mut self, id: u64, words: String) {
        let Some(t) = self
            .talks
            .iter_mut()
            .find(|t| t.id == id && !t.typed && t.words.is_none())
        else {
            return;
        };
        if words.trim().is_empty() || words == t.so_far {
            return;
        }
        if t.press.preview.is_none() {
            self.log.ev(
                "hold_partial",
                json!({"id":id, "ms":t.since.elapsed().as_millis(), "held": t.held.is_some()}),
            );
        }
        t.press.preview = Some(live_feedback::excerpt(&words));
        t.so_far = words;
        if t.held.is_some() {
            self.last_voice = Instant::now();
        }
    }

    pub(super) fn finish_press(&mut self, id: u64, words: Result<String, String>, left: Unwritten) {
        let last = self.talks.back().is_some_and(|t| t.id == id);
        let Some(t) = self
            .talks
            .iter_mut()
            .find(|t| t.id == id && !t.typed && t.words.is_none())
        else {
            return;
        };
        if last {
            self.unwritten = left;
        }
        // A failed microphone can close itself. A successful reply cannot
        // act in place of a physical key-up, even if delivered early.
        if words.is_err() {
            t.held = None;
        }
        t.press.preview = words.as_deref().ok().map(live_feedback::excerpt);
        t.press.urgent = words.as_deref().is_ok_and(urgent);
        t.words = Some(words);
    }

    pub(in crate::agent) fn cancel_presses(&mut self, why: &str) {
        let count = self.talks.len();
        self.talks.clear();
        self.by_hand = None;
        self.unwritten = None;
        self.feedback.submission = None;
        self.feedback.preview = None;
        if count > 0 {
            self.log.ev("hold_cancel", json!({"count":count,"why":why}));
        }
    }

    fn previous_work_pending(&self) -> bool {
        let t = &self.task;
        if self.paused.is_some() || self.confirm.is_some() {
            return false;
        }
        if self.acting.is_some() || self.marking.is_some() {
            return true;
        }
        if !t.engaged || t.finished.is_some() {
            return false;
        }
        // Include the gaps between a click and its verification, a screen
        // change and the next reasoning step, and a scheduled retry.
        self.flights
            .values()
            .any(|f| !f.quick && !f.used && !f.looks() && f.ahead.is_none())
            || self.look.is_some()
            || self.held.is_some()
            || self.put_off.is_some()
            || t.settling.is_some()
            || t.waiting.is_some()
            || t.again.is_some()
            || (self.dirty && !t.resting && !t.step)
    }

    pub(in crate::agent) fn advance_presses(&mut self) {
        if !self.press_to_submit() {
            return;
        }
        if self
            .feedback
            .submission
            .as_ref()
            .is_some_and(|(_, at, _)| at.elapsed() >= RECEIPT)
        {
            self.feedback.submission = None;
        }
        if self.talks.is_empty() {
            return;
        }
        // Only a released, final correction may bypass an earlier request.
        // Stale callbacks cannot reinstate discarded speech or its retry.
        if let Some(i) = self.talks.iter().rposition(|t| ready(t) && t.press.urgent)
            && i > 0
        {
            self.talks.drain(..i);
            self.unwritten = None;
            self.log
                .ev("hold_cancel", json!({"count":i,"why":"correction"}));
        }
        if self.talks.front().is_some_and(ready) {
            self.pass_on();
        }
    }

    /// Called only for a completed, released head of the queue. Dequeue
    /// one command at a time, re-evaluating the work it started each time.
    pub(super) fn accept_press(&mut self) -> bool {
        let Some(t) = self.talks.front() else {
            return false;
        };
        if t.typed {
            return true;
        }
        let Some(Ok(_)) = t.words.as_ref() else {
            return true;
        };
        if !t.press.urgent && self.previous_work_pending() {
            if !t.press.queued {
                self.log.ev("hold_queued", json!({"id":t.id}));
                self.talks.front_mut().unwrap().press.queued = true;
            }
            return false;
        }
        self.log.ev(
            "hold_submitted",
            json!({"id":t.id,"queued":t.press.queued,
            "after_release_ms":t.press.released.map(|r|r.elapsed().as_millis())}),
        );
        self.feedback.submission = Some((
            t.id,
            Instant::now(),
            t.press.preview.clone().unwrap_or_default(),
        ));
        true
    }

    pub(in crate::agent) fn press_state(&self) -> Option<ui::PressState> {
        if !self.press_to_submit() {
            return None;
        }
        let queued = self
            .talks
            .iter()
            .filter(|t| !t.typed && ready(t) && matches!(t.words, Some(Ok(_))))
            .count();
        let (id, phase) = if let Some(t) = self.talks.iter().rev().find(|t| !t.typed) {
            let phase = if t.held.is_some() {
                if t.open { "holding" } else { "opening" }
            } else if t.words.is_none() {
                "finalizing"
            } else {
                "queued"
            };
            (t.id, phase)
        } else if let Some((id, _, _)) = &self.feedback.submission {
            (*id, "submitted")
        } else if self.bar().is_some_and(|b| b.stop) {
            (0, "ready")
        } else {
            return None;
        };
        Some(ui::PressState {
            id,
            phase,
            queued,
            key: keys::pretty(&self.cfg.hotkeys.talk),
            by_hand: self.by_hand.is_some(),
        })
    }

    pub(in crate::agent) fn press_preview(&self, id: u64) -> Option<&str> {
        self.talks
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.press.preview.as_deref())
            .or_else(|| {
                self.feedback
                    .submission
                    .as_ref()
                    .filter(|(i, _, _)| *i == id)
                    .map(|(_, _, s)| s.as_str())
            })
    }

    /// Send the face first. AppKit also verifies the id before painting.
    pub(in crate::agent) fn publish_preview(&mut self) {
        let Some(id) = self.face.press.as_ref().map(|p| p.id) else {
            self.feedback.preview = None;
            return;
        };
        let Some(text) = self.press_preview(id) else {
            self.feedback.preview = None;
            return;
        };
        if self
            .feedback
            .preview
            .as_ref()
            .is_some_and(|(i, s)| *i == id && s == text)
        {
            return;
        }
        crate::mac::notify("pressWords", json!({"id":id,"text":text}));
        self.feedback.preview = Some((id, text.to_owned()));
    }
}
