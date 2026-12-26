//! A click-through timestamp above the track. No WebView calls on mouse movement.
use super::*;

#[derive(Default, Clone, Copy)]
struct Tip {
    hwnd: HWND,
    seconds: Option<u64>,
    bounds: RECT,
}
thread_local! {static TIP: Cell<Tip> = Cell::new(Tip::default());}

fn timestamp(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn target(s: Popup) -> Option<u64> {
    if !s.open || !s.game || s.hovered != SEEK || s.media.position.is_none() {
        return None;
    }
    let (start, end) = s.media.range;
    let f = s.preview.unwrap_or_else(|| s.fraction(s.seek_x));
    Some((start + f * (end - start)).floor() as u64)
}

fn placement(s: Popup, seconds: u64) -> RECT {
    let scale = |v: i32| (v * height(s.bounds) + s.design_height() / 2) / s.design_height();
    let w = scale(if seconds < 3600 {
        56
    } else {
        76 + 9 * ((seconds / 3600).ilog10() as i32)
    })
    .min(width(s.bounds));
    let h = scale(27);
    let x = (s.bounds.left + s.seek_x - w / 2).clamp(s.bounds.left, s.bounds.right - w);
    let y = (s.bounds.top - h - scale(3)).max(s.work_top);
    rect(x, y, w, h)
}

pub(super) fn update(s: Popup) {
    let Some(seconds) = target(s) else {
        hide();
        return;
    };
    let mut t = TIP.get();
    let r = placement(s, seconds);
    let size_changed = width(r) != width(t.bounds) || height(r) != height(t.bounds);
    let redraw = size_changed || t.seconds != Some(seconds);
    if !redraw && t.bounds.left == r.left && t.bounds.top == r.top {
        return;
    }
    unsafe {
        if t.hwnd.is_null() {
            t.hwnd = create(
                w!("GameCinema.SeekTime"),
                Some(proc),
                overlay::STYLE,
                WS_POPUP,
                IDC_ARROW,
            );
            if t.hwnd.is_null() {
                return;
            }
            SetLayeredWindowAttributes(t.hwnd, 0, 246, LWA_ALPHA);
        }
        t.bounds = r;
        t.seconds = Some(seconds);
        TIP.set(t);
        if size_changed {
            let d = height(r) * 2 / 3;
            let region = CreateRoundRectRgn(0, 0, width(r) + 1, height(r) + 1, d, d);
            if !region.is_null() && SetWindowRgn(t.hwnd, region, 0) == 0 {
                DeleteObject(region);
            }
        }
        SetWindowPos(
            t.hwnd,
            HWND_TOPMOST,
            r.left,
            r.top,
            width(r),
            height(r),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if redraw {
            // A WS_EX_TRANSPARENT window can defer WM_PAINT while the pointer
            // moves. Draw the new timestamp before returning to the input loop.
            let dc = GetDC(t.hwnd);
            if !dc.is_null() {
                paint(t.hwnd, dc);
                ReleaseDC(t.hwnd, dc);
                GdiFlush();
            }
        }
    }
}

pub(super) fn hide() {
    let mut t = TIP.get();
    if t.seconds.take().is_some() {
        TIP.set(t);
        unsafe {
            ShowWindow(t.hwnd, SW_HIDE);
        }
    }
}

pub(super) fn shutdown() {
    let t = TIP.take();
    if !t.hwnd.is_null() {
        unsafe {
            DestroyWindow(t.hwnd);
        }
    }
}

fn paint(h: HWND, dc: HDC) {
    unsafe {
        let r = bar::bounds(h);
        ui::fill(dc, r, 0x211810);
        if let Some(seconds) = TIP.get().seconds {
            ui::label(
                dc,
                r,
                &timestamp(seconds),
                height(r) * 15 / 27,
                600,
                0xfff8f5,
                DT_CENTER,
            );
        }
    }
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
            WM_NCHITTEST => HTTRANSPARENT as isize,
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                paint(h, dc);
                EndPaint(h, &ps);
                0
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}

#[cfg(test)]
pub(super) fn verify(seconds: Option<u64>) {
    let t = TIP.get();
    assert_eq!(t.seconds, seconds);
    unsafe {
        assert_eq!(IsWindowVisible(t.hwnd) != 0, seconds.is_some());
        if seconds.is_some() {
            assert_eq!(
                SendMessageW(t.hwnd, WM_NCHITTEST, 0, 0),
                HTTRANSPARENT as isize
            );
            assert_eq!(
                SendMessageW(t.hwnd, WM_MOUSEACTIVATE, 0, 0),
                MA_NOACTIVATE as isize
            );
            assert!(t.bounds.bottom <= STATE.get().bounds.top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats() {
        for (t, label) in [
            (0, "00:00"),
            (67, "01:07"),
            (3599, "59:59"),
            (3600, "1:00:00"),
            (3723, "1:02:03"),
            (360001, "100:00:01"),
        ] {
            assert_eq!(timestamp(t), label);
        }
    }
    #[test]
    fn offset_range_and_edges() {
        let mut s = Popup {
            open: true,
            game: true,
            hovered: SEEK,
            ..Default::default()
        };
        s.placement(rect(-640, 50, 640, 280), rect(-640, 0, 640, 900), 144);
        assert_eq!(target(s), None);
        s.media.position = Some(0.1);
        s.media.range = (300., 4200.);
        for (x, time) in [
            (-20, 300),
            (width(s.bounds) / 2, 2250),
            (width(s.bounds) + 300, 4200),
        ] {
            s.seek_x = x;
            assert_eq!(target(s), Some(time));
            let r = placement(s, time);
            assert!(
                r.left >= s.bounds.left && r.right <= s.bounds.right && r.bottom <= s.bounds.top
            );
        }
        s.hovered = PAUSE;
        assert_eq!(target(s), None);
    }
}
