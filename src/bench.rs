//! Click accuracy and latency on still test pages, through the same request code the real loop uses.
use crate::action::Action;
use crate::config::{Api, Config};
use crate::vision::{Ask, Vision, ModelEv, client};
use crate::frame::{Frame, to_native};
use crate::auth::Auth;
use crate::ledger::Ledger;
use crate::log::Log;
use crate::prompts::{Case, Prompts};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

pub fn percentile(v: &mut [u64], p: f64) -> u64 {
    v.sort_unstable();
    if v.is_empty() { 0 } else { v[((v.len() - 1) as f64 * p).round() as usize] }
}

pub async fn run(cfg: Config, auth: Auth, prompts: Prompts, meta: &Path, dir: &Path, limit: Option<usize>) -> Result<()> {
    let pages: Value = serde_json::from_str(&std::fs::read_to_string(meta)?)?;
    // Validate the whole manifest before the first paid request. Never read
    // a screenshot outside the explicitly supplied test-data directory.
    let dir = dir.canonicalize()?;
    let pages = pages.as_object().context("应为 JSON 对象")?;
    for (page, targets) in pages {
        let file = dir.join(format!("{page}.png")).canonicalize()?;
        anyhow::ensure!(file.is_file() && file.starts_with(&dir), "图片不在指定目录内");
        for target in targets.as_array().context("应为 JSON 数组")? {
            let b = target["box"].as_array().context("缺少目标框")?;
            anyhow::ensure!(b.len()==4 && b.iter().all(|n|n.as_f64().is_some_and(|v|v.is_finite() && v>=0.0))
                && b[0].as_f64()<=b[2].as_f64() && b[1].as_f64()<=b[3].as_f64(), "目标框应为 [左, 上, 右, 下]");
        }
    }
    let logs = Path::new(&cfg.log.dir);
    let log = Log::open(logs, cfg.log.text)?;
    let ledger = Ledger::open(&logs.join("costs.jsonl"), cfg.budget.for_tests(), cfg.provider.price.clone())?.on_plan(auth.plan().is_some());
    let vision = Vision { http: client()?, auth, provider: cfg.provider.clone(), quality: cfg.screen.jpeg_quality, prompts: Arc::new(prompts), case: Case { small: cfg.provider.small_height > 0, parts: cfg.provider.api == Api::DeepSeek, twice: cfg.provider.second_look, ..Case::default() }, line: None };
    let mut sent = (0, 0);
    let mut closer = 0;
    vision.warm().await;
    let (mut ready, mut hits, mut n) = (vec![], 0, 0);
    'all: for (page, targets) in pages {
        let frame = Arc::new(Frame::load(&dir.join(format!("{page}.png")))?);
        for t in targets.as_array().context("应为 JSON 数组")? {
            if limit.is_some_and(|l| n >= l) {
                break 'all;
            }
            let Some(hold) = ledger.hold(&vision.provider.model, &vision.provider.tier, 1) else {
                println!("达到费用上限");
                break 'all;
            };
            let instr = t["instr"].as_str().unwrap_or("");
            let text = format!("What the user has said in this task: {instr}\nSilence since the last word: 900 ms\nSteps so far: none");
            let (t0, mut aimed, mut first, mut got, mut error) = (Instant::now(), None, None, None, None);
            let (mut used, mut what) = (Value::Null, None);
            let native = (frame.w, frame.h);
            sent = vision.size(&frame, vision.case.small);
            let on = |size, e| match e {
                ModelEv::Aim { x, y } => {
                    aimed.get_or_insert_with(|| (t0.elapsed().as_millis() as u64, to_native(x, y, size, native)));
                }
                ModelEv::Call { action, target, .. } => {
                    what = what.take().or(target.map(|t| t.what));
                    if let (None, Some((x, y))) = (&first, action.point()) {
                        first = Some((t0.elapsed().as_millis() as u64, to_native(x, y, size, native)));
                    }
                    got.get_or_insert(action);
                }
                ModelEv::End { usage, .. } => used = usage,
                ModelEv::Failed(e) => error = Some(e),
                _ => {}
            };
            vision.ask(Ask { frame: Some(frame.clone()), size: sent, ..Ask::quick(text, (false, false)) }, hold, on).await;
            n += 1;
            let b: Vec<f64> = t["box"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
            let hit = matches!(got, Some(Action::Click { .. }))
                && first.is_some_and(|(_, (x, y))| x as f64 >= b[0] && y as f64 >= b[1] && x as f64 <= b[2] && y as f64 <= b[3]);
            hits += hit as usize;
            closer += matches!(got, Some(Action::LookCloser { .. })) as usize;
            if let Some((ms, _)) = first {
                ready.push(ms);
            }
            log.ev("bench", json!({"page": page, "key": t["key"], "ms": first.map(|f| f.0), "point": first.map(|f| f.1), "aimed": aimed, "box": b, "hit": hit, "target": what,
                "action": got.as_ref().map(Action::describe), "error": error, "usage": used}));
            if !hit {
                println!("未命中：{page}/{} {instr} -> {:?} {:?} 目标 {b:?} {}", t["key"], got.map(|g| g.describe()), first, error.unwrap_or_default());
            }
        }
    }
    println!("截图 {}x{}；命中 {hits}/{n}，请求放大 {closer} 次；首个坐标 P50 {} ms，P90 {} ms；费用 ${:.4}", sent.0, sent.1, percentile(&mut ready, 0.5), percentile(&mut ready, 0.9), ledger.spent().0);
    Ok(())
}
