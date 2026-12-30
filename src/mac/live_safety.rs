//! Protect macOS desktop actions against replies based on an earlier Live transcript.
//! No wall-clock delay is added. A current answer can still act immediately.
use super::*;

impl Agent {
    /// One actionable revision can replace an obsolete visual request without
    /// waiting for the latter's first tool call. Never invent a decision from
    /// audio level, silence, a partial transcript, or an earlier task. Give
    /// neighboring deltas a chance to coalesce, and bound work on long speech.
    pub(super) fn advance_live_request(&mut self, now: Instant) {
        let Some(revision) = self.feedback.pending else {
            return;
        };
        let t = &self.task;
        if !self.dirty
            || self.always().is_none()
            || !self.session.as_ref().is_some_and(|s| s.up)
            || revision != (t.id, t.heard.len())
            || t.judged != revision.1
            || t.addressed < self.cfg.live.gate
            || !t.engaged
            || t.finished.is_some()
            || self.stopped
            || self.confirm.is_some()
            || self.paused.is_some()
            || self.acting.is_some()
            || self.marking.is_some()
            || self.switching.is_some()
            || self.picture().is_none()
            || self.held.is_some()
            || self.one_lane()
            || now.saturating_duration_since(t.last_heard) < Duration::from_millis(180)
            || self
                .feedback
                .advanced
                .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(950))
            || incomplete_replacement(&t.heard)
            || phrases::is_stop(&t.utterance)
            || phrases::is_finished(&t.utterance)
        {
            return;
        }
        // If a previous answer is already controlling the mouse, drawing,
        // holding keys, or has acted, its ordinary completion owns the next step.
        if !t.holding().is_empty() {
            return;
        }
        let mut count = 0;
        let mut retiring = Vec::new();
        for (&id, f) in self.flights.iter().filter(|(_, f)| !f.quick) {
            if f.won
                || f.used
                || f.looks()
                || f.ahead.is_some()
                || f.known.task != t.id
                || !f.current_at(self.generation.load(Ordering::SeqCst))
                || !self.superseded(f.known.heard, f.known.asked)
                || now.saturating_duration_since(f.t0) < Duration::from_millis(520)
            {
                return;
            }
            if f.abort.is_none() {
                retiring.push(id);
            }
            count += 1;
        }
        // At most two displaced requests can still be running on the wire
        // (a slow original plus its backup). Preserve the usual budget holds.
        if count == 0 || self.feedback.retiring.len() + retiring.len() > 2 {
            return;
        }
        self.feedback.retiring.extend(retiring);
        self.log.ev("live_advance", json!({
            "retired": count, "quiet_ms": now.saturating_duration_since(t.last_heard).as_millis()
        }));
        self.feedback.advanced = Some(now);
        self.drop_flights(|f| !f.quick);
        self.ask("new words");
    }

    /// An action can race the next transcript delta even when no explicit
    /// correction phrase was spoken. Only the overtaken response is retired.
    /// Keep current responses, display-only work, releases and usage events.
    pub(super) fn reject_old_live_action(&mut self, id: u64, event: &ModelEv) -> bool {
        if self.always().is_none() {
            return false;
        }
        match event {
            ModelEv::Aim { .. } => {}
            ModelEv::Call { action, .. } => match action {
                Action::Release | Action::Pause { .. } | Action::Wait { .. } => return false,
                Action::AskConfirm { .. } | Action::SwitchDisplay { .. } => {}
                _ if action.by_hand() => {}
                _ => return false,
            },
            _ => return false,
        }
        let Some(f) = self.flights.get(&id) else {
            return false;
        };
        if f.looks() || f.marks_epoch.is_some() || f.ahead.is_some() {
            return false;
        }
        let t = &self.task;
        let unfinished = incomplete_replacement(&t.heard);
        if !unfinished && f.known.task == t.id {
            if !self.superseded(f.known.heard, f.known.asked) {
                return false;
            }
            // A quick response may have heard just the start of the app
            // name. Require that the new words complete exactly that name.
            if f.quick
                && !f.used
                && self.live_opens()
                && !self.dirty
                && t.judged == t.heard.len()
                && t.addressed >= self.cfg.live.gate
                && let ModelEv::Call {
                    action: Action::OpenApp { name },
                    ..
                } = event
                && !t.named.contains(name)
                && completes_name(&t.heard, f.known.heard, name)
                && self
                    .flights
                    .iter()
                    .all(|(&other, next)| other == id || next.known.heard <= f.known.heard)
            {
                return false;
            }
            // "Meanwhile" is the deliberate head start for a long request.
            // An addressed continuation may still need a browser opened.
            // Never make this exception for a quick guess, another command,
            // a rejected decision, typing, or a pointer operation. Corrections
            // have already revoked these requests at transcript intake.
            if f.why == "meanwhile"
                && !f.quick
                && !f.used
                && !self.dirty
                && t.judged == t.heard.len()
                && t.addressed >= self.cfg.live.gate
                && self.flights.iter().all(|(&other, next)| {
                    other == id || next.quick || next.known.heard <= f.known.heard
                })
                && matches!(
                    event,
                    ModelEv::Call {
                        action: Action::OpenApp { .. },
                        ..
                    }
                )
            {
                return false;
            }
        }
        let ours = self.acting.as_ref().is_some_and(|a| a.flight == id);
        let retry = self.dirty || ours;
        self.log.ev(
            "superseded_action",
            json!({"id": id, "aim": matches!(event, ModelEv::Aim { .. })}),
        );
        if ours && f.used {
            // The first step has already been sent. Discard later calls from
            // this row, but let End finish the existing conversation before
            // asking about the new words. Never replay the completed step.
            if let ModelEv::Call { action, call, .. } = event {
                self.fates.push((
                    id,
                    call.clone(),
                    action.name(),
                    "not done: the user spoke or took over first".into(),
                ));
            }
            if let Some(a) = self.acting.as_mut() {
                a.closed = true;
            }
            self.next.none_comes();
            return true;
        }
        if ours {
            // Aim can already have reserved the pointer. Revoke that generation
            // as well. A job in progress reports its own disposition.
            self.interrupt();
            self.next.none_comes();
        } else if let Some(f) = self.flights.remove(&id) {
            self.see_out(id, &f);
        }
        let t = &self.task;
        let current = self.flights.values().any(|f| {
            !f.quick
                && !f.used
                && !f.looks()
                && f.known.task == t.id
                && f.known.heard == t.heard.len()
        });
        // In single-request mode a newer, actionable decision may have had
        // to queue behind this response. Do not turn unjudged speech into
        // an authorization merely because we freed the slot.
        if retry
            && !unfinished
            && !current
            && self.acting.is_none()
            && self.paused.is_none()
            && self.confirm.is_none()
            && t.finished.is_none()
            && !self.stopped
            && t.judged == t.heard.len()
            && t.addressed >= self.cfg.live.gate
        {
            self.ask("new words");
        }
        true
    }

    /// A short, actionable change of target may contain no correction
    /// phrase. It still invalidates an exact local job (not a model's
    /// question, which has its own whole-phrase confirmation rules).
    pub(super) fn withdraw_changed_approval(&mut self) -> bool {
        if self.always().is_none() {
            return false;
        }
        let Some(c) = self.confirm.as_ref().filter(|c| {
            c.consent
                .as_ref()
                .is_some_and(|scope| scope.pending.is_some())
        }) else {
            return false;
        };
        let said = self.task.since(c.heard);
        if self.task.nothing_new(said) || phrases::is_confirm(said) {
            return false;
        }
        self.answer(false, "pending action withdrawn by new command");
        true
    }

    /// A replacement can arrive split across deltas, even as a previous
    /// answer is moving the pointer, typing, or awaiting local approval.
    pub(super) fn new_live_target(&mut self, added: usize, by_task: bool) -> bool {
        if self.always().is_none() {
            return false;
        }
        let replaced = replacement(&self.task.heard, added);
        // A local, pending job cannot wait for a refusal to finish.
        // A model question has no executable job and still uses the
        // ordinary whole-phrase yes/no recognizer.
        if self
            .confirm
            .as_ref()
            .and_then(|c| c.consent.as_ref())
            .is_some_and(|scope| {
                replaced
                    || (scope.pending.is_some() && phrases::turned_around(&self.task.heard, added))
            })
        {
            self.answer(false, "withdrawn by new speech");
            return true;
        }
        if !replaced {
            return false;
        }
        if self.live_opens() {
            self.turned = Some(Instant::now());
        }
        if self.confirm.is_none() && (self.acting.is_some() || !self.flights.is_empty()) {
            self.log.ev("turned_around", json!({"replacement": true}));
            self.interrupt();
            self.next.none_comes();
            self.halted = true;
            if !by_task {
                self.unname();
            }
        }
        // Do not launch a new action on an unfinished "change it to ...".
        // The next decision, delegation or normal pause supplies the target.
        true
    }
}

fn replacement(heard: &str, added: usize) -> bool {
    let old = heard.len().saturating_sub(added);
    // Only scan the overlap and the newest delta in a long conversation.
    let start = heard.floor_char_boundary(old.saturating_sub(32));
    let tail = heard[start..].to_ascii_lowercase();
    let new = old - start;
    [
        "改成",
        "改为",
        "换成",
        "换为",
        "改选",
        "改点",
        "更正为",
        "改到",
        "换到",
        "换个",
        "改用",
        "我是说",
        "我说的是",
        "先不要",
        "i meant ",
        "change it to ",
        "switch to ",
        "actually, ",
        "instead of ",
        "cancel that",
        "don't click",
    ]
    .iter()
    .any(|p| {
        tail.rfind(p).is_some_and(|i| {
            i + p.len() > new
                && (!p.is_ascii()
                    || tail[..i]
                        .chars()
                        .next_back()
                        .is_none_or(|c| !c.is_ascii_alphanumeric()))
        })
    })
}

fn completes_name(heard: &str, previous: usize, name: &str) -> bool {
    let Some(at) = heard.rfind(name) else {
        return false;
    };
    let after = at + name.len();
    if at >= previous || after <= previous {
        return false;
    }
    let suffix = heard[after..].trim_matches(|c: char| c.is_whitespace() || "，。,.、".contains(c));
    matches!(suffix, "" | "然后" | "接着" | "and" | "then" | "and then")
}

/// No click, switch or text on an incomplete "change it to ..." even
/// if the provider prematurely marks the prefix as actionable.
fn incomplete_replacement(heard: &str) -> bool {
    let end =
        heard.trim_end_matches(|c: char| c.is_whitespace() || "，。…、:：,.!?！？".contains(c));
    let start = end.floor_char_boundary(end.len().saturating_sub(32));
    let tail = end[start..].to_ascii_lowercase();
    [
        "改成",
        "改为",
        "换成",
        "换为",
        "改选",
        "改点",
        "更正为",
        "改到",
        "换到",
        "换个",
        "改用",
        "我是说",
        "我说的是",
        "i meant",
        "change it to",
        "switch to",
        "instead of",
        "actually",
        "cancel that",
        "don't click",
        "先别",
        "别点",
        "别动",
        "先不要",
        "不对",
        "说错",
    ]
    .iter()
    .any(|s| tail.ends_with(s))
}
