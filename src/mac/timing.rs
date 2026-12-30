//! Short, synchronous waits on the executor thread. macOS may coalesce two
//! adjacent relative sleeps by tens of milliseconds. A one-shot timer with
//! NOTE_CRITICAL asks for minimal coalescing without spinning, changing thread
//! priority, or keeping a wakeup source active while the app is idle.
use std::{
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::{Duration, Instant},
};

pub(crate) fn input_pause(ms: u64) {
    pause_with(ms, wait_for_event)
}

fn pause_with(ms: u64, wait: impl FnOnce(u64)) {
    let interval = Duration::from_millis(ms);
    let start = Instant::now();
    wait(ms);
    // An interrupted wait, descriptor exhaustion or an early wake must not
    // shorten a button press. Failed timers fall back to an ordinary sleep.
    let remaining = interval.saturating_sub(start.elapsed());
    if !remaining.is_zero() {
        std::thread::sleep(remaining);
    }
}

fn wait_for_event(ms: u64) {
    if !(1..=40).contains(&ms) {
        return;
    }
    // SAFETY: kqueue either fails or transfers a new descriptor to this call.
    let fd = unsafe { libc::kqueue() };
    if fd < 0 {
        return;
    }
    // SAFETY: the descriptor is valid and not shared. Closing this queue also
    // removes any pending timer if a signal interrupts the wait.
    let queue = unsafe { OwnedFd::from_raw_fd(fd) };
    let event = libc::kevent {
        ident: 1,
        filter: libc::EVFILT_TIMER,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_CRITICAL,
        data: ms as isize, // EVFILT_TIMER uses milliseconds by default
        udata: std::ptr::null_mut(),
    };
    let mut result = std::mem::MaybeUninit::<libc::kevent>::uninit();
    // SAFETY: one change record and one writable result slot exist for the
    // entire system call. No result memory is read on either return path.
    unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            &event,
            1,
            result.as_mut_ptr(),
            1,
            std::ptr::null(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_pauses_preserve_the_press_even_after_an_early_wakeup() {
        for wait in [wait_for_event as fn(u64), |_| {}] {
            for ms in [1, 10, 16, 18, 30, 40] {
                let start = Instant::now();
                pause_with(ms, wait);
                assert!(start.elapsed() >= Duration::from_millis(ms));
            }
        }
    }
}
