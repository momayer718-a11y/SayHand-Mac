//! Deterministic cancellation lab. No system tap is installed and there is
//! no RealInput, network client, microphone or screen recorder here.
use super::{Core, LISTENER, Listener, sh_authorized, sh_event};
use crate::{
    action::Action,
    annotate::Ink,
    config::Speed,
    executor::{Basis, Executor, Job, Kind},
    frame::{Frame, FrameStore, Settle},
    input::{Button, InputSink},
    keys::Combo,
};
use anyhow::{Result, ensure};
use std::{
    sync::{Arc, Mutex, atomic::AtomicU64, mpsc},
    thread,
    time::{Duration, Instant},
};
const WINDOW: u64 = (22u64 << 32) + 83;
type Report = Arc<Mutex<Trial>>;

#[derive(Default)]
struct Trial {
    at: Option<Instant>,
    mouse: bool,
    keys: Vec<u16>,
    accepted_after: usize,
    refused: usize,
    changed_focus: bool,
    releases: usize,
    sent: usize,
    emergency: bool,
    case: usize,
}
impl Trial {
    fn revoke(&mut self) {
        if self.at.is_some() {
            return;
        }
        self.at = Some(Instant::now());
        if self.case == 4 {
            self.changed_focus = true
        }
        if self.emergency {
            for _ in 0..2 {
                sh_event(0, 27, 1, 0, 0, 0, 0, 0);
                sh_event(0, 27, 0, 0, 0, 0, 0, 0);
            }
        } else {
            match self.case {
                1 => {
                    sh_event(1, 0, 0, 0, 100, 60, 20, 0);
                }
                2 => {
                    sh_event(0, 65, 1, 0, 0, 0, 0, 0);
                    sh_event(0, 65, 0, 0, 0, 0, 0, 0);
                }
                4 => {}
                _ => {
                    sh_event(2, 0, 1, 0, 175, 120, 0, 0);
                    sh_event(2, 0, 0, 0, 175, 120, 0, 0);
                }
            }
        }
    }
    fn foreground(&self) -> u64 {
        WINDOW + u64::from(self.changed_focus)
    }
    fn commit(&mut self, serial: u64, focus: u64) -> bool {
        if !sh_authorized(serial) || self.foreground() != focus {
            self.refused += 1;
            return false;
        }
        if self.at.is_some() {
            self.accepted_after += 1
        }
        self.sent += 1;
        true
    }
}
struct Sink {
    trial: Report,
    serial: u64,
    focus: u64,
}
impl InputSink for Sink {
    fn scope(&mut self, serial: u64, focus: u64) {
        self.serial = serial;
        self.focus = focus
    }
    fn strict_focus(&self) -> bool {
        true
    }
    fn cursor(&self) -> (i32, i32) {
        (10, 10)
    }
    fn move_to(&mut self, _: i32, _: i32) -> bool {
        let mut t = self.trial.lock().unwrap();
        if !t.commit(self.serial, self.focus) {
            return false;
        }
        if t.case == 0 || t.case == 1 && t.mouse {
            t.revoke()
        }
        true
    }
    fn button(&mut self, _: Button, down: bool) -> bool {
        let mut t = self.trial.lock().unwrap();
        if down && !t.commit(self.serial, self.focus) {
            return false;
        }
        if !down && t.mouse {
            t.releases += 1
        }
        t.mouse = down;
        true
    }
    fn key(&mut self, k: u16, down: bool) -> bool {
        let mut t = self.trial.lock().unwrap();
        if down {
            if !t.commit(self.serial, self.focus) {
                return false;
            }
            t.keys.push(k);
            t.revoke();
        } else if let Some(i) = t.keys.iter().position(|&vk| vk == k) {
            t.keys.remove(i);
            t.releases += 1;
        }
        true
    }
    fn unicode(&mut self, _: u16) -> bool {
        let mut t = self.trial.lock().unwrap();
        if !t.commit(self.serial, self.focus) {
            return false;
        }
        if t.sent == 2 {
            t.revoke()
        }
        true
    }
    fn wheel(&mut self, _: i32) -> bool {
        false
    }
    fn foreground(&self) -> u64 {
        self.trial.lock().unwrap().foreground()
    }
    fn release_but(&mut self, keys: &[u16], btn: Option<Button>) {
        let held = self.trial.lock().unwrap().keys.clone();
        for k in held.into_iter().filter(|k| !keys.contains(k)) {
            self.key(k, false);
        }
        if btn.is_none() {
            self.button(Button::Left, false);
        }
    }
}
pub fn run() -> Result<()> {
    let ms = Duration::from_millis;
    let mut total = 0;
    let mut latencies = Vec::<u64>::new();
    let mut released = 0;
    for (case, name) in [
        "before_click",
        "dragging",
        "typing",
        "delayed_job",
        "same_app_window_change",
    ]
    .into_iter()
    .enumerate()
    {
        let mut times = Vec::new();
        for n in 0..20 {
            let trial = Arc::new(Mutex::new(Trial {
                case,
                emergency: n % 2 == 1,
                ..Trial::default()
            }));
            let generation = Arc::new(AtomicU64::new(1));
            let ink = Ink::unseen(|_| {});
            let lease = Arc::new(crate::pointer_lease::Lease::default());
            let core = Core::new(
                Combo::parse("ctrl+option+cmd+s").unwrap(),
                Combo::parse("ctrl+option+cmd+enter").unwrap(),
                lease.clone(),
                ink.watch.clone(),
                Default::default(),
            );
            ensure!(
                LISTENER.lock().unwrap().is_none(),
                "Another handler is active"
            );
            *LISTENER.lock().unwrap() = Some(Listener {
                core,
                generation: generation.clone(),
                on: Box::new(|_| {}),
            });
            let store = Arc::new(FrameStore::default());
            store.push(Frame::new(320, 240, vec![215; 320 * 240 * 4]));
            let basis = Basis {
                frame: store.latest().unwrap(),
                foreground: WINDOW,
                marks: ink.watch.rev(),
                insist: false,
            };
            let tip = crate::overlay::Tip::default();
            tip.at(35, 35);
            let body = Sink {
                trial: trial.clone(),
                serial: 0,
                focus: 0,
            };
            let e = Executor {
                body: Box::new(body),
                tip,
                marks: ink.watch.clone(),
                lease: lease.clone(),
                still: ms(0),
                patience: ms(100),
                store,
                speed: Speed::Fast,
                settle: Settle {
                    first: ms(25),
                    quiet: ms(12),
                    max: ms(80),
                },
                stroke: ms(40),
                generation,
                reserved: vec![],
                aimed: None,
                practice: false,
                last_press: Instant::now(),
                hurried: false,
                rested: false,
                drifted: false,
                next: Default::default(),
                follows: false,
                grip: Default::default(),
                search: false,
                eager: false,
            };
            let action = match case {
                0 => Action::Click { x: 35, y: 35 },
                1 => Action::Drag {
                    x: 35,
                    y: 35,
                    to: (210, 170),
                },
                2 if n % 4 < 2 => Action::Hotkey {
                    keys: "cmd+a".into(),
                },
                _ => Action::Type {
                    text: "会议日程需要改时间".into(),
                },
            };
            let (jobs, rx) = mpsc::channel();
            let (results, out) = mpsc::channel();
            let handle = thread::spawn(move || {
                e.run(rx, move |o| {
                    let _ = results.send((o, Instant::now()));
                })
            });
            if case == 3 {
                trial.lock().unwrap().revoke()
            }
            jobs.send(Job::Do {
                gen_: 1,
                step: 1,
                action,
                basis,
                follows: false,
            })?;
            let (result, done) = out.recv_timeout(ms(2500))?;
            drop(jobs);
            ensure!(handle.join().is_ok(), "executor failed");
            LISTENER.lock().unwrap().take();
            let t = trial.lock().unwrap();
            let Some(at) = t.at else {
                anyhow::bail!("{name} {n}: cancellation point not reached")
            };
            ensure!(
                !matches!(result.kind, Kind::Done { .. }),
                "{name} {n}: stale completion"
            );
            ensure!(
                t.accepted_after == 0
                    && t.keys.is_empty()
                    && !t.mouse
                    && !lease.keys_held()
                    && lease.home().is_none(),
                "{name} {n}: stale input or unreleased hold"
            );
            ensure!(case != 3 || t.sent == 0, "delayed job ran");
            ensure!(case != 1 || t.releases == 1, "drag button not released");
            let us = done.saturating_duration_since(at).as_micros() as u64;
            released += t.releases;
            times.push(us);
            latencies.push(us);
            total += 1;
        }
        times.sort_unstable();
        println!(
            "GUARD {name} trials=20 stop=10 handoff=10 p95_us={} max_us={}",
            times[18], times[19]
        );
    }
    latencies.sort_unstable();
    println!(
        "GUARD simulated={} p50_us={} p95_us={} max_us={} releases={} stale_input=0 stuck=0",
        total, latencies[49], latencies[94], latencies[99], released
    );
    ensure!(latencies[94] <= 100000, "stop P95 above target");
    Ok(())
}
