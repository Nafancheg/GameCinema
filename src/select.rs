use super::*;
use layout::{area, height, rect, width};

thread_local! {
    static DRAG:Cell<Option<(POINT,POINT)>>=const{Cell::new(None)};
}

pub fn take() -> Option<RECT> {
    let (a, b) = DRAG.take()?;
    let r = area(a, b);
    (width(r) >= 24 && height(r) >= 16).then_some(r)
}

pub unsafe fn begin(hwnd: HWND, panel: HWND) {
    unsafe {
        DRAG.set(None);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, panel as isize);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
            SWP_SHOWWINDOW,
        );
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut origin = POINT::default();
        ClientToScreen(hwnd, &mut origin);
        FillRect(dc, &ps.rcPaint, GetStockObject(BLACK_BRUSH));
        if let Some((a, b)) = DRAG.get() {
            let mut r = area(a, b);
            OffsetRect(&mut r, -origin.x, -origin.y);
            let brush = GetStockObject(DC_BRUSH);
            SetDCBrushColor(dc, 0x353535);
            FillRect(dc, &r, brush);
            SetDCBrushColor(dc, 0xbfffee);
            for _ in 0..4 {
                FrameRect(dc, &r, brush);
                InflateRect(&mut r, -1, -1);
            }
        } else {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(
                MonitorFromPoint(cursor(), MONITOR_DEFAULTTONEAREST),
                &mut info,
            );
            let work = info.rcWork;
            let x = (work.left + work.right) / 2 - origin.x;
            let y = work.top - origin.y + 24;
            let banner = rect(x - 263, y, 526, 52);
            FillRect(dc, &banner, GetStockObject(WHITE_BRUSH));
            ui::label(
                dc,
                banner,
                "Обведите видео мышью     •     Esc — отмена",
                20,
                600,
                0,
                DT_CENTER,
            );
        }
        EndPaint(hwnd, &ps);
    }
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let point = || {
            let mut p = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            ClientToScreen(hwnd, &mut p);
            p
        };
        let panel = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
        let cancel = || {
            if !panel.is_null() {
                PostMessageW(panel, ACTION, CANCEL, 0);
            }
        };
        match msg {
            WM_PAINT => paint(hwnd),
            WM_ERASEBKGND => return 1,
            WM_LBUTTONDOWN => {
                let p = point();
                DRAG.set(Some((p, p)));
                SetCapture(hwnd);
                InvalidateRect(hwnd, null(), 0);
            }
            WM_MOUSEMOVE => {
                if let Some((a, _)) = DRAG.get() {
                    DRAG.set(Some((a, point())));
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            WM_LBUTTONUP => {
                if let Some((a, _)) = DRAG.get() {
                    DRAG.set(Some((a, point())));
                    PostMessageW(panel, ACTION, FINISH, 0);
                }
            }
            WM_CLOSE | WM_RBUTTONDOWN => cancel(),
            WM_ACTIVATE if w & 0xffff == 0 && IsWindowVisible(hwnd) != 0 => cancel(),
            WM_KEYDOWN if w == VK_ESCAPE as usize => cancel(),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        0
    }
}
