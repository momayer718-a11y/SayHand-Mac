use super::*;
use crate::keys::modifier;
use crate::mac;
use std::ffi::{CString, c_char};

unsafe extern "C" {
    fn sh_cursor(x: *mut i32, y: *mut i32) -> u32;
    fn sh_post(kind: i32, x: i32, y: i32, flags: u32, generation: u64, focus: u64) -> bool;
    fn sh_idle() -> f64;
    fn sh_ready() -> bool;
    fn sh_open_app(name: *const c_char, generation: u64) -> i32;
}
fn cursor() -> ((i32, i32), u32) {
    let (mut x, mut y) = (0, 0);
    let mask = unsafe { sh_cursor(&mut x, &mut y) };
    ((x, y), mask)
}
pub fn real_pointer() -> ((i32, i32), Vec<&'static str>) {
    let (p, m) = cursor();
    let all = [
        "ctrl",
        "option",
        "shift",
        "cmd",
        "the left mouse button",
        "the right mouse button",
        "the middle mouse button",
    ];
    (
        p,
        all.into_iter()
            .enumerate()
            .filter_map(|(i, n)| (m & (1 << i) != 0).then_some(n))
            .collect(),
    )
}
pub fn real_untouched() -> Duration {
    Duration::try_from_secs_f64(unsafe { sh_idle() }).unwrap_or(Duration::ZERO)
}
pub fn real_foreground() -> u64 {
    mac::query("front")["id"].as_u64().unwrap_or(0)
}
pub fn real_front_title() -> String {
    mac::query("front")["title"]
        .as_str()
        .unwrap_or_default()
        .into()
}
pub fn real_start_menu_open() -> bool {
    false
}
pub fn we_are_elevated() -> bool {
    false
}

pub fn tell(keys: &[(u16, bool)]) {
    for &(vk, down) in keys {
        if vk != crate::chord::NOTHING {
            unsafe {
                sh_post(5, vk as i32, down as i32, 0, 0, 0);
            }
        }
    }
}
fn bit(b: Button) -> u32 {
    match b {
        Button::Left => 16,
        Button::Right => 32,
        Button::Middle => 64,
    }
}
#[derive(Default)]
pub struct RealInput {
    generation: u64,
    focus: u64,
    held: Vec<u16>,
    buttons: Vec<Button>,
    high: Option<u16>,
    last_click: Option<(Button, (i32, i32), Instant)>,
    count: i32,
}
impl RealInput {
    fn flags(&self) -> u32 {
        self.held.iter().fold(0u32, |a, &v| a | modifier(v) as u32)
            | self.buttons.iter().copied().map(bit).sum::<u32>()
    }
    fn emit(&self, kind: i32, x: i32, y: i32) -> bool {
        unsafe { sh_post(kind, x, y, self.flags(), self.generation, self.focus) }
    }
}
impl InputSink for RealInput {
    fn scope(&mut self, generation: u64, foreground: u64) {
        if (self.generation, self.focus) != (generation, foreground) {
            self.last_click = None;
        }
        self.generation = generation;
        self.focus = foreground;
    }
    fn strict_focus(&self) -> bool {
        true
    }
    fn cursor(&self) -> (i32, i32) {
        cursor().0
    }
    fn move_to(&mut self, x: i32, y: i32) -> bool {
        self.emit(0, x, y)
    }
    fn button(&mut self, b: Button, down: bool) -> bool {
        // A refused press must never cause an unsolicited button up.
        if !down && !self.buttons.contains(&b) {
            return true;
        }
        let pos = self.cursor();
        if down {
            self.count = if self.last_click.is_some_and(|(k, p, t)| {
                k == b && p == pos && t.elapsed() < Duration::from_millis(290)
            }) {
                2
            } else {
                1
            };
        }
        let n = bit(b).trailing_zeros() as i32 - 4;
        if !self.emit(1, n, if down { self.count } else { -self.count }) {
            return false;
        }
        if down {
            if !self.buttons.contains(&b) {
                self.buttons.push(b)
            }
        } else {
            self.buttons.retain(|k| *k != b);
            self.last_click = (self.count == 1).then_some((b, pos, Instant::now()));
        }
        true
    }
    fn key(&mut self, k: u16, down: bool) -> bool {
        if !down && !self.held.contains(&k) {
            return true;
        }
        let mask = modifier(k) as u32;
        let flags = if down {
            self.flags() | mask
        } else {
            self.flags() & !mask
        };
        if !unsafe { sh_post(2, k as i32, down as i32, flags, self.generation, self.focus) } {
            return false;
        }
        if down {
            if !self.held.contains(&k) {
                self.held.push(k)
            }
        } else {
            self.held.retain(|v| *v != k)
        }
        true
    }
    fn unicode(&mut self, u: u16) -> bool {
        if (0xd800..=0xdbff).contains(&u) {
            self.high = Some(u);
            return true;
        }
        if let Some(h) = self.high.take() {
            return (0xdc00..=0xdfff).contains(&u) && self.emit(3, h.into(), u.into());
        }
        !(0xdc00..=0xdfff).contains(&u) && self.emit(3, u.into(), 0)
    }
    fn wheel(&mut self, delta: i32) -> bool {
        self.emit(4, delta / 120, 0)
    }
    fn foreground(&self) -> u64 {
        real_foreground()
    }
    fn out_of_reach(&self) -> bool {
        !unsafe { sh_ready() }
    }
    fn out_of_reach_at(&self, _: i32, _: i32) -> bool {
        self.out_of_reach()
    }
    fn modifiers_held(&self) -> bool {
        cursor().1 & 15 & !self.flags() != 0
    }
    fn buttons_held(&self) -> bool {
        cursor().1 & 112 & !self.flags() != 0
    }
    fn release_but(&mut self, keys: &[u16], button: Option<Button>) {
        self.high = None;
        for k in self
            .held
            .clone()
            .into_iter()
            .rev()
            .filter(|k| !keys.contains(k))
        {
            self.key(k, false);
        }
        for b in self
            .buttons
            .clone()
            .into_iter()
            .filter(|&b| Some(b) != button)
        {
            self.button(b, false);
        }
    }
    fn open_native(&self, name: &str) -> Option<i32> {
        Some(CString::new(name).map_or(0, |s| unsafe { sh_open_app(s.as_ptr(), self.generation) }))
    }
}
impl Drop for RealInput {
    fn drop(&mut self) {
        self.release_but(&[], None)
    }
}
