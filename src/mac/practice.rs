//! Offline interactive exercise. The normal Rust executor is used with a
//! process-local input sink. No provider, credential, event tap or screen
//! capture is initialized. The sink has no method for addressing other apps.
use crate::{
    action::Action,
    annotate::Ink,
    config::Speed,
    executor::{Basis, Executor, Job, Kind},
    frame::{Frame, FrameStore, Settle},
    input::{Button, InputSink},
    overlay::{Pointer, Tip},
};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn sh_practice_run(verify: bool, english: bool) -> bool;
    fn sh_practice_event(id: u64, kind: i32, x: i32, y: i32) -> bool;
}
pub fn launch(verify: bool, english: bool) -> anyhow::Result<()> {
    anyhow::ensure!(
        unsafe { sh_practice_run(verify, english) },
        "Practice check failed"
    );
    Ok(())
}
fn generation() -> &'static Arc<AtomicU64> {
    static G: OnceLock<Arc<AtomicU64>> = OnceLock::new();
    G.get_or_init(|| Arc::new(AtomicU64::new(0)))
}
#[derive(Clone, Copy)]
struct Bridge(u64);
impl Bridge {
    fn send(self, kind: i32, x: i32, y: i32) -> bool {
        generation().load(Ordering::SeqCst) == self.0
            && unsafe { sh_practice_event(self.0, kind, x, y) }
    }
}
impl Pointer for Bridge {
    fn at(&self, x: i32, y: i32) {
        self.send(7, x, y);
    }
    fn press(&self) {
        self.send(8, 0, 0);
    }
}
struct Practice {
    bridge: Bridge,
    pos: (i32, i32),
    held: Vec<u16>,
    mouse: bool,
}
impl InputSink for Practice {
    fn cursor(&self) -> (i32, i32) {
        self.pos
    }
    fn move_to(&mut self, x: i32, y: i32) -> bool {
        self.pos = (x, y);
        self.bridge.send(0, x, y)
    }
    fn button(&mut self, b: Button, down: bool) -> bool {
        if b != Button::Left {
            return false;
        }
        self.mouse = down;
        self.bridge
            .send(if down { 1 } else { 2 }, self.pos.0, self.pos.1)
    }
    fn key(&mut self, k: u16, down: bool) -> bool {
        if down {
            self.held.push(k)
        } else {
            self.held.retain(|&key| key != k)
        }
        self.bridge.send(if down { 4 } else { 5 }, k as i32, 0)
    }
    fn unicode(&mut self, u: u16) -> bool {
        self.bridge.send(3, u as i32, 0)
    }
    fn wheel(&mut self, d: i32) -> bool {
        self.bridge.send(6, d, 0)
    }
    fn foreground(&self) -> u64 {
        self.bridge.0
    }
    fn release_but(&mut self, keys: &[u16], button: Option<Button>) {
        for k in self
            .held
            .clone()
            .into_iter()
            .rev()
            .filter(|k| !keys.contains(k))
        {
            self.key(k, false);
        }
        if self.mouse && button.is_none() {
            self.button(Button::Left, false);
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn sh_practice_cancel() {
    generation().fetch_add(1, Ordering::SeqCst);
}
#[unsafe(no_mangle)]
pub extern "C" fn sh_practice_begin(english: bool, fast: bool) -> u64 {
    let id = generation().fetch_add(1, Ordering::SeqCst) + 1;
    let Ok(_) = thread::Builder::new()
        .name("SayHand practice".into())
        .spawn(move || {
            let ok = std::panic::catch_unwind(|| run(id, english, fast)).unwrap_or(false);
            Bridge(id).send(if ok { 10 } else { 11 }, 0, 0);
        })
    else {
        return 0;
    };
    id
}
fn run(id: u64, english: bool, fast: bool) -> bool {
    let ms = Duration::from_millis;
    let bridge = Bridge(id);
    let ink = Ink::unseen(|_| {});
    let store = Arc::new(FrameStore::default());
    // Practice coordinates correspond to the interior of the sample document.
    let mut canvas = Frame::new(680, 330, vec![240; 680 * 330 * 4]);
    for y in 160..250 {
        for x in 28..288 {
            let n = (y * 680 + x) * 4;
            canvas.bgra[n..n + 4].copy_from_slice(&[246, 225, 202, 255]);
        }
    }
    store.push(canvas);
    let body = Practice {
        bridge,
        pos: (334, 286),
        held: vec![],
        mouse: false,
    };
    let e = Executor {
        body: Box::new(body),
        tip: Tip::new(bridge, ms(3000)),
        marks: ink.watch.clone(),
        lease: Default::default(),
        still: ms(10),
        patience: ms(200),
        store: store.clone(),
        speed: if fast { Speed::Fast } else { Speed::Slow },
        settle: Settle {
            first: ms(40),
            quiet: ms(15),
            max: ms(100),
        },
        stroke: ms(40),
        generation: generation().clone(),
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
    let (jobs, rx) = mpsc::channel();
    let (results, out) = mpsc::channel();
    let handle = thread::spawn(move || {
        e.run(rx, move |o| {
            let _ = results.send(o);
        })
    });
    let initial = if english {
        "Monday · Meeting at 10:00"
    } else {
        "周一 10:00 开会"
    };
    let revised = if english {
        "Wednesday · Meeting at 10:00"
    } else {
        "周三 10:00 开会"
    };
    let steps = [
        (1, Action::Click { x: 165, y: 76 }),
        (
            2,
            Action::Type {
                text: initial.into(),
            },
        ),
        (
            3,
            Action::Hotkey {
                keys: "cmd+a".into(),
            },
        ),
        (
            3,
            Action::Type {
                text: revised.into(),
            },
        ),
        (
            4,
            Action::Drag {
                x: 137,
                y: 213,
                to: (528, 213),
            },
        ),
    ];
    let mut ok = true;
    for (index, (phase, action)) in steps.into_iter().enumerate() {
        if !bridge.send(9, phase, 0) {
            ok = false;
            break;
        }
        if !fast {
            for _ in 0..if index == 2 { 22 } else { 12 } {
                if generation().load(Ordering::Acquire) != id {
                    break;
                }
                thread::sleep(ms(30));
            }
        }
        let basis = Basis {
            frame: store.latest().unwrap(),
            foreground: id,
            marks: ink.watch.rev(),
            insist: false,
        };
        if jobs
            .send(Job::Do {
                gen_: id,
                step: index + 1,
                action,
                basis,
                follows: false,
            })
            .is_err()
            || !out
                .recv_timeout(ms(6500))
                .is_ok_and(|o| matches!(o.kind, Kind::Done { .. }))
        {
            ok = false;
            break;
        }
    }
    drop(jobs);
    handle.join().is_ok() && ok
}
