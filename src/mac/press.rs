//! A held key is one independent utterance. The order in which network
//! callbacks arrive must never become the order of the user's commands.
use super::*;
use crate::mac::speech::{Decoder, Pool, Words};

const RECEIPT: Duration = Duration::from_millis(4500);

#[derive(Default)]
pub(super) struct Recording {
    pub(super) writer: Option<AbortHandle>,
    pub(super) released: Option<Instant>,
    preview: Option<String>,
    queued: bool,
    urgent: bool,
    // Only complete results can enter this pair. Preview characters never
    // grant eligibility, even if they happen to match in both decoders.
    finals: [Option<String>; 2],
    remote: Option<String>,
    bilingual: bool,
    pub(super) local: bool,
    voiced: bool,
    interrupted: bool,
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

// Both models must return exactly the same full utterance. In particular,
// do not discard digits, punctuation, spaces in names or a negation. Keep
// difficult requests and consent on the configured transcription path.
fn agreed(a: &str, b: &str, remote: Option<&str>) -> bool {
    if a.is_empty()
        || a != b
        || a.chars().any(char::is_control)
        || remote.is_some_and(|r| rest(a, r).is_none())
    {
        return false;
    }
    if phrases::is_stop(a) {
        return true;
    }
    if !(3..=56).contains(&a.chars().count())
        || phrases::is_confirm(a)
        || phrases::is_refusal(a)
        || phrases::turned_around(a, a.len())
        || live_feedback::excerpt(a).is_empty()
    {
        return false;
    }
    let text = a.to_ascii_lowercase();
    // Limit local submission to everyday commands. A confirmation is
    // never answered by these two models, regardless of the command text.
    let cmd = text.trim_start_matches("请").trim_start_matches("帮我");
    [
        "打开",
        "启动",
        "切到",
        "切换",
        "点",
        "双击",
        "查看",
        "看一下",
        "找",
        "搜索",
        "滚动",
        "往上",
        "往下",
        "向上",
        "向下",
        "放大",
        "缩小",
        "显示",
        "选中",
        "选择",
        "标出",
        "指出",
        "移动",
        "把",
        "在",
        "输入",
        "复制",
        "翻到",
        "回到",
        "open ",
        "show ",
        "find ",
        "scroll ",
        "click ",
        "switch ",
    ]
    .iter()
    .any(|s| cmd.starts_with(s) && cmd.len() > s.len())
        && ![
            "不", "别", "改口", "改成", "改为", "换成", "等一", "确认", "确定", "允许", "同意",
            "授权", "批准", "发送", "发给", "发布", "提交", "删除", "清空", "移除", "清除", "卸载",
            "支付", "付款", "转账", "买", "下单", "密码", "账户", "登录", "退出", "终端", "运行",
            "执行", "覆盖", "保存", "分享", "上传", "安装", "回车", "confirm", "allow", "approve",
            "send", "submit", "delete", "remove", "erase", "pay", "purchase", "buy", "accept",
            "terminal", "enter", "password",
        ]
        .iter()
        .any(|s| text.contains(s))
}

// Deliberately exact. A longer sentence, an arbitrary bundle identifier,
// a website, or an ambiguous "browser" still needs the regular planner.
fn system_app(words: &str) -> Option<&'static str> {
    let cmd = words.strip_prefix("请").unwrap_or(words);
    let cmd = cmd.strip_prefix("帮我").unwrap_or(cmd);
    let name = cmd
        .strip_prefix("打开")
        .or_else(|| cmd.strip_prefix("启动"))?;
    Some(match name {
        "日历" => "com.apple.iCal",
        "计算器" => "com.apple.calculator",
        "备忘录" => "com.apple.Notes",
        "访达" => "com.apple.finder",
        "文本编辑" => "com.apple.TextEdit",
        "预览" => "com.apple.Preview",
        "系统设置" => "com.apple.systempreferences",
        "提醒事项" => "com.apple.reminders",
        "时钟" => "com.apple.clock",
        "天气" => "com.apple.weather",
        "地图" => "com.apple.Maps",
        _ => return None,
    })
}

impl Agent {
    pub(in crate::agent) fn press_audio_status(&mut self, id: u64, event: &AudioEv) {
        let Some(t) = self
            .talks
            .iter_mut()
            .find(|t| t.id == id && t.held.is_some())
        else {
            return;
        };
        match event {
            AudioEv::Level(peak) if !t.press.voiced && *peak >= crate::level_meter::VOICE => {
                t.press.voiced = true;
                self.log.ev(
                    "hold_voice",
                    json!({"id":id,"ms":t.since.elapsed().as_millis()}),
                );
            }
            AudioEv::Lost(_) | AudioEv::Glitch => t.press.interrupted = true,
            _ => {}
        }
    }

    pub(super) fn try_hold_app(&mut self, words: &str) -> bool {
        if !self.press_to_submit()
            || self.session.is_none()
            || self.acting.is_some()
            || self.confirm.is_some()
            || self.paused.is_some()
            || self.switching.is_some()
            || self.kept.any()
            || self.teaching()
            || !self.task.holding().is_empty()
            || self.marking.is_some()
            || self.ledger.exhausted()
        {
            return false;
        }
        let Some(name) = system_app(words) else {
            return false;
        };
        let Some(frame) = self.picture() else {
            return false;
        };
        let id = self.dispatch_open_app(name.to_owned(), frame, Instant::now(), "local");
        if !self.acting.as_ref().is_some_and(|a| a.flight == id) {
            return false;
        }
        self.feedback.direct = Some(id);
        self.log.ev("hold_direct", json!({"flight":id}));
        true
    }

    pub(in crate::agent) async fn warm_captions(&mut self) {
        if !self.press_to_submit() || !self.cfg.session.fast_hold {
            return;
        }
        let simulated = self.opts.sim.is_some();
        // Existing deterministic WAV/provider fixtures must not silently
        // acquire a different recognizer when run from a complete bundle.
        if simulated || matches!(self.opts.source, Source::Wav(_)) {
            if !(simulated
                && matches!(self.opts.source, Source::Wav(_))
                && std::env::var_os("SAYHAND_SIM_LOCAL_SPEECH").as_deref() == Some("1".as_ref()))
            {
                return;
            }
        }
        let Ok(to) = self.cfg.transcriber() else {
            return;
        };
        if !to.languages.is_empty() && !to.languages.iter().any(|s| s.starts_with("zh")) {
            return;
        }
        self.feedback.captions = Pool::load(self.tx.clone(), self.log.clone(), simulated).await;
    }

    pub(in crate::agent) fn local_speech(&mut self, id: u64, words: Words) {
        if !self.press_to_submit() || !self.cfg.session.fast_hold || self.session.is_none() {
            return;
        }
        let Words {
            decoder,
            text,
            complete,
        } = words;
        let Some(t) = self
            .talks
            .iter_mut()
            .find(|t| t.id == id && !t.typed && t.words.is_none())
        else {
            return;
        };
        if !complete {
            if t.held.is_some() && t.press.voiced {
                self.caption(id, text, Some(decoder));
            }
            return;
        }
        let Some(up) = t.press.released else { return };
        if t.held.is_some()
            || !t.open
            || !t.press.voiced
            || t.press.interrupted
            || up.saturating_duration_since(t.since) < TAP
            || up.saturating_duration_since(t.since) > Duration::from_secs(15)
            || self.confirm.is_some()
            || self.paused.is_some()
            || self.switching.is_some()
        {
            return;
        }
        let i = usize::from(decoder == Decoder::Bilingual);
        if t.press.finals[i].is_some() {
            return;
        }
        t.press.finals[i] = Some(text.trim().to_owned());
        let [Some(a), Some(b)] = &t.press.finals else {
            return;
        };
        let eligible = agreed(a, b, t.press.remote.as_deref());
        self.log.ev(
            "hold_checked",
            json!({"id":id,"ms":up.elapsed().as_millis(),
            "agree":a==b,"eligible":eligible}),
        );
        if eligible {
            let result = a.clone();
            t.press.local = true;
            self.finish_press(id, Ok(result), None);
        } else if a == b
            && t.press
                .remote
                .as_deref()
                .is_none_or(|r| rest(a, r).is_some())
        {
            // Show the end of the sentence even while a correction or a
            // sensitive instruction is waiting for the provider. This text
            // has no authority to answer a confirmation or wake the queue.
            let result = a.clone();
            self.caption(id, result, Some(Decoder::Bilingual));
        }
    }

    pub(super) fn preview_press(&mut self, id: u64, words: String) {
        self.caption(id, words, None);
    }

    fn caption(&mut self, id: u64, words: String, decoder: Option<Decoder>) {
        let Some(t) = self
            .talks
            .iter_mut()
            .find(|t| t.id == id && !t.typed && t.words.is_none())
        else {
            return;
        };
        if words.trim().is_empty() {
            return;
        }
        if decoder.is_none() {
            t.press.remote = Some(words.clone());
        }
        let english = decoder == Some(Decoder::Bilingual)
            && words.is_ascii()
            && words.bytes().filter(u8::is_ascii_alphabetic).count() >= 2;
        t.press.bilingual |= english;
        if words == t.so_far || (t.press.bilingual && decoder == Some(Decoder::Mandarin)) {
            return;
        }
        // A slower decoder can be a few words behind. Never rewind the
        // visible caption to a prefix while waiting for the final result.
        let count = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).count();
        if !english
            && (count(&words) < count(&t.so_far)
                || decoder.is_some() && count(&words) == count(&t.so_far))
        {
            return;
        }
        if t.press.preview.is_none() {
            self.log.ev(
                "hold_partial",
                json!({"id":id, "ms":t.since.elapsed().as_millis(), "held": t.held.is_some(),
                    "source": decoder.map_or("provider", Decoder::name)}),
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
            json!({"id":t.id,"queued":t.press.queued,"local":t.press.local,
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
