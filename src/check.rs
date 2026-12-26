//! Desktop smoke test. Uses two small synthetic windows from separate processes.
//! Run explicitly with cargo test desktop -- --ignored --nocapture
use super::*;
use layout::rect;
use std::time::{Duration, Instant};
const TARGET: *const u16 = w!("GameCinema.DesktopTest");
const COLOR: u32 = 0x44cc44;

unsafe extern "system" fn target(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let progress = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if progress >= 2 {
                    let brush = GetStockObject(DC_BRUSH);
                    SetDCBrushColor(dc, 0x211917);
                    FillRect(dc, &rect(0, 0, 320, 100), brush);
                    ui::label(
                        dc,
                        rect(0, 0, 320, 92),
                        "GameCinema    •    Проверка видео",
                        16,
                        600,
                        0xfff8f6,
                        DT_CENTER,
                    );
                    SetDCBrushColor(dc, 0xc6f66c);
                    FillRect(dc, &rect(0, 94, progress as i32 * 2, 6), brush);
                    EndPaint(hwnd, &ps);
                    return 0;
                }
                FillRect(dc, &rect(0, 0, 320, 100), GetStockObject(BLACK_BRUSH));
                SetDCBrushColor(
                    dc,
                    if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 {
                        COLOR
                    } else {
                        0x3333ee
                    },
                );
                FillRect(dc, &rect(0, 0, 160, 100), GetStockObject(DC_BRUSH));
                EndPaint(hwnd, &ps);
                0
            }
            WM_APP => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 1);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_TIMER if w == 2 => {
                let bit = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, bit + 1);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_DESTROY | WM_TIMER => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[test]
#[ignore]
fn source() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hwnd = create(
            TARGET,
            Some(target),
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            WS_POPUP,
            IDC_ARROW,
        );
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            60,
            80,
            320,
            100,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        SetTimer(hwnd, 1, 12000, None);
        if std::env::var_os("GAMECINIMA_MOVING_SOURCE").is_some() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 2);
            SetTimer(hwnd, 2, 33, None);
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&m);
        }
    }
}

// Exercise the real event loop, with a synthetic selection and no global input.
#[test]
#[ignore]
fn playback() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let panel = create(
            PANEL,
            Some(ui::proc),
            0,
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            IDC_ARROW,
        );
        let window = create(
            VIDEO,
            Some(overlay::proc),
            overlay::STYLE,
            WS_POPUP,
            IDC_ARROW,
        );
        let picker = create(
            PICKER,
            Some(select::proc),
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            WS_POPUP,
            IDC_CROSS,
        );
        ui::setup(panel);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "check::source"])
            .env("GAMECINIMA_MOVING_SOURCE", "1")
            .spawn()
            .unwrap();
        let start = Instant::now();
        let src = loop {
            let h = FindWindowW(TARGET, null());
            if !h.is_null() && IsWindowVisible(h) != 0 {
                break h;
            }
            assert!(start.elapsed().as_secs() < 4);
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut app = App {
            panel,
            window,
            picker,
            browser: None,
            video: None,
            prefs: Settings {
                origin: Some((60, 80)),
                width: 320,
                alpha: 100,
            },
            picking: true,
            locked: false,
        };
        SetWindowLongPtrW(picker, GWLP_USERDATA, panel as isize);
        SendMessageW(picker, WM_LBUTTONDOWN, 0, 60 | (80 << 16));
        SendMessageW(picker, WM_LBUTTONUP, 0, 380 | (180 << 16));
        let mut message = MSG::default();
        assert_ne!(
            PeekMessageW(&mut message, panel, ACTION, ACTION, PM_REMOVE),
            0
        );
        assert_eq!(message.wParam, FINISH);
        app.action(message.wParam);
        assert!(app.video.is_some());
        assert_ne!(IsWindowVisible(window), 0);
        assert!(!app.locked, "mouse hook failed");
        let fg = GetForegroundWindow();
        let start = POINT { x: 113, y: 119 };
        let outside = POINT { x: 490, y: 320 };
        assert!(!drag::handle(WM_LBUTTONDOWN, start));
        assert!(!drag::handle(WM_MOUSEWHEEL, start));
        assert!(!drag::handle(WM_RBUTTONDOWN, outside));
        assert!(!drag::handle(WM_MOUSEMOVE, start));
        assert!(!drag::handle(WM_RBUTTONUP, start));
        assert!(drag::take().is_none());
        assert!(drag::handle(WM_RBUTTONDOWN, start));
        assert!(!drag::handle(WM_MOUSEMOVE, POINT { x: 121, y: 129 }));
        assert!(!drag::handle(WM_MOUSEMOVE, POINT { x: 161, y: 142 }));
        assert_ne!(PeekMessageW(&mut message, panel, DRAG, DRAG, PM_REMOVE), 0);
        app.move_video();
        let mut r = RECT::default();
        GetWindowRect(window, &mut r);
        assert_eq!((r.left, r.top), (108, 103));
        assert!(drag::handle(WM_RBUTTONUP, outside));
        assert_ne!(PeekMessageW(&mut message, panel, DRAG, DRAG, PM_REMOVE), 0);
        app.move_video();
        GetWindowRect(window, &mut r);
        assert_eq!((r.left, r.top), (437, 281));
        assert_eq!(app.prefs.origin, Some((437, 281)));
        assert_eq!(fg, GetForegroundWindow());
        app.action(LOCK);
        assert!(app.locked);
        assert!(!drag::handle(WM_RBUTTONDOWN, outside));
        app.action(LOCK);
        assert!(!app.locked);
        assert!(drag::handle(WM_RBUTTONDOWN, outside));
        assert!(drag::handle(WM_RBUTTONUP, outside));
        app.quick_actions();
        assert!(quick::visible());
        assert!(!quick::wheel(outside, 120));
        quick::simulate_click(&mut app, ALPHA);
        assert_eq!(app.prefs.alpha, 85);
        assert_eq!(fg, GetForegroundWindow());
        app.action(TOGGLE);
        assert!(!quick::visible());
        assert_eq!(IsWindowVisible(window), 0);
        assert!(!drag::handle(WM_RBUTTONDOWN, outside));
        app.action(TOGGLE);
        assert_ne!(IsWindowVisible(window), 0);
        // Make room for the strip at the bottom, then restore the saved position.
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert_ne!(
            GetMonitorInfoW(
                MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
                &mut info
            ),
            0
        );
        let bottom = info.rcWork.bottom;
        app.render(Some(POINT {
            x: outside.x,
            y: bottom - 1,
        }));
        GetWindowRect(window, &mut r);
        assert_eq!(r.bottom, bottom);
        let saved = app.prefs;
        let p = POINT {
            x: r.left + 16,
            y: r.top + 16,
        };
        assert!(drag::handle(WM_RBUTTONDOWN, p));
        assert!(drag::handle(WM_RBUTTONUP, p));
        app.quick_actions();
        GetWindowRect(window, &mut r);
        assert!(r.bottom < quick::panel_point().y && quick::panel_point().y < bottom);
        quick::simulate_click(&mut app, ALPHA);
        quick::simulate_leave();
        GetWindowRect(window, &mut r);
        assert_eq!(r.bottom, bottom);
        assert_eq!(saved.origin, app.prefs.origin);
        assert_eq!(fg, GetForegroundWindow());
        app.prefs.origin = Some((437, 281));
        app.prefs.alpha = 85;
        app.render(None);
        // Switching away must not lose the source, or override a manual hide.
        let previous = app.prefs;
        ShowWindow(src, SW_SHOWMINNOACTIVE);
        assert_ne!(IsIconic(src), 0);
        app.check_video();
        app.check_video();
        assert!(app.video.is_some());
        assert_eq!(IsWindowVisible(window), 0);
        assert!(!drag::handle(WM_RBUTTONDOWN, outside));
        ShowWindow(src, SW_SHOWNOACTIVATE);
        assert_eq!(IsIconic(src), 0);
        DwmFlush();
        app.check_video();
        assert_ne!(IsWindowVisible(window), 0);
        assert_eq!(app.prefs, previous);
        app.action(LOCK);
        ShowWindow(src, SW_HIDE);
        app.check_video();
        assert!(app.video.is_some());
        assert_eq!(IsWindowVisible(window), 0);
        ShowWindow(src, SW_SHOWNOACTIVATE);
        app.check_video();
        assert_ne!(IsWindowVisible(window), 0);
        assert!(app.locked);
        assert!(!drag::handle(WM_RBUTTONDOWN, outside));
        for (width, height) in [(400, 150), (320, 100)] {
            assert_ne!(
                SetWindowPos(
                    src,
                    null_mut(),
                    0,
                    0,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER
                ),
                0
            );
            DwmFlush();
            app.check_video();
            GetWindowRect(window, &mut r);
            assert_eq!(r.bottom - r.top, 320 * height / width);
            assert_eq!(app.prefs, previous);
        }
        app.action(TOGGLE);
        ShowWindow(src, SW_HIDE);
        app.check_video();
        ShowWindow(src, SW_SHOWNOACTIVATE);
        app.check_video();
        assert_eq!(IsWindowVisible(window), 0);
        app.action(TOGGLE);
        assert_ne!(IsWindowVisible(window), 0);
        assert_eq!(fg, GetForegroundWindow());
        println!("Restored after minimize, hide and resize. Lock and manual hide preserved.");
        SetTimer(panel, 3, 550, Some(done));
        app.run();
        PostMessageW(src, WM_CLOSE, 0, 0);
        child.wait().unwrap();
    }
}
unsafe extern "system" fn done(panel: HWND, _msg: u32, _id: usize, _time: u32) {
    unsafe {
        PostMessageW(panel, WM_CLOSE, 0, 0);
    }
}

unsafe fn sample(p: POINT) -> u32 {
    unsafe {
        let start = Instant::now();
        let mut msg = MSG::default();
        while start.elapsed() < Duration::from_millis(330) {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        DwmFlush();
        let dc = GetDC(null_mut());
        let c = GetPixel(dc, p.x, p.y);
        ReleaseDC(null_mut(), dc);
        c
    }
}

#[test]
#[ignore]
fn desktop() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "check::source"])
            .spawn()
            .unwrap();
        let start = Instant::now();
        let src = loop {
            let h = FindWindowW(TARGET, null());
            if !h.is_null() && IsWindowVisible(h) != 0 {
                break h;
            }
            assert!(start.elapsed().as_secs() < 4);
            std::thread::sleep(Duration::from_millis(10));
        };
        let w = create(
            VIDEO,
            Some(overlay::proc),
            overlay::STYLE,
            WS_POPUP,
            IDC_ARROW,
        );
        let mut vid = Video::attach(w, src, rect(60, 80, 160, 100)).unwrap();
        let mut prefs = Settings {
            width: 160,
            origin: Some((220, 80)),
            alpha: 100,
        };
        let p = POINT { x: 300, y: 130 };
        let fg = GetForegroundWindow();
        let base = sample(p);
        let hit = WindowFromPoint(p);
        assert!(vid.show(w, &mut prefs, None));
        let first = sample(p);
        println!("DWM output 1: {first:06x}");
        assert_eq!(
            WindowFromPoint(p),
            hit,
            "Mouse hit test must skip the overlay"
        );
        assert_eq!(fg, GetForegroundWindow(), "Overlay stole focus");
        // Cover only the source crop with a separate opaque top-level window.
        // Verify both pixels, so a failed cover cannot produce a false pass.
        let cover = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            null(),
            WS_POPUP | WS_VISIBLE | 6, // SS_WHITERECT
            60,
            80,
            160,
            100,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!cover.is_null());
        SetWindowPos(
            cover,
            HWND_TOPMOST,
            60,
            80,
            160,
            100,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let occluded = sample(POINT { x: 140, y: 130 });
        let thumbnail = sample(p);
        DestroyWindow(cover);
        println!("Cover: {occluded:06x}, thumbnail: {thumbnail:06x}");
        assert_eq!(occluded, 0xffffff);
        assert_eq!(thumbnail, first);
        ShowWindow(src, SW_SHOWMINNOACTIVE);
        assert!(vid.needs_refresh(w));
        assert!(!vid.show(w, &mut prefs, None));
        ShowWindow(w, SW_HIDE);
        assert!(!vid.needs_refresh(w));
        ShowWindow(src, SW_SHOWNOACTIVATE);
        DwmFlush();
        assert!(vid.needs_refresh(w));
        assert!(vid.show(w, &mut prefs, None));
        assert_eq!(sample(p), first);
        assert!(!vid.needs_refresh(w));
        PostMessageW(src, WM_APP, 0, 0);
        let second = sample(p);
        println!("DWM output 2: {second:06x}");
        prefs.alpha = 50;
        assert!(vid.show(w, &mut prefs, None));
        let half = sample(p);
        println!("50% output: {half:06x}");
        vid.hidden = true;
        assert!(vid.show(w, &mut prefs, None));
        let hidden = sample(p);
        println!("Hidden: {hidden:06x}");
        PostMessageW(src, WM_CLOSE, 0, 0);
        child.wait().unwrap();
        assert!(!vid.alive());
        assert!((first >> 8) & 255 > 150 && (first & 255) < 120);
        assert!(second & 255 > 180 && (second >> 8) & 255 < 120);
        assert!((half & 255).abs_diff(((base & 255) + (second & 255)) / 2) < 18);
        assert_eq!(IsWindowVisible(w), 0);
    }
}
