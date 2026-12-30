//! Press/release through the real Mac keyboard bridge, WAV capture, a local
//! streaming transcriber, and the same agent that submits executor jobs.
//! No system event tap, real screen, live microphone, or model key is used.
use super::*;
use crate::mac::speech::{Decoder, Words};
use futures_util::{SinkExt, StreamExt};
use std::sync::atomic::AtomicUsize;
use tokio_tungstenite::tungstenite::Message;

const ORDERS: [&str; 3] = ["打开日历", "切到周视图", "查看周三下午"];

fn decoded(id: u64, decoder: Decoder, text: &str, complete: bool) -> Ev {
    Ev::LocalSpeech(
        id,
        Words {
            decoder,
            text: text.to_owned(),
            complete,
        },
    )
}

fn pair(r: &mut Rig, id: u64, text: &str) {
    for d in [Decoder::Bilingual, Decoder::Mandarin] {
        r.a.on(decoded(id, d, text, true));
    }
}

async fn say(r: &mut Rig, words: &str) -> u64 {
    let id = r.press();
    r.a.on(Ev::PressAudio(id, AudioEv::Level(0.2)));
    r.a.on(decoded(id, Decoder::Mandarin, words, false));
    tokio::time::sleep(Duration::from_millis(420)).await;
    assert_eq!(r.a.press_preview(id), Some(words));
    r.a.on(Ev::Guard(GuardEv::Talk(false)));
    id
}

#[tokio::test]
async fn mac_fast_hold_waits_for_release_both_finals_and_only_runs_once() {
    let mut r = held_in_pieces("fast-release");
    let id = r.press();
    r.a.on(Ev::PressAudio(id, AudioEv::Level(0.2)));
    r.a.on(decoded(id, Decoder::Mandarin, "打开日历", false));
    r.a.on(decoded(id, Decoder::Bilingual, "打开", false));
    r.a.on(Ev::SoFar(id, "打开".into()));
    assert_eq!(r.a.press_preview(id), Some("打开日历"));
    pair(&mut r, id, "打开日历");
    assert!(r.presses().is_empty() && r.a.task.heard.is_empty());
    tokio::time::sleep(Duration::from_millis(420)).await;
    r.a.on(Ev::Guard(GuardEv::Talk(false)));
    for _ in 0..2 {
        r.a.on(decoded(id, Decoder::Mandarin, "打开日历", true));
    }
    assert!(r.presses().is_empty() && r.a.task.heard.is_empty());
    r.a.on(decoded(id, Decoder::Bilingual, "打开日历", true));
    assert_eq!(r.presses(), [r#"open_app("com.apple.iCal")"#]);
    r.hands_done(true);
    r.written_down(id, Ok("重复提交"));
    pair(&mut r, id, "打开计算器");
    assert!(r.presses().is_empty() && r.a.task.finished.is_some());
    assert_eq!(r.a.task.heard, "打开日历");
    assert_eq!(r.written().matches("\"hold_submitted\"").count(), 1);
    assert!(
        r.whys().is_empty(),
        "verified launch needs no model request"
    );
}

#[tokio::test]
async fn mac_fast_hold_has_no_authority_over_confirmations() {
    let mut r = held_in_pieces("fast-consent");
    r.a.cfg.session.confirm_each = true;
    let id = say(&mut r, "请打开计算器").await;
    pair(&mut r, id, "请打开计算器");
    assert!(r.presses().is_empty() && r.a.confirm.is_some());
    let next = say(&mut r, "确认").await;
    pair(&mut r, next, "确认");
    assert!(r.presses().is_empty() && r.a.confirm.is_some());
    r.written_down(next, Ok("不确认"));
    assert!(r.presses().is_empty());
}

#[tokio::test]
async fn mac_fast_hold_disagreement_and_conflicting_remote_wait_for_provider() {
    let mut r = held_in_pieces("fast-disagree");
    let id = say(&mut r, "打开日历").await;
    r.a.on(decoded(id, Decoder::Bilingual, "打开日历", true));
    r.a.on(decoded(id, Decoder::Mandarin, "打开日记", true));
    assert_eq!(state(&r).phase, "finalizing");
    r.written_down(id, Ok("打开日历然后切到周视图"));
    assert!(r.presses().is_empty());
    assert_eq!(r.whys(), ["speech"]);
    assert_eq!(r.a.task.heard, "打开日历然后切到周视图");
    let mut r = held_in_pieces("fast-conflict");
    let id = say(&mut r, "打开日历").await;
    r.a.on(Ev::SoFar(id, "不要打开日历".to_owned()));
    pair(&mut r, id, "打开日历");
    assert!(r.a.task.heard.is_empty() && r.presses().is_empty());
    r.written_down(id, Ok("停止"));
    assert!(r.presses().is_empty());
}

#[tokio::test]
async fn mac_fast_hold_queues_each_new_press_during_a_direct_action() {
    let mut r = held_in_pieces("fast-queue");
    let id = say(&mut r, "打开日历").await;
    pair(&mut r, id, "打开日历");
    assert_eq!(r.presses(), [r#"open_app("com.apple.iCal")"#]);
    let second = say(&mut r, "打开计算器").await;
    pair(&mut r, second, "打开计算器");
    let third = say(&mut r, "点击搜索按钮").await;
    pair(&mut r, third, "点击搜索按钮");
    assert_eq!(state(&r).queued, 2);
    assert!(r.presses().is_empty());
    r.hands_done(true);
    r.a.on_tick();
    assert_eq!(r.presses(), [r#"open_app("com.apple.calculator")"#]);
    assert_eq!(state(&r).queued, 1);
    r.hands_done(true);
    r.a.on_tick();
    assert_eq!(r.a.task.heard, "打开日历\n打开计算器\n点击搜索按钮");
    assert_eq!(r.whys(), ["speech"]);
    assert_eq!(r.written().matches("\"hold_submitted\"").count(), 3);
    if crate::mac::speech::Pool::bundled().is_some() {
        exercise_packaged_recognizers().await;
    }
}

// Optional extension of the deterministic FIFO test. A full build supplies
// its already-verified bundle through SAYHAND_TEST_BUNDLE. Use the physical
// right-Option edge decoder, real time WAV playback, and the signed workers.
// Never install a system keyboard hook, record audio, or post real actions.
async fn exercise_packaged_recognizers() {
    let phrases = ["打开日历", "打开计算器", "点击右上角的搜索按钮"];
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", server.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((s, _)) = server.accept().await {
            tokio::spawn(async move {
                if let Ok(mut ws) = tokio_tungstenite::accept_async(s).await {
                    // The cloud never supplies a word in this test.
                    while let Some(Ok(_)) = ws.next().await {}
                }
            });
        }
    });
    let to = Transcribe {
        streaming_model: "local".into(),
        ..service::to(Api::OpenAi, &url)
    };
    let mut r = held(
        "option-local-asr",
        Some(Transcriber::new(to, Key::fake("local")).unwrap()),
    );
    let mut paths = Vec::new();
    for (n, phrase) in phrases.iter().enumerate() {
        let path = r.dir.join(format!("voice{n}.wav"));
        assert!(
            std::process::Command::new("/usr/bin/say")
                .args([
                    "-v",
                    "Tingting",
                    "-r",
                    "200",
                    "--file-format=WAVE",
                    "--data-format=LEI16@24000",
                    "-o"
                ])
                .arg(&path)
                .arg(phrase)
                .status()
                .unwrap()
                .success()
        );
        paths.push(path);
    }
    r.a.feedback.captions =
        crate::mac::speech::Pool::load(r.a.tx.clone(), r.a.log.clone(), true).await;
    let edges = crate::input_hook::right_option_edges(3);
    for (n, pair) in edges.chunks_exact(2).enumerate() {
        r.a.opts.source = Source::Wav(paths[n].clone());
        r.a.on(Ev::Guard(pair[0].clone()));
        let id = state(&r).id;
        let start = Instant::now();
        let mut first = None;
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let e = r._ev.recv().await.unwrap();
                if matches!(e, Ev::PressAudio(i, AudioEv::Ended) if i == id) {
                    break;
                }
                if matches!(
                    e,
                    Ev::PressAudio(..) | Ev::Written(..) | Ev::SoFar(..) | Ev::LocalSpeech(..)
                ) {
                    r.a.on(e);
                    if first.is_none() && r.a.press_preview(id).is_some_and(|s| !s.is_empty()) {
                        first = Some(start.elapsed());
                    }
                }
            }
        })
        .await
        .expect("WAV did not finish");
        assert!(first.is_some() && r.a.holding(id) && r.presses().is_empty());
        assert_eq!(state(&r).phase, "holding");
        if n > 0 {
            assert!(r.a.acting.is_some());
        }
        let up = Instant::now();
        r.a.on(Ev::Guard(pair[1].clone()));
        until(&mut r, "on-device final", |r| {
            if n == 0 {
                r.a.acting.is_some()
            } else {
                state(r).queued == n
            }
        })
        .await;
        println!(
            "PACKAGED_OPTION {} first_ms={} release_to_ready_ms={} queued={}",
            n + 1,
            first.unwrap().as_millis(),
            up.elapsed().as_millis(),
            state(&r).queued
        );
        if n == 0 {
            assert_eq!(r.presses(), [r#"open_app("com.apple.iCal")"#]);
        }
    }
    assert_eq!(r.a.task.heard, phrases[0]);
    r.hands_done(true);
    r.a.on_tick();
    assert_eq!(r.presses(), [r#"open_app("com.apple.calculator")"#]);
    r.hands_done(true);
    r.a.on_tick();
    assert_eq!(r.a.task.heard, phrases.join("\n"));
    assert_eq!(r.whys(), ["speech"]);
    assert_eq!(r.written().matches("\"hold_submitted\"").count(), 3);
    println!("PACKAGED_OPTION_OK");
}

#[tokio::test]
async fn mac_fast_hold_full_caption_does_not_authorize_an_uncertain_action() {
    let mut r = held_in_pieces("caption-only");
    let id = say(&mut r, "点击").await;
    pair(&mut r, id, "点击发送");
    assert_eq!(state(&r).phase, "finalizing");
    assert_eq!(r.a.press_preview(id), Some("点击发送"));
    assert!(r.a.task.heard.is_empty() && r.presses().is_empty());
    r.written_down(id, Ok("停止"));
    assert!(r.presses().is_empty());
}

#[tokio::test]
async fn mac_fast_hold_excludes_corrections_sensitive_actions_and_canceled_speech() {
    let mut r = held_in_pieces("fast-cancel");
    let id = say(&mut r, "打开日历").await;
    r.a.cancel_presses("test");
    pair(&mut r, id, "打开日历");
    assert!(r.a.task.heard.is_empty() && r.presses().is_empty());
    for s in [
        "点击发送",
        "打开日历算了改成计算器",
        "选择周二改成周五",
        "点击付款",
        "确认",
        "不要打开日历",
    ] {
        let id = say(&mut r, s).await;
        pair(&mut r, id, s);
        assert!(r.a.task.heard.is_empty() && r.presses().is_empty());
        r.a.cancel_presses("test");
    }
}

/// Hold the first commit until the second has finished. A worker that
/// serializes recognition behind execution or a previous commit deadlocks.
async fn delayed_service() -> (String, Arc<tokio::sync::Notify>) {
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", server.local_addr().unwrap());
    let resume = Arc::new(tokio::sync::Notify::new());
    let first = resume.clone();
    let counter = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        while let Ok((s, _)) = server.accept().await {
            let (counter, first) = (counter.clone(), first.clone());
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                let mut current = None;
                while let Some(Ok(Message::Text(t))) = ws.next().await {
                    let body: Value = serde_json::from_str(&t).unwrap();
                    let mut responses = Vec::new();
                    match body["type"].as_str() {
                        Some("input_audio_buffer.append") if current.is_none() => {
                            let n = counter.fetch_add(1, Ordering::SeqCst);
                            current = Some(n);
                            let (a, b) = ORDERS[n].split_at(6);
                            for part in [a, b] {
                                responses.push(json!({"type":"conversation.item.input_audio_transcription.delta","item_id":n.to_string(),"delta":part}));
                            }
                        }
                        Some("input_audio_buffer.commit") => {
                            let n = current.take().unwrap();
                            if n == 0 {
                                first.notified().await;
                            }
                            responses.push(json!({"type":"input_audio_buffer.committed","item_id":n.to_string()}));
                            responses.push(json!({"type":"conversation.item.input_audio_transcription.completed","item_id":n.to_string(),"transcript":format!("{}。", ORDERS[n])}));
                        }
                        _ => {}
                    }
                    for response in responses {
                        if ws.send(Message::text(response.to_string())).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    (url, resume)
}

async fn until(r: &mut Rig, what: &str, ready: impl Fn(&Rig) -> bool) {
    let waiting = async {
        while !ready(r) {
            let e = r._ev.recv().await.unwrap();
            // The vision and motor replies are supplied by the test. Nothing
            // is posted to macOS, even when a click is dispatched.
            if matches!(
                e,
                Ev::PressAudio(..)
                    | Ev::Audio(_)
                    | Ev::SoFar(..)
                    | Ev::Written(..)
                    | Ev::LocalSpeech(..)
            ) {
                r.a.on(e);
            }
        }
    };
    if tokio::time::timeout(Duration::from_secs(4), waiting)
        .await
        .is_err()
    {
        panic!("timed out waiting for {what}: {:?}", r.a.face().press);
    }
}

fn state(r: &Rig) -> ui::PressState {
    r.a.face().press.expect("press state in HUD")
}

fn complete(r: &mut Rig) {
    r.done(true);
    r.answers(r.flight(), vec![Action::Done]);
    r.a.advance_presses();
}

#[tokio::test]
async fn mac_three_right_option_presses_stream_while_previous_commits_and_acts() {
    let (url, first) = delayed_service().await;
    let to = Transcribe {
        streaming_model: "local".into(),
        ..service::to(Api::OpenAi, &url)
    };
    let mut r = held(
        "option-wav",
        Some(Transcriber::new(to, Key::fake("local")).unwrap()),
    );
    let path = r.dir.join("input.wav");
    std::fs::write(&path, crate::transcriber::wav(&service::speech(3.))).unwrap();
    r.a.opts.source = Source::Wav(path);
    r.a.cfg.provider.ahead = true;
    let events = crate::input_hook::right_option_edges(3);
    let mut ids = vec![];
    for (n, pair) in events.chunks_exact(2).enumerate() {
        r.a.on(Ev::Guard(pair[0].clone()));
        let id = state(&r).id;
        ids.push(id);
        assert_eq!(state(&r).phase, "opening");
        until(&mut r, "visible streaming caption", |r| {
            r.a.press_preview(id) == Some(ORDERS[n])
        })
        .await;
        assert_eq!(state(&r).phase, "holding");
        assert!(r.a.face().mic && !r.a.face().live);
        assert!(r.presses().is_empty());
        if n < 2 {
            assert!(r.a.task.heard.is_empty() && r.a.flights.is_empty());
        } else {
            assert_eq!(r.a.face().stage, "click");
            assert_eq!(r.a.task.heard, "打开日历。");
            // A delayed old event cannot open, release or caption this mic.
            r.a.opts.autostart = true;
            r.a.on(Ev::PressAudio(ids[0], AudioEv::Ended));
            r.a.on(Ev::SoFar(ids[0], "旧的字幕".into()));
            assert!(r.a.holding(id));
            assert_eq!(r.a.press_preview(id), Some(ORDERS[n]));
        }
        r.a.on(Ev::Guard(pair[1].clone()));
        assert_eq!(state(&r).phase, "finalizing");
        assert!(!r.a.face().mic);
        if n == 1 {
            until(&mut r, "second final before first", |r| {
                state(r).queued == 1
            })
            .await;
            assert!(r.a.task.heard.is_empty() && r.a.flights.is_empty());
            first.notify_one();
            until(&mut r, "first submission", |r| !r.a.task.heard.is_empty()).await;
            assert_eq!(r.a.task.heard, "打开日历。");
            assert_eq!(
                state(&r).id,
                id,
                "a late receipt never hides a newer command"
            );
            r.reply(r.flight(), Action::Click { x: 100, y: 100 });
            assert_eq!(r.presses(), ["click(100, 100)"]);
        }
    }
    until(&mut r, "two queued while clicking", |r| {
        state(r).queued == 2
    })
    .await;
    assert_eq!(state(&r).phase, "queued");
    assert_eq!(r.a.task.heard, "打开日历。");
    complete(&mut r);
    assert_eq!(r.a.task.heard, "打开日历。\n切到周视图。");
    assert_eq!(state(&r).queued, 1);
    r.reply(r.flight(), Action::Click { x: 200, y: 100 });
    assert_eq!(r.presses(), ["click(200, 100)"]);
    complete(&mut r);
    assert_eq!(r.a.task.heard, "打开日历。\n切到周视图。\n查看周三下午。");
    assert_eq!(state(&r).phase, "submitted");
    r.reply(r.flight(), Action::Click { x: 300, y: 100 });
    assert_eq!(r.presses(), ["click(300, 100)"]);
    complete(&mut r);
    assert!(r.a.talks.is_empty() && r.a.task.finished.is_some());
    assert_eq!(r.written().matches("\"hold_partial\"").count(), 3);
    assert_eq!(r.written().matches("\"hold_release\"").count(), 3);
    assert_eq!(r.written().matches("\"hold_submitted\"").count(), 3);
}

fn release(r: &mut Rig, text: &str) -> u64 {
    let id = r.press();
    r.a.on(Ev::SoFar(id, text.into()));
    r.a.on(Ev::Guard(GuardEv::Talk(false)));
    r.written_down(id, Ok(text));
    id
}

#[tokio::test]
async fn mac_only_a_released_final_can_act_even_if_preview_was_clear() {
    let mut r = held_in_pieces("release-only");
    r.a.cfg.provider.ahead = true;
    let id = r.press();
    r.a.on(Ev::Guard(GuardEv::Talk(true)));
    assert_eq!(state(&r).id, id, "no duplicate press");
    for s in ["停", "停车场", "停车场在哪"] {
        r.a.on(Ev::SoFar(id, s.into()));
        r.a.on(Ev::Clear(id, s.len(), Ok(true)));
        r.silence(3000);
        assert_eq!(r.a.press_preview(id), Some(s));
        assert!(r.a.task.heard.is_empty() && r.a.flights.is_empty() && !r.a.stopped);
    }
    r.written_down(id, Ok("停车场在哪里？"));
    assert!(r.presses().is_empty() && r.a.flights.is_empty() && r.a.holding(id));
    r.a.on(Ev::Guard(GuardEv::Talk(false)));
    assert_eq!(r.a.task.heard, "停车场在哪里？");
    assert_eq!(r.whys(), ["speech"]);
    r.written_down(id, Ok("重复提交"));
    r.a.on(Ev::Guard(GuardEv::Talk(false)));
    assert_eq!(r.a.task.heard, "停车场在哪里？");
    assert_eq!(r.written().matches("\"hold_submitted\"").count(), 1);
}

#[tokio::test]
async fn mac_second_press_keeps_the_rest_of_the_first_action_sequence() {
    let mut r = held_in_pieces("keep-actions");
    release(&mut r, "点左边再点右边");
    let id = r.flight();
    for x in [100, 200] {
        r.reply(id, Action::Click { x, y: 100 });
    }
    release(&mut r, "然后打开日历");
    assert_eq!(state(&r).queued, 1);
    r.hands_done(true);
    assert_eq!(r.presses(), ["click(100, 100)", "click(200, 100)"]);
    complete(&mut r);
    assert_eq!(r.a.task.heard, "点左边再点右边\n然后打开日历");
    assert_eq!(r.whys(), ["speech"]);
}

#[tokio::test]
async fn mac_stop_takeover_and_close_drop_ready_and_late_commands() {
    for (i, ev) in [
        GuardEv::Stop,
        GuardEv::Halt,
        GuardEv::Takeover(Touch::Key),
        GuardEv::Toggle,
    ]
    .into_iter()
    .enumerate()
    {
        let mut r = held_in_pieces(&format!("drop-press-{i}"));
        release(&mut r, "打开日历");
        release(&mut r, "切换视图");
        let id = r.press();
        r.a.on(Ev::SoFar(id, "周三".into()));
        r.a.on(Ev::Guard(ev));
        r.a.on(Ev::Written(
            id,
            Err("转写失败".into()),
            Some(Arc::new(vec![1])),
        ));
        r.written_down(id, Ok("查周三"));
        assert!(r.a.unwritten.is_none() && r.a.talks.is_empty() && !r.a.key_is_down());
        assert!(!r.a.task.heard.contains("切换") && !r.a.task.heard.contains("周三"));
        assert_eq!(r.written().matches("\"hold_submitted\"").count(), 1);
    }
}

#[tokio::test]
async fn mac_stop_on_release_preempts_queue_and_ignores_unfinished_words() {
    let mut r = held_in_pieces("stop-press");
    release(&mut r, "打开日历");
    let pending = r.press();
    r.a.on_talk(false);
    let id = r.press();
    r.a.on(Ev::SoFar(id, "停".into()));
    r.silence(5000);
    assert!(!r.a.stopped && !r.a.flights.is_empty());
    r.a.on_talk(false);
    r.written_down(id, Ok("停。"));
    r.written_down(pending, Ok("滞后的消息"));
    assert!(r.a.stopped && r.a.talks.is_empty() && r.a.flights.is_empty());
    assert!(r.a.task.heard.is_empty());
}

#[tokio::test]
async fn mac_captions_redact_secrets_and_cancelled_shortcut_never_submits() {
    let mut r = held_in_pieces("redacted-press");
    let id = r.press();
    r.a.on(Ev::SoFar(id, "验证码是123456".into()));
    assert_eq!(r.a.press_preview(id), Some(""));
    assert!(
        !serde_json::to_string(&r.a.face())
            .unwrap()
            .contains("123456")
    );
    assert!(!r.written().contains("123456"));
    r.a.on(Ev::Guard(GuardEv::NoTalk));
    r.written_down(id, Ok("不应执行"));
    assert!(r.a.flights.is_empty() && r.a.talks.is_empty());
}

#[tokio::test]
async fn mac_correction_requires_release_and_an_embedded_negative_still_queues() {
    let mut r = held_in_pieces("correction-press");
    release(&mut r, "打开日历");
    let old = r.flight();
    release(&mut r, "指出复制按钮，不要点击");
    assert_eq!(state(&r).queued, 1);
    assert_eq!(r.flight(), old);
    let id = r.press();
    r.a.on(Ev::SoFar(id, "不对，换成".into()));
    assert_eq!(r.flight(), old);
    r.a.on_talk(false);
    r.written_down(id, Ok("不对，换成周视图"));
    assert_eq!(state(&r).queued, 0);
    assert_eq!(r.a.task.heard, "打开日历\n不对，换成周视图");
    r.reply(old, Action::Click { x: 100, y: 100 });
    assert!(r.presses().is_empty());
}

#[tokio::test]
async fn mac_queue_advances_when_user_input_is_requested_and_receipt_expires() {
    let mut r = held_in_pieces("user-press");
    r.a.cfg.model.quick = false;
    release(&mut r, "搜索图片");
    let old = r.flight();
    release(&mut r, "搜索樱花");
    assert_eq!(state(&r).queued, 1);
    r.answers(old, vec![Action::Wait { on: WaitFor::User }]);
    r.a.on_tick();
    assert_eq!(r.a.task.heard, "搜索图片\n搜索樱花");
    assert_eq!(state(&r).phase, "submitted");
    r.a.feedback.submission.as_mut().unwrap().1 -= Duration::from_secs(5);
    r.a.on_tick();
    assert_eq!(state(&r).phase, "ready");
    r.answers(r.flight(), vec![Action::Done]);
    assert!(r.a.face().press.is_none());
}

#[tokio::test]
async fn mac_older_press_cannot_confirm_a_new_question() {
    let mut r = held_in_pieces("stale-confirm-press");
    release(&mut r, "把这封信发出去");
    let id = r.flight();
    let before = r.press();
    r.a.on_talk(false);
    r.reply(
        id,
        Action::AskConfirm {
            what: "发送邮件".into(),
        },
    );
    r.written_down(before, Ok("确认"));
    assert!(r.a.confirm.is_some() && !r.log().contains(CONFIRMED));
    let answer = r.press();
    r.a.on(Ev::SoFar(answer, "确认".into()));
    assert!(r.a.confirm.is_some());
    r.a.on_talk(false);
    r.written_down(answer, Ok("不要"));
    assert!(r.a.confirm.is_none() && !r.log().contains(CONFIRMED));
}
