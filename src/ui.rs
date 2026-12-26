use super::*;
use layout::{height, rect, width};
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};

const BG: u32 = 0x211917;
const TEXT: u32 = 0xfff8f6;
const SOFT: u32 = 0xcebfbb;
const MINT: u32 = 0xc6f66c;
const SURFACE: u32 = 0x3c302c;
const W: i32 = 448;
const H: i32 = 351;
const BUTTONS: [(usize, &str, i32, i32, i32, i32); 13] = [
    (PICK, "Выделить видео на экране", 24, 94, 400, 48),
    (REWIND, "−10 с", 24, 94, 58, 48),
    (PAUSE, "Пуск / пауза", 87, 94, 109, 48),
    (FORWARD, "+10 с", 201, 94, 58, 48),
    (DOWN, "−", 267, 94, 38, 48),
    (MUTE, "Звук", 310, 94, 71, 48),
    (UP, "+", 386, 94, 38, 48),
    (SMALL, "−", 24, 186, 46, 36),
    (LARGE, "+", 147, 186, 46, 36),
    (ALPHA, "100 %", 205, 186, 94, 36),
    (TOGGLE, "Скрыть", 311, 186, 113, 36),
    (LOCK, "Закрепить", 24, 242, 193, 38),
    (STOP, "Отключить показ", 231, 242, 193, 38),
];

#[derive(Clone, Copy, Default)]
struct View {
    active: bool,
    hidden: bool,
    locked: bool,
    prefs: Settings,
    message: &'static str,
}
thread_local! {static VIEW:Cell<View>=Cell::new(View::default());}

unsafe fn font(face: *const u16, size: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            face,
        )
    }
}
pub unsafe fn label(dc: HDC, mut r: RECT, s: &str, size: i32, weight: i32, color: u32, align: u32) {
    unsafe {
        let font = font(w!("Segoe UI"), size, weight);
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            wide(s).as_ptr(),
            -1,
            &mut r,
            DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | align,
        );
        SelectObject(dc, old);
        DeleteObject(font);
    }
}
// Use the Windows Settings glyph separately so font fallback cannot change
// the spacing or baseline of the localized caption.
unsafe fn settings_label(dc: HDC, r: RECT, caption: &str, dpi: u32, fg: u32) {
    unsafe {
        let d = |v| px(dpi, v);
        let text = wide(caption);
        let face = font(w!("Segoe UI"), d(15), 600);
        let old = SelectObject(dc, face);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, fg);
        let flags = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
        let mut measured = RECT::default();
        DrawTextW(dc, text.as_ptr(), -1, &mut measured, flags | DT_CALCRECT);
        let icon = d(18);
        let gap = d(8);
        let total = icon + gap + width(measured);
        let x = r.left + (width(r) - total) / 2;
        let mut title = rect(x + icon + gap, r.top, width(measured), height(r));
        DrawTextW(dc, text.as_ptr(), -1, &mut title, flags);
        let symbols = font(w!("Segoe MDL2 Assets"), d(16), 400);
        SelectObject(dc, symbols);
        let mut gear = rect(x, r.top, icon, height(r));
        DrawTextW(dc, w!("\u{e713}"), -1, &mut gear, flags | DT_CENTER);
        SelectObject(dc, old);
        DeleteObject(symbols);
        DeleteObject(face);
    }
}
#[test]
#[ignore = "Check Windows toolbar text and glyph placement at multiple DPIs"]
fn settings_dpi() {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 288,
                biHeight: -400,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
        assert!(!bmp.is_null());
        let old = SelectObject(dc, bmp);
        fill(dc, rect(0, 0, 288, 400), BG);
        let mut y = 0;
        for dpi in [96, 120, 144, 192] {
            for name in ["Настройки", "Приватно"] {
                let (w, h) = (px(dpi, 144), px(dpi, 34));
                let r = rect(0, y, w, h);
                fill(dc, r, SURFACE);
                settings_label(dc, r, name, dpi, TEXT);
                let ink = |x| (y..y + h).any(|line| GetPixel(dc, x, line) & 255 > 130);
                let left = (0..w).find(|&x| ink(x)).unwrap();
                let right = w - 1 - (0..w).rfind(|&x| ink(x)).unwrap();
                assert!(
                    left.min(right) >= px(dpi, 8) && (left - right).abs() <= px(dpi, 4),
                    "{name}, dpi {dpi}, margins {left} / {right}"
                );
                y += h;
            }
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}
pub unsafe fn fill(dc: HDC, r: RECT, color: u32) {
    unsafe {
        SetDCBrushColor(dc, color);
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
    }
}
pub fn px(dpi: u32, v: i32) -> i32 {
    (v * dpi as i32 + 48) / 96
}

unsafe fn resize(hwnd: HWND, dpi: u32, origin: Option<(i32, i32)>) {
    unsafe {
        let d = |v| px(dpi, v);
        let mut r = rect(0, 0, d(W), d(H));
        AdjustWindowRectExForDpi(&mut r, GetWindowLongW(hwnd, GWL_STYLE) as u32, 0, 0, dpi);
        let (x, y) = origin.unwrap_or_else(|| {
            (
                (GetSystemMetrics(SM_CXSCREEN) - width(r)) / 2,
                (GetSystemMetrics(SM_CYSCREEN) - height(r)) / 2,
            )
        });
        SetWindowPos(
            hwnd,
            null_mut(),
            x,
            y,
            width(r),
            height(r),
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        for (id, _, x, y, w, h) in BUTTONS {
            MoveWindow(GetDlgItem(hwnd, id as i32), d(x), d(y), d(w), d(h), 1);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}
pub unsafe fn setup(hwnd: HWND) {
    unsafe {
        let dark = 1i32;
        DwmSetWindowAttribute(hwnd, 20, (&dark as *const i32).cast(), 4);
        for (id, name, _, _, _, _) in BUTTONS {
            CreateWindowExW(
                0,
                w!("BUTTON"),
                wide(name).as_ptr(),
                WS_CHILD
                    | (if id < PAUSE { WS_VISIBLE } else { 0 })
                    | WS_TABSTOP
                    | BS_OWNERDRAW as u32,
                0,
                0,
                1,
                1,
                hwnd,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
        }
        resize(hwnd, GetDpiForWindow(hwnd), None);
    }
}

pub unsafe fn mode(hwnd: HWND, game: bool, has_browser: bool) {
    unsafe {
        for id in [PICK, PAUSE, REWIND, FORWARD, DOWN, MUTE, UP] {
            ShowWindow(
                GetDlgItem(hwnd, id as i32),
                if game == (id != PICK) {
                    SW_SHOWNA
                } else {
                    SW_HIDE
                },
            );
        }
        bar::set(
            hwnd,
            STOP,
            if has_browser {
                "В браузер"
            } else {
                "Отключить показ"
            },
        );
    }
}
pub unsafe fn update(
    hwnd: HWND,
    active: bool,
    hidden: bool,
    prefs: Settings,
    locked: bool,
    message: &'static str,
) {
    unsafe {
        VIEW.set(View {
            active,
            hidden,
            locked,
            prefs,
            message,
        });
        for id in [SMALL, LARGE, TOGGLE, ALPHA, LOCK, STOP] {
            let button = GetDlgItem(hwnd, id as i32);
            EnableWindow(button, active.into());
            if id == LOCK {
                SetWindowTextW(
                    button,
                    if locked {
                        w!("Открепить")
                    } else {
                        w!("Закрепить")
                    },
                );
            }
            if id == TOGGLE {
                SetWindowTextW(
                    button,
                    if hidden {
                        w!("Показать")
                    } else {
                        w!("Скрыть")
                    },
                );
            }
            if id == ALPHA {
                SetWindowTextW(button, wide(&format!("{} %", prefs.alpha)).as_ptr());
            }
            InvalidateRect(button, null(), 0);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn paint(hwnd: HWND, dc: HDC) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        let d = |v| px(dpi, v);
        let r = |x, y, w, h| rect(d(x), d(y), d(w), d(h));
        let v = VIEW.get();
        fill(dc, r(0, 0, W, H), BG);
        let text = |x, y, w, h, s: &str, sz, weight, col| {
            label(dc, r(x, y, w, h), s, d(sz), weight, col, DT_LEFT)
        };
        let pts = [
            POINT { x: d(26), y: d(26) },
            POINT { x: d(26), y: d(50) },
            POINT { x: d(46), y: d(38) },
        ];
        SetDCBrushColor(dc, MINT);
        let old = SelectObject(dc, GetStockObject(DC_BRUSH));
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        Polygon(dc, pts.as_ptr(), 3);
        SelectObject(dc, old);
        SelectObject(dc, pen);
        text(56, 16, 260, 40, "GameCinema", 27, 700, TEXT);
        let (msg, color) = if !v.message.is_empty() {
            (v.message, SOFT)
        } else if !v.active {
            ("Обведите плеер мышью и вернитесь в игру.", SOFT)
        } else if v.hidden {
            ("Видео скрыто. Звук остаётся в браузере.", SOFT)
        } else {
            if v.locked {
                ("Видео закреплено. Все клики проходят в игру.", MINT)
            } else {
                ("ПКМ по видео — панель. Потяните для переноса.", MINT)
            }
        };
        text(24, 56, 402, 26, msg, 15, 400, color);
        for (x, w, s) in [
            (24, 169, "Ширина"),
            (205, 105, "Видимость"),
            (311, 113, "Показ"),
        ] {
            text(x, 156, w, 23, s, 14, 500, SOFT);
        }
        label(
            dc,
            r(70, 186, 77, 36),
            &format!("{} px", v.prefs.width),
            d(14),
            600,
            TEXT,
            DT_CENTER,
        );
        fill(dc, r(24, 297, 400, 1), SURFACE);
        text(
            24,
            304,
            401,
            32,
            if v.locked {
                "Нажмите «Открепить», чтобы передвинуть видео."
            } else {
                "Короткий ПКМ — панель, зажатый — перенос."
            },
            15,
            400,
            SOFT,
        );
    }
}

pub unsafe fn button(item: &DRAWITEMSTRUCT) {
    unsafe {
        let dc = item.hDC;
        let r = item.rcItem;
        let id = item.CtlID as usize;
        let dpi = GetDpiForWindow(item.hwndItem);
        let mut buf = [0u16; 80];
        let n = GetWindowTextW(item.hwndItem, buf.as_mut_ptr(), 80);
        let caption = String::from_utf16_lossy(&buf[..n as usize]);
        let active = item.itemState & ODS_DISABLED == 0;
        let (bg, fg) = if !active {
            (0x302724, 0x928581)
        } else if id == PICK || id == bar::GAME || id == PAUSE || id == IDOK as usize {
            (MINT, BG)
        } else {
            (SURFACE, TEXT)
        };
        let bg = if item.itemState & ODS_SELECTED != 0 {
            0x9fba68
        } else {
            bg
        };
        fill(dc, r, BG);
        SetDCBrushColor(dc, bg);
        let old = SelectObject(dc, GetStockObject(DC_BRUSH));
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let rad = px(dpi, 15);
        RoundRect(dc, r.left, r.top, r.right, r.bottom, rad, rad);
        SelectObject(dc, old);
        SelectObject(dc, pen);
        let size = match id {
            PICK => 17,
            SMALL | LARGE => 22,
            _ => 15,
        };
        if id == bar::PRIVACY {
            settings_label(dc, r, &caption, dpi, fg);
        } else {
            label(dc, r, &caption, px(dpi, size), 600, fg, DT_CENTER);
        }
        if item.itemState & ODS_FOCUS != 0 {
            let mut inner = r;
            InflateRect(&mut inner, -5, -5);
            DrawFocusRect(dc, &inner);
        }
    }
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                paint(hwnd, dc);
                EndPaint(hwnd, &ps);
            }
            WM_PRINTCLIENT if w != 0 => paint(hwnd, w as HDC),
            WM_DRAWITEM if l != 0 => {
                button(&*(l as *const DRAWITEMSTRUCT));
                return 1;
            }
            WM_ERASEBKGND => return 1,
            WM_DPICHANGED if l != 0 => {
                let r = *(l as *const RECT);
                resize(hwnd, (w & 65535) as u32, Some((r.left, r.top)));
            }
            WM_COMMAND if w >> 16 == 0 => {
                PostMessageW(hwnd, ACTION, w & 65535, 0);
            }
            WM_CLOSE => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        0
    }
}
