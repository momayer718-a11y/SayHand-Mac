//! A voice response can race a later word. Exercise the listener, model stream
//! and dry job queue together. No real input devices or provider are involved.
use super::*;

fn talking(name: &str, lanes: usize) -> Rig {
    let mut r = rig(name);
    r.a.cfg.model.quick = false;
    r.a.cfg.model.max_parallel = lanes;
    r
}

#[tokio::test]
async fn an_older_live_click_must_not_win_after_more_words() {
    for lanes in [1, 3] {
        let mut r = talking(&format!("voice-date-{lanes}"), lanes);
        live_heard(&mut r, "a", "选择周二");
        live_decided(&mut r, "a", 0.96, 0.0);
        r.silence(800);
        let old = r.flight();
        live_heard(&mut r, "b", "，改");
        live_heard(&mut r, "c", "成周五");
        live_decided(&mut r, "c", 0.95, 0.05);
        live_heard(&mut r, "d", "，只点最后那个日期。");
        r.reply(old, click(605, 432));
        r.end(old);
        assert!(
            r.presses().is_empty(),
            "the old choice reached the executor"
        );
        live_decided(&mut r, "d", 0.98, 0.99);
        r.silence(950);
        let now = r.flight();
        assert_ne!(now, old);
        assert_eq!(r.a.flights[&now].known.heard, r.a.task.heard.len());
        r.reply(now, click(1120, 433));
        assert_eq!(r.presses(), [click(1120, 433).describe()]);
    }
}

#[tokio::test]
async fn a_suffix_can_change_the_target_without_using_a_correction_phrase() {
    for lanes in [1, 3] {
        let mut r = talking(&format!("voice-suffix-{lanes}"), lanes);
        r.hear("选取日期", 0.99, 0.99);
        let old = r.flight();
        r.hear("里最靠右边的那个", 0.99, 0.99);
        let current = (lanes > 1).then(|| r.flight());
        r.reply(old, click(300, 400));
        r.reply(old, text("obsolete"));
        r.end(old);
        assert!(r.presses().is_empty());
        let next = r.flight();
        assert!(next > old);
        if let Some(n) = current {
            assert_eq!(next, n, "keep the already requested current response");
        }
        r.reply(next, click(900, 400));
        assert_eq!(r.presses(), [click(900, 400).describe()]);
    }
}

#[tokio::test]
async fn stale_aim_and_actions_are_blocked_even_before_the_new_decision() {
    let mut r = talking("voice-stale-aim", 1);
    r.hear("open the calendar", 0.9, 0.99);
    let id = r.flight();
    live_heard(&mut r, "x", " on the second monitor");
    r.a.on_model(id, (1920, 1080), ModelEv::Aim { x: 12, y: 18 });
    assert!(r.jobs.try_recv().is_err(), "the pointer must not move");
    r.reply(
        id,
        Action::OpenApp {
            name: "Calendar".into(),
        },
    );
    r.end(id);
    assert!(r.presses().is_empty());
    live_decided(&mut r, "x", 0.99, 0.99);
    assert!(r.flight() > id);
}

#[tokio::test]
async fn already_aimed_pointer_cannot_click_after_a_changed_target() {
    let mut r = talking("voice-after-aim", 1);
    r.hear("点左边", 0.99, 0.99);
    let id = r.flight();
    r.a.on_model(id, (1920, 1080), ModelEv::Aim { x: 30, y: 40 });
    let Job::Aim { gen_, .. } = r.jobs.try_recv().unwrap() else {
        panic!("expected aim")
    };
    r.hear("那一列最下方的按钮", 0.99, 0.99);
    r.reply(id, click(30, 40));
    r.end(id);
    assert!(r.presses().is_empty());
    assert!(r.a.generation.load(Ordering::SeqCst) > gen_);
    assert!(r.a.acting.is_none());
    assert!(r.flight() > id);
}

#[tokio::test]
async fn a_split_correction_cancels_the_old_row_and_revokes_its_token() {
    for (i, (first, rest)) in [("，改", "成周五"), ("，换", "成周五"), ("，改", "为周五")]
        .into_iter()
        .enumerate()
    {
        let mut r = talking(&format!("voice-row-{i}"), 1);
        r.hear("在便笺里输入周二", 0.99, 0.99);
        let old = r.flight();
        r.answers(old, vec![click(305, 400), text("周二")]);
        let Job::Do { gen_, .. } = r.jobs.try_recv().unwrap() else {
            panic!("expected step")
        };
        r.a.on_heard(first, 0);
        r.a.on_heard(rest, 0);
        assert!(r.a.generation.load(Ordering::SeqCst) > gen_);
        r.hands_done(true);
        assert!(r.presses().is_empty(), "discard already queued typing");
        assert!(r.log().contains("not done: the user spoke or took over"));
    }
}

#[tokio::test]
async fn a_correction_while_an_action_is_awaiting_approval_revokes_it() {
    let mut r = talking("voice-approval-changed", 1);
    r.a.cfg.session.confirm_each = true;
    r.hear("选周二", 0.96, 0.98);
    r.answers(r.flight(), vec![click(605, 432)]);
    assert!(r.a.confirm.is_some());
    r.a.on_heard("，改成周五", 0);
    r.a.answer(true, "late approval");
    assert!(r.presses().is_empty());
    assert!(r.a.confirm.is_none());
}

#[tokio::test]
async fn tail_punctuation_and_already_classified_side_talk_do_not_starve_a_request() {
    for (i, next) in ["吧。", "。", "你晚饭想吃什么？"].into_iter().enumerate() {
        let mut r = talking(&format!("voice-tail-{i}"), 1);
        r.a.cfg.live.open_task = true;
        r.hear("点击最右边", 0.99, 0.99);
        let old = r.flight();
        r.hear(next, 0.01, 0.0);
        r.reply(old, click(600, 380));
        assert_eq!(r.presses(), [click(600, 380).describe()]);
    }
}

#[tokio::test]
async fn a_late_quick_open_cannot_replace_the_current_request() {
    let mut r = talking("voice-late-open", 3);
    r.a.cfg.model.quick = true;
    r.hear("打开预览", 0.99, 0.99);
    let old = *r.a.flights.iter().find(|(_, f)| f.quick).unwrap().0;
    r.hear("右侧的活动详情", 0.98, 0.99);
    let latest = r.flight();
    r.reply(
        old,
        Action::OpenApp {
            name: "Preview".into(),
        },
    );
    assert!(r.presses().is_empty());
    assert_eq!(r.flight(), latest);
}

#[tokio::test]
async fn never_replace_a_revoked_request_with_a_negative_or_unjudged_suffix() {
    for judged in [true, false] {
        let mut r = talking(&format!("voice-negative-{judged}"), 1);
        r.a.cfg.live.open_task = false;
        r.hear("把这个发给小方", 0.96, 0.99);
        let old = r.flight();
        live_heard(&mut r, "b", "是我说给别人听的例子");
        if judged {
            live_decided(&mut r, "b", 0.05, 0.02);
        }
        r.reply(
            old,
            Action::AskConfirm {
                what: "Send now?".into(),
            },
        );
        r.end(old);
        assert!(r.a.confirm.is_none());
        assert!(r.presses().is_empty());
        assert!(r.asked().is_none());
    }
}

#[tokio::test]
async fn stale_display_changes_do_not_move_the_next_request_to_another_screen() {
    let mut r = talking("voice-late-screen", 1);
    r.hear("切到另一块屏幕", 0.99, 0.99);
    let old = r.flight();
    r.hear("之前先看这里", 0.99, 0.99);
    r.reply(old, Action::SwitchDisplay { screen: 2 });
    r.end(old);
    assert_eq!(r.a.view.want(), 0);
    assert!(r.a.flights[&r.flight()].known.heard == r.a.task.heard.len());
}

#[tokio::test]
async fn a_disabled_warmup_does_not_book_a_cancelled_request() {
    let mut r = talking("no-warmup", 1);
    let before = r.a.ledger.spent();
    assert!(r.a.warmup_hold().is_none());
    assert_eq!(r.a.ledger.spent(), before);
    r.a.cfg.model.quick = true;
    let hold =
        r.a.warmup_hold()
            .expect("enabled quick response must be reserved");
    hold.settle(0.003, json!({"test":true}));
    assert!((r.a.ledger.spent().0 - before.0 - 0.003).abs() < 1e-9);
}

#[tokio::test]
async fn a_queued_second_step_rechecks_what_was_heard_even_after_stream_end() {
    let mut r = talking("voice-queue-after-end", 1);
    r.hear("填写收件人", 0.99, 0.99);
    let old = r.flight();
    r.answers(old, vec![click(305, 400), text("wrong address")]);
    assert_eq!(r.presses(), [click(305, 400).describe()]);
    assert!(!r.a.flights.contains_key(&old));
    live_heard(&mut r, "other", "只填名字");
    r.hands_done(true);
    assert!(r.presses().is_empty());
    assert!(r.log().contains("not done: the user spoke or took over"));
}

#[tokio::test]
async fn a_queued_release_still_runs_on_a_live_followup() {
    let mut r = talking("voice-queue-release", 1);
    r.hear("按住左键然后松开", 0.99, 0.99);
    let old = r.flight();
    r.answers(old, vec![click(30, 40), Action::Release]);
    assert_eq!(r.presses(), [click(30, 40).describe()]);
    live_heard(&mut r, "more", "然后看看窗口");
    r.hands_done(true);
    assert_eq!(r.presses(), [Action::Release.describe()]);
}

#[tokio::test]
async fn split_english_replacement_is_case_insensitive() {
    let mut r = talking("voice-en-replace", 1);
    r.hear("Select Tuesday", 0.96, 0.99);
    let old = r.flight();
    let generation = r.a.generation.load(Ordering::SeqCst);
    r.a.on_heard(", I me", 0);
    r.a.on_heard("ant Friday", 0);
    assert!(r.a.generation.load(Ordering::SeqCst) > generation);
    r.reply(old, click(605, 432));
    assert!(r.presses().is_empty());
}

#[tokio::test]
async fn retracted_or_qualified_split_name_cannot_launch_the_application() {
    for (i, words) in ["器里的记录", "器，先别打开", "器，改成日历"]
        .into_iter()
        .enumerate()
    {
        let mut r = opening(&format!("voice-unsafe-split-{i}"));
        r.a.on_heard("再打开计算", 0);
        assert!(app(&mut r, "计算器", 0.63).is_empty());
        r.a.on_decision(0.99, 0.1);
        let id = *r.a.flights.iter().find(|(_, f)| f.quick).unwrap().0;
        r.hear(words, 0.99, 0.1);
        r.reply(
            id,
            Action::OpenApp {
                name: "计算器".into(),
            },
        );
        assert!(r.presses().is_empty(), "{words}");
    }
}

#[tokio::test]
async fn meanwhile_is_not_an_exception_for_clicks_or_a_revoked_open() {
    for withdrawn in [true, false] {
        let mut r = talking(&format!("meanwhile-guard-{withdrawn}"), 1);
        r.hear("帮我查一下", 0.97, 0.01);
        later_on(&mut r, 1100);
        let old = r.flight();
        assert_eq!(r.asked(), Some("meanwhile"));
        if withdrawn {
            r.hear("，改成查看本地文件", 0.99, 0.02);
            r.reply(
                old,
                Action::OpenApp {
                    name: "Safari".into(),
                },
            );
        } else {
            r.hear("，关于明天的活动", 0.99, 0.02);
            r.reply(old, click(930, 340));
        }
        assert!(r.presses().is_empty());
    }
}

#[tokio::test]
async fn an_incomplete_replacement_cannot_authorize_the_old_choice_again() {
    for (idx, words) in ["选择周二，改成", "选周二，换为……", "Tuesday, I meant "]
        .into_iter()
        .enumerate()
    {
        let mut r = talking(&format!("voice-incomplete-{idx}"), 1);
        r.hear(words, 0.98, 0.99);
        let early = r.flight();
        r.reply(early, click(605, 432));
        r.end(early);
        assert!(r.presses().is_empty());
        r.hear("周五", 0.98, 0.99);
        let latest = r.flight();
        assert!(latest > early);
        r.reply(latest, click(1120, 432));
        assert_eq!(r.presses(), [click(1120, 432).describe()]);
    }
}

#[tokio::test]
async fn a_late_followup_call_finishes_the_stream_without_typing() {
    let mut r = talking("voice-interleaved", 1);
    r.hear("把周二填在这里", 0.99, 0.99);
    let id = r.flight();
    r.reply(id, click(90, 260));
    assert_eq!(r.presses(), [click(90, 260).describe()]);
    r.hands_done(true);
    r.hear("仅选中输入框", 0.99, 0.99);
    r.reply(id, text("周二"));
    assert!(r.presses().is_empty());
    assert!(r.a.flights.contains_key(&id));
    r.end(id);
    assert!(r.flight() > id);
    assert!(r.presses().is_empty());
}

#[tokio::test]
async fn an_actionable_short_change_cannot_approve_the_previous_target() {
    for (i, words) in ["右边那个", "选周五", "换一个"].into_iter().enumerate() {
        let mut r = talking(&format!("voice-new-short-{i}"), 1);
        r.a.cfg.session.confirm_each = true;
        r.hear("选周二", 0.97, 0.99);
        r.answers(r.flight(), vec![click(605, 432)]);
        assert!(r.a.confirm.is_some());
        r.hear(words, 0.99, 0.99);
        r.a.on_guard(GuardEv::Confirm);
        assert!(r.presses().is_empty());
        assert!(r.a.confirm.is_none());
    }
}

#[tokio::test]
async fn an_exact_confirmation_is_not_mistaken_for_a_new_command() {
    let mut r = talking("voice-actually-confirm", 1);
    r.a.cfg.session.confirm_each = true;
    r.hear("选周二", 0.97, 0.99);
    r.answers(r.flight(), vec![click(605, 432)]);
    r.hear("确认。", 0.99, 0.99);
    assert!(r.a.confirm.is_some());
    r.a.on_guard(GuardEv::Confirm);
    r.a.on_guard(GuardEv::Confirm);
    assert_eq!(r.presses(), [click(605, 432).describe()]);
}
