//! ScreenCaptureKit supplies one pixel per Quartz point. Session ids invalidate
//! queued buffers across screen changes, permission loss and task boundaries.
use crate::{
    displays::{self, Display, View},
    frame::{Frame, FrameStore},
};
use std::{
    ffi::{CStr, c_char},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn sh_screen(token: u64, x: i32, y: i32, w: i32, h: i32, fps: u32);
    fn sh_screen_stop(token: u64);
}
static NEXT: AtomicU64 = AtomicU64::new(1);
static ACTIVE: Mutex<Option<Target>> = Mutex::new(None);
struct Target {
    token: u64,
    display: Display,
    index: usize,
    store: Arc<FrameStore>,
}
pub struct Capture(
    Option<Arc<std::sync::mpsc::SyncSender<()>>>,
    Option<std::thread::JoinHandle<()>>,
);
impl Drop for Capture {
    fn drop(&mut self) {
        self.0.take();
        if let Some(t) = self.1.take() {
            let _ = t.join();
        }
    }
}
pub fn start(store: Arc<FrameStore>, fps: u32, view: Arc<View>) -> Capture {
    store.invalidate_display();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let tx = Arc::new(tx);
    *view.wake_capture.lock().unwrap() = Arc::downgrade(&tx);
    let handle = std::thread::spawn(move || {
        let mut at = None;
        let mut last = None;
        let mut token = 0;
        loop {
            if last.is_none_or(|t: Instant| t.elapsed() > Duration::from_millis(800)) {
                if view.renew(displays::list()) {
                    at = None
                }
                last = Some(Instant::now());
            }
            let all = view.displays();
            let (fg, on) = displays::front(&all);
            view.follow(fg, on);
            let i = view.want();
            if at != Some(i)
                && let Some(&d) = all.get(i)
            {
                token = NEXT.fetch_add(1, Ordering::Relaxed);
                {
                    let mut target = ACTIVE.lock().unwrap();
                    store.invalidate_display();
                    *target = Some(Target {
                        token,
                        display: d,
                        index: i,
                        store: store.clone(),
                    });
                }
                unsafe { sh_screen(token, d.x, d.y, d.w as i32, d.h as i32, fps.clamp(5, 60)) }
                at = Some(i);
            }
            if matches!(
                rx.recv_timeout(Duration::from_millis(150)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            ) {
                break;
            }
        }
        if ACTIVE
            .lock()
            .unwrap()
            .take_if(|t| t.token == token)
            .is_some()
        {
            store.invalidate_display();
        }
        unsafe { sh_screen_stop(token) }
    });
    Capture(Some(tx), Some(handle))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sh_frame(token: u64, pixels: *const u8, w: i32, h: i32, stride: i32) {
    let _ = std::panic::catch_unwind(|| {
        if pixels.is_null()
            || w <= 0
            || h <= 0
            || w > 16384
            || h > 16384
            || stride < w * 4
            || stride > 262144
        {
            return;
        }
        let lock = ACTIVE.lock().unwrap();
        let Some(t) = lock.as_ref().filter(|t| t.token == token) else {
            return;
        };
        let d = t.display;
        if d.w != w as u32 || d.h != h as u32 {
            return;
        }
        let row = w as usize * 4;
        let length = row * h as usize;
        // A full-width BGRA surface can be copied in one operation. Never
        // read row padding (including beyond the last row) on other screens.
        let bytes = if stride as usize == row {
            unsafe { std::slice::from_raw_parts(pixels, length) }.to_vec()
        } else {
            let mut bytes = Vec::with_capacity(length);
            for y in 0..h {
                bytes.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(pixels.add(y as usize * stride as usize), row)
                });
            }
            bytes
        };
        t.store.push(Frame {
            w: d.w,
            h: d.h,
            x: d.x,
            y: d.y,
            display: t.index,
            bgra: bytes,
            at: Instant::now(),
        });
    });
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sh_screen_error(token: u64, message: *const c_char) {
    if message.is_null() {
        return;
    }
    {
        let Ok(active) = ACTIVE.lock() else { return };
        let Some(t) = active.as_ref().filter(|t| t.token == token) else {
            return;
        };
        t.store.invalidate_display();
    }
    let text = unsafe { CStr::from_ptr(message) }.to_string_lossy();
    crate::input_hook::invalidate();
    crate::ui::note(&text);
    eprintln!("{text}");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mac_stride_bounds_session_and_negative_origin() {
        let store = Arc::new(FrameStore::default());
        let display = Display {
            x: -1600,
            y: -200,
            w: 2,
            h: 2,
            scale: 100,
            primary: false,
        };
        *ACTIVE.lock().unwrap() = Some(Target {
            token: 1234,
            display,
            index: 1,
            store: store.clone(),
        });
        let bytes = [
            1, 2, 3, 255, 4, 5, 6, 255, 99, 99, 99, 99, 7, 8, 9, 255, 10, 11, 12, 255,
        ];
        unsafe {
            sh_frame(1233, bytes.as_ptr(), 2, 2, 12);
            sh_frame(1234, bytes.as_ptr(), 2, 2, 4);
            sh_frame(1234, bytes.as_ptr(), 3, 2, 12);
            sh_frame(1234, std::ptr::null(), 2, 2, 12);
        }
        assert!(store.latest().is_none());
        unsafe {
            sh_frame(1234, bytes.as_ptr(), 2, 2, 12);
        }
        let frame = store.latest().unwrap();
        assert_eq!((frame.x, frame.y, frame.display), (-1600, -200, 1));
        assert_eq!(
            frame.bgra,
            [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
        );
        let packed = [14u8; 16];
        unsafe {
            sh_frame(1234, packed.as_ptr(), 2, 2, 8);
        }
        assert_eq!(store.latest().unwrap().bgra, packed);
        ACTIVE.lock().unwrap().take();
        store.invalidate_display();
        unsafe {
            sh_frame(1234, bytes.as_ptr(), 2, 2, 12);
        }
        assert!(store.latest().is_none());
    }
}

// Used only in the dedicated calibration process. Receive actual SCStream
// buffers in the same FrameStore as production and count the known dots.
#[unsafe(no_mangle)]
pub extern "C" fn sh_grid_begin(x: i32, y: i32, w: i32, h: i32) -> u64 {
    let Ok(mut active) = ACTIVE.lock() else {
        return 0;
    };
    if active.is_some() || w < 64 || h < 64 || w > 16384 || h > 16384 {
        return 0;
    }
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    *active = Some(Target {
        token,
        display: Display {
            x,
            y,
            w: w as u32,
            h: h as u32,
            primary: x == 0 && y == 0,
            scale: 100,
        },
        index: 0,
        store: Arc::new(FrameStore::default()),
    });
    token
}
#[unsafe(no_mangle)]
pub extern "C" fn sh_grid_hits(token: u64, second: bool) -> i32 {
    std::panic::catch_unwind(|| {
        let active = ACTIVE.lock().unwrap();
        let Some(t) = active.as_ref().filter(|t| t.token == token) else {
            return -1;
        };
        let Some(f) = t.store.latest() else { return 0 };
        if (t.display.x, t.display.y) != (f.x, f.y) {
            return -2;
        }
        let mut hits = 0;
        for i in 0..25u32 {
            let x = (f.w * (2 * (i % 5) + 1) + 5) / 10;
            let y = (f.h * (2 * (i / 5) + 1) + 5) / 10;
            let k = (y * f.w + x) as usize * 4;
            let pixel = &f.bgra[k..k + 4];
            let ok = if second {
                pixel[2] > 175 && pixel[1] < 140
            } else {
                pixel[1] > 175 && pixel[2] < 125
            };
            if ok {
                hits += 1
            }
        }
        hits
    })
    .unwrap_or(-3)
}
#[unsafe(no_mangle)]
pub extern "C" fn sh_grid_end(token: u64) {
    if let Ok(mut active) = ACTIVE.lock() {
        active.take_if(|t| t.token == token);
    }
}
