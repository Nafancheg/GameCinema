use super::*;
use windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT;

pub const CLASS: *const u16 = w!("GameCinema.Browser");
pub const EVENT: u32 = WM_APP + 10;
pub const RESIZE: usize = 100;
pub const ADDRESS: usize = 101;
pub const BACK: usize = 102;
pub const NEXT: usize = 103;
pub const RELOAD: usize = 104;
pub const HOME: usize = 105;
pub const VISIT: usize = 106;
pub const NEW: usize = 107;
pub const TABS: usize = 108;
pub const CLOSE_TAB: usize = 109;
pub const BOOKS: usize = 110;
pub const GAME: usize = 111;
pub const CAPTURE: usize = 112;
pub const UPDATE: usize = 113;
pub const POPUP: usize = 114;
pub const QUIT: usize = 115;
pub const LEAVE: usize = 117;
pub const NAVIGATED: usize = 118;
pub const PRIVACY: usize = 119;
pub const TRIM_TABS: usize = 120;
const BUTTONS: &[(usize, &str)] = &[
    (TABS, "Вкладки  ▾"),
    (NEW, "+"),
    (CLOSE_TAB, "×"),
    (BOOKS, "★   Закладки"),
    (PRIVACY, "Настройки"),
    (BACK, "←"),
    (NEXT, "→"),
    (RELOAD, "↻"),
    (HOME, "Домой"),
    (VISIT, "Открыть"),
    (CAPTURE, "Захват окна"),
    (GAME, "Поверх игры"),
];

pub fn send(h: HWND, cmd: usize, value: isize) {
    unsafe {
        PostMessageW(h, EVENT, cmd, value);
    }
}
pub fn height(h: HWND) -> i32 {
    unsafe { ui::px(GetDpiForWindow(h), 100) }
}
pub fn bounds(h: HWND) -> RECT {
    unsafe {
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        r
    }
}
pub fn text(h: HWND) -> String {
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(h).clamp(0, 8192) as usize + 1];
        let len = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..len as usize])
    }
}
pub fn set(h: HWND, id: usize, s: &str) {
    unsafe {
        SetWindowTextW(GetDlgItem(h, id as i32), wide(s).as_ptr());
    }
}
pub fn child(h: HWND, id: usize) -> HWND {
    unsafe { GetDlgItem(h, id as i32) }
}

pub unsafe fn create_browser() -> HWND {
    unsafe {
        let h = create(
            CLASS,
            Some(proc),
            0,
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            IDC_ARROW,
        );
        if h.is_null() {
            return h;
        }
        let dark = 1i32;
        DwmSetWindowAttribute(h, 20, (&dark as *const i32).cast(), 4);
        for &(id, name) in BUTTONS {
            CreateWindowExW(
                0,
                w!("BUTTON"),
                wide(name).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
                0,
                0,
                1,
                1,
                h,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
        }
        let edit = CreateWindowExW(
            0,
            w!("EDIT"),
            null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            1,
            1,
            h,
            ADDRESS as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        SendMessageW(edit, 0xC5, 8192, 0);
        // EM_SETCUEBANNER
        SendMessageW(
            edit,
            0x1501,
            0,
            w!("Адрес сайта или ссылка на видео") as isize,
        );
        let dpi = GetDpiForWindow(h);
        let width = ui::px(dpi, 1160).min(GetSystemMetrics(SM_CXSCREEN) - 40);
        let height = ui::px(dpi, 770).min(GetSystemMetrics(SM_CYSCREEN) - 90);
        SetWindowPos(
            h,
            null_mut(),
            (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
            (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        layout_bar(h);
        h
    }
}
unsafe fn layout_bar(h: HWND) {
    unsafe {
        let dpi = GetDpiForWindow(h);
        let d = |v| ui::px(dpi, v);
        let width = bounds(h).right;
        let place = |id, x, y, w: i32, height| {
            MoveWindow(child(h, id), x, d(y), w.max(1), d(height), 1);
        };
        let tab_width = (width - d(680)).clamp(d(48), d(356));
        place(TABS, d(14), 9, tab_width, 34);
        place(NEW, d(20) + tab_width, 9, d(36), 34);
        place(CLOSE_TAB, d(62) + tab_width, 9, d(36), 34);
        place(BOOKS, d(110) + tab_width, 9, d(124), 34);
        place(PRIVACY, d(242) + tab_width, 9, d(144), 34);
        place(CAPTURE, width - d(280), 9, d(122), 34);
        place(GAME, width - d(150), 9, d(136), 34);
        for (i, id) in [BACK, NEXT, RELOAD].into_iter().enumerate() {
            place(id, d(14 + i as i32 * 42), 55, d(36), 34)
        }
        place(HOME, d(140), 55, d(76), 34);
        place(ADDRESS, d(239), 62, width - d(365), 24);
        place(VISIT, width - d(108), 55, d(94), 34);
        let edit = child(h, ADDRESS);
        let old = GetWindowLongPtrW(h, GWLP_USERDATA);
        let font = CreateFontW(
            -d(16),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            w!("Segoe UI"),
        );
        SendMessageW(edit, WM_SETFONT, font as usize, 1);
        SetWindowLongPtrW(h, GWLP_USERDATA, font as isize);
        if old != 0 {
            DeleteObject(old as HFONT);
        }
        InvalidateRect(h, null(), 0);
    }
}
pub unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_GETMINMAXINFO if l != 0 => {
                let dpi = GetDpiForWindow(h);
                (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                    x: ui::px(dpi, 752),
                    y: ui::px(dpi, 435),
                };
            }
            WM_SIZE | WM_MOVE => {
                if !child(h, ADDRESS).is_null() {
                    if msg == WM_SIZE && IsIconic(h) == 0 {
                        layout_bar(h)
                    }
                    send(h, RESIZE, 0);
                }
            }
            WM_DPICHANGED if l != 0 => {
                let r = *(l as *const RECT);
                SetWindowPos(
                    h,
                    null_mut(),
                    r.left,
                    r.top,
                    layout::width(r),
                    layout::height(r),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            WM_CTLCOLOREDIT => {
                let dc = w as HDC;
                SetBkColor(dc, 0x392d29);
                SetTextColor(dc, 0xfefafa);
                SetDCBrushColor(dc, 0x392d29);
                return GetStockObject(DC_BRUSH) as isize;
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                ui::fill(dc, ps.rcPaint, 0x211917);
                let dpi = GetDpiForWindow(h);
                let d = |v| ui::px(dpi, v);
                ui::fill(
                    dc,
                    layout::rect(d(225), d(55), bounds(h).right - d(342), d(34)),
                    0x392d29,
                );
                EndPaint(h, &ps);
            }
            WM_ERASEBKGND => return 1,
            WM_DRAWITEM if l != 0 => {
                ui::button(&*(l as *const DRAWITEMSTRUCT));
                return 1;
            }
            WM_COMMAND if w >> 16 == 0 && w != ADDRESS => send(h, w & 65535, 0),
            WM_TIMER if w == TRIM_TABS => {
                KillTimer(h, TRIM_TABS);
                send(h, TRIM_TABS, 0);
            }
            WM_CLOSE => send(h, QUIT, 0),
            WM_DESTROY => {
                let font = GetWindowLongPtrW(h, GWLP_USERDATA);
                if font != 0 {
                    DeleteObject(font as HFONT);
                }
            }
            _ => return DefWindowProcW(h, msg, w, l),
        }
        0
    }
}
