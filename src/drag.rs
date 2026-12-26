use super::*;

// Windows delivers this callback on the installing UI thread. The overlay stays
// transparent to normal hit testing. Wheel input is routed only over the open
// controls. No rendering, disk I/O or polling in the callback.
use std::time::{Duration, Instant};
const TAP_LIMIT: Duration = Duration::from_millis(350);

#[derive(Clone, Copy)]
struct Press {
    at: Instant,
    start: POINT,
    offset: POINT,
    dragging: bool,
    threshold: i32,
}

impl Press {
    fn moved(&self, p: POINT) -> bool {
        self.dragging
            || (p.x - self.start.x).abs() >= self.threshold
            || (p.y - self.start.y).abs() >= self.threshold
    }
}
#[derive(Clone, Copy, Default)]
struct State {
    hook: HHOOK,
    panel: HWND,
    window: HWND,
    press: Option<Press>,
    pending: Option<(POINT, bool)>,
}
thread_local! { static STATE:Cell<State>=Cell::new(State::default()); }

pub fn disable() {
    quick::hide();
    let old = STATE.take();
    if !old.hook.is_null() {
        unsafe {
            UnhookWindowsHookEx(old.hook);
        }
    }
}

pub fn enable(panel: HWND, window: HWND) -> bool {
    if !STATE.get().hook.is_null() {
        return true;
    }
    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), GetModuleHandleW(null()), 0) };
    if hook.is_null() {
        return false;
    }
    STATE.set(State {
        hook,
        panel,
        window,
        ..Default::default()
    });
    true
}

pub fn take() -> Option<(POINT, bool)> {
    let mut state = STATE.get();
    let request = state.pending.take();
    STATE.set(state);
    request
}

fn grab(bounds: RECT, p: POINT) -> Option<POINT> {
    if p.x < bounds.left || p.x >= bounds.right || p.y < bounds.top || p.y >= bounds.bottom {
        return None;
    }
    Some(POINT {
        x: p.x - bounds.left,
        y: p.y - bounds.top,
    })
}

pub(super) fn handle(msg: u32, p: POINT) -> bool {
    let mut state = STATE.get();
    if state.hook.is_null() {
        return false;
    }
    if msg == WM_RBUTTONDOWN {
        if quick::contains(p) {
            return false;
        }
        let mut r = RECT::default();
        if unsafe { IsWindowVisible(state.window) == 0 || GetWindowRect(state.window, &mut r) == 0 }
        {
            return false;
        }
        state.press = grab(r, p).map(|offset| Press {
            at: Instant::now(),
            start: p,
            offset,
            dragging: false,
            threshold: ui::px(unsafe { GetDpiForWindow(state.window) }, 5).max(4),
        });
        STATE.set(state);
        return state.press.is_some();
    }
    let Some(mut press) = state.press else {
        return false;
    };
    if !matches!(msg, WM_MOUSEMOVE | WM_RBUTTONUP) {
        return false;
    }
    let released = msg == WM_RBUTTONUP;
    if !press.moved(p) {
        if released {
            state.press = None;
            STATE.set(state);
            if press.at.elapsed() <= TAP_LIMIT {
                quick::post(state.panel, quick::Request::Toggle);
            }
        }
        return released;
    }
    if !press.dragging {
        press.dragging = true;
        if quick::visible() {
            quick::post(state.panel, quick::Request::Hide);
        }
    }
    let origin = POINT {
        x: p.x - press.offset.x,
        y: p.y - press.offset.y,
    };
    state.press = (!released).then_some(press);
    // Keep only the most recent position, even on high polling rate mice.
    if state.pending.is_some() || unsafe { PostMessageW(state.panel, DRAG, 0, 0) } != 0 {
        state.pending = Some((origin, released));
    }
    STATE.set(state);
    released
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let msg = w as u32;
        if code == HC_ACTION as i32 && msg == WM_MOUSEWHEEL && l != 0 && quick::visible() {
            let e = &*(l as *const MSLLHOOKSTRUCT);
            if quick::wheel(e.pt, (e.mouseData >> 16) as i16 as i32) {
                return 1;
            }
        }
        if code == HC_ACTION as i32
            && l != 0
            && (msg == WM_RBUTTONDOWN
                || (matches!(msg, WM_RBUTTONUP | WM_MOUSEMOVE) && STATE.get().press.is_some()))
            && handle(msg, (*(l as *const MSLLHOOKSTRUCT)).pt)
        {
            return 1;
        }
        CallNextHookEx(null_mut(), code, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn right_press_bounds() {
        let r = layout::rect(-300, 20, 200, 100);
        let offset = grab(r, POINT { x: -283, y: 95 }).unwrap();
        assert_eq!((offset.x, offset.y), (17, 75));
        assert!(grab(r, POINT { x: -100, y: 80 }).is_none());
        assert!(grab(r, POINT { x: -101, y: 120 }).is_none());
        assert!(grab(r, POINT { x: -301, y: 20 }).is_none());
    }
}
