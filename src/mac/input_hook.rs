use super::*;
use std::sync::Mutex;
struct Listener {
    core: Core,
    generation: Arc<AtomicU64>,
    on: Box<dyn Fn(GuardEv) + Send>,
}
static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);
unsafe extern "C" {
    fn sh_watch(enabled: bool) -> bool;
    fn sh_warp(x: i32, y: i32);
}
impl Listener {
    fn fire(&self, ev: GuardEv) {
        if crate::mac::controls::blocked()
            && matches!(
                ev,
                GuardEv::Session(true) | GuardEv::Toggle | GuardEv::Talk(true) | GuardEv::Confirm
            )
        {
            return;
        }
        let emergency = matches!(ev, GuardEv::Stop | GuardEv::Halt);
        if matches!(
            ev,
            GuardEv::Takeover(_)
                | GuardEv::Stop
                | GuardEv::Halt
                | GuardEv::Session(false)
                | GuardEv::Front(Press::Ball)
        ) {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
        (self.on)(ev);
        if emergency {
            (self.on)(GuardEv::Session(false));
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn sh_authorized(generation: u64) -> bool {
    LISTENER.lock().is_ok_and(|guard| {
        guard
            .as_ref()
            .is_some_and(|l| l.generation.load(Ordering::SeqCst) == generation)
    }) && !crate::mac::controls::blocked()
        && !crate::type_box::OPEN.load(Ordering::Acquire)
}
pub fn dispatch(ev: GuardEv) {
    if let Some(l) = &*LISTENER.lock().unwrap() {
        l.fire(ev)
    }
}
pub fn invalidate() {
    dispatch(GuardEv::Halt);
}
pub struct Hooks;
impl Drop for Hooks {
    fn drop(&mut self) {
        LISTENER.lock().unwrap().take();
        unsafe {
            sh_watch(false);
        }
    }
}
pub fn start(
    core: Core,
    generation: Arc<AtomicU64>,
    on: impl Fn(GuardEv) + Send + 'static,
) -> Result<Hooks> {
    let mut l = LISTENER.lock().unwrap();
    if l.is_some() {
        return Err(anyhow!("输入监听已启动"));
    }
    *l = Some(Listener {
        core,
        generation,
        on: Box::new(on),
    });
    drop(l);
    if !unsafe { sh_watch(true) } {
        LISTENER.lock().unwrap().take();
        return Err(anyhow!(
            "请在菜单栏的「系统权限」中允许辅助功能与输入监控，然后重试。Allow Accessibility and Input Monitoring."
        ));
    }
    Ok(Hooks)
}
#[unsafe(no_mangle)]
pub extern "C" fn sh_event(
    kind: i32,
    code: i32,
    value: i32,
    mods: i32,
    x: i32,
    y: i32,
    dx: i32,
    dy: i32,
) -> bool {
    std::panic::catch_unwind(|| {
        let mut lock = LISTENER.lock().unwrap();
        let Some(l) = lock.as_mut() else { return false };
        let now = Instant::now();
        let injected = kind >= 10;
        let kind = kind % 10;
        if kind == 0 {
            // CGEvent flags represent the state *after* flagsChanged. The shared chord
            // machine wants the keys already held before this press.
            let mask = crate::keys::modifier(code as u16);
            let before = if value != 0 {
                mods as u8 & !mask
            } else {
                mods as u8 | mask
            };
            let (events, hide, tell) =
                l.core
                    .press((code as u16, 0), value != 0, injected, before, now);
            for e in events {
                l.fire(e)
            }
            drop(lock);
            if !tell.is_empty() {
                crate::input::tell(&tell);
            }
            return hide;
        }
        let m = match kind {
            1 => Mouse::Move(dx, dy),
            2 => Mouse::Button(code.clamp(0, 7) as u8, value != 0),
            3 => Mouse::Wheel,
            _ => return false,
        };
        for e in l.core.clicked(m, injected, now) {
            l.fire(e)
        }
        let (ev, v) = l.core.mouse(m, (x, y), injected, now);
        // Physical motion stays free while the agent is aiming its overlay.
        // Once a real click/drag borrows the pointer, voluntary movement takes
        // it back immediately. Ending the lease forbids a later warp home.
        if !injected
            && kind == 1
            && v.hide
            && v.warp.is_none()
            && (dx.unsigned_abs() >= 2 || dy.unsigned_abs() >= 2)
        {
            l.core.lease.end();
            l.fire(GuardEv::Takeover(Touch::Motion));
            return false;
        }
        if let Some(e) = ev {
            l.fire(e)
        }
        drop(lock);
        if let Some((x, y)) = v.warp {
            unsafe {
                sh_warp(x, y);
            }
        }
        v.hide
    })
    .unwrap_or(false)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::mpsc;
    static SERIAL: Mutex<()> = Mutex::new(());

    /// Exercise the actual callback and key map. No system tap is installed
    /// and no keys are posted to the foreground application.
    pub(crate) fn right_option_edges(presses: usize) -> Vec<GuardEv> {
        let _serial = SERIAL.lock().unwrap();
        let (out, rx) = mpsc::channel();
        let ink = crate::annotate::Ink::unseen(|_| {});
        let core = Core::new(
            Combo::parse("ctrl+option+cmd+s").unwrap(),
            Combo::parse("ctrl+option+cmd+enter").unwrap(),
            Default::default(), ink.watch.clone(), Default::default(),
        ).talking_with(Some(Hold::Key(RIGHT_ALT)));
        let generation = Arc::new(AtomicU64::new(7));
        *LISTENER.lock().unwrap() = Some(Listener {
            core, generation: generation.clone(),
            on: Box::new(move |e| out.send(e).unwrap()),
        });
        for _ in 0..presses {
            assert!(sh_event(0, 0xa5, 1, 2, 0, 0, 0, 0));
            // An action generated by the executor during this press is
            // neither the end of the press nor a user taking over.
            assert!(!sh_event(10, 65, 1, 0, 0, 0, 0, 0));
            assert!(!sh_event(10, 65, 0, 0, 0, 0, 0, 0));
            assert!(sh_event(0, 0xa5, 0, 0, 0, 0, 0, 0));
        }
        LISTENER.lock().unwrap().take();
        assert_eq!(generation.load(Ordering::SeqCst), 7);
        let trace: Vec<_> = rx.try_iter().collect();
        assert_eq!(trace.len(), 2 * presses);
        for (i, edge) in trace.iter().enumerate() {
            assert_eq!(*edge, GuardEv::Talk(i % 2 == 0));
        }
        trace
    }
    // Drive the exact bridge entry point, without registering system-wide hooks.
    #[test]
    fn mac_100_handoffs_and_emergency_stops_revoke_the_previous_generation() {
        let _serial = SERIAL.lock().unwrap();
        let (out, rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(7));
        let ink = crate::annotate::Ink::unseen(|_| {});
        let core = Core::new(
            Combo::parse("ctrl+option+cmd+s").unwrap(),
            Combo::parse("ctrl+option+cmd+enter").unwrap(),
            Default::default(),
            ink.watch.clone(),
            Default::default(),
        )
        .talking_with(Some(Hold::Key(RIGHT_ALT)));
        *LISTENER.lock().unwrap() = Some(Listener {
            core,
            generation: generation.clone(),
            on: Box::new(move |e| out.send(e).unwrap()),
        });
        let key = |vk, down, mods| sh_event(0, vk, down, mods, 0, 0, 0, 0);
        assert!(key(0xa5, 1, 2));
        assert!(key(0xa5, 0, 0));
        assert_eq!(rx.recv().unwrap(), GuardEv::Talk(true));
        assert_eq!(rx.recv().unwrap(), GuardEv::Talk(false));
        assert!(key(13, 1, 11));
        assert!(key(13, 0, 11));
        assert_eq!(rx.recv().unwrap(), GuardEv::Confirm);
        for i in 0..100 {
            let prev = generation.load(Ordering::SeqCst);
            assert!(sh_authorized(prev));
            assert!(!sh_event(10, 65, 1, 0, 0, 0, 0, 0));
            assert!(sh_authorized(prev), "injected event is not a takeover");
            match i % 5 {
                0 => {
                    key(65, 1, 0);
                    key(65, 0, 0);
                }
                1 => {
                    sh_event(2, 0, 1, 0, 300, 250, 0, 0);
                    sh_event(2, 0, 0, 0, 300, 250, 0, 0);
                }
                2 => {
                    sh_event(3, 0, 0, 0, 100, 100, 0, 0);
                }
                3 => {
                    for _ in 0..2 {
                        key(27, 1, 0);
                        key(27, 0, 0);
                    }
                }
                _ => invalidate(),
            }
            assert!(!sh_authorized(prev), "missed cancellation {i}");
            let events: Vec<_> = rx.try_iter().collect();
            if i % 5 >= 3 {
                assert_eq!(events.last(), Some(&GuardEv::Session(false)));
                assert!(matches!(
                    events.first(),
                    Some(GuardEv::Halt | GuardEv::Stop)
                ));
            } else {
                assert!(matches!(events.as_slice(), [GuardEv::Takeover(_)]));
            }
        }
        let lease = LISTENER
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .core
            .lease
            .clone();
        let before = generation.load(Ordering::SeqCst);
        assert!(!sh_event(1, 0, 0, 0, 500, 400, 20, 0));
        assert!(sh_authorized(before));
        lease.begin(|| (400, 400), Duration::from_secs(3));
        assert!(!sh_event(1, 0, 0, 0, 520, 400, 20, 0));
        assert_eq!(rx.recv().unwrap(), GuardEv::Takeover(Touch::Motion));
        assert!(!sh_authorized(before));
        assert_eq!(lease.home(), None);
        LISTENER.lock().unwrap().take();
        assert!(!sh_authorized(generation.load(Ordering::SeqCst)));
    }
}

#[path = "guard_check.rs"]
pub mod guard_check;
