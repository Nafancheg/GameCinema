#![windows_subsystem = "windows"]
mod bar;
mod browser;
#[cfg(test)]
mod check;
mod drag;
mod layout;
mod overlay;
mod privacy;
mod quick;
mod select;
mod ui;

use layout::Settings;
use overlay::Video;
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const PANEL: *const u16 = w!("GameCinema.Panel");
const VIDEO: *const u16 = w!("GameCinema.Overlay");
const PICKER: *const u16 = w!("GameCinema.Select");
const ACTION: u32 = WM_APP + 1;
const PAUSE: usize = 30;
const REWIND: usize = 31;
const FORWARD: usize = 32;
const MUTE: usize = 33;
const DOWN: usize = 34;
const UP: usize = 35;
const STATUS: usize = 36;
const SKIP_AD: usize = 37;
const CAPTIONS: usize = 38;
const AD_TIMER: usize = 4;
const PICK: usize = 10;
const TOGGLE: usize = 11;
const LOCK: usize = 12;
const DRAG: u32 = WM_APP + 2;
const STOP: usize = 13;
const SMALL: usize = 14;
const LARGE: usize = 15;
const ALPHA: usize = 16;
const FINISH: usize = 19;
const CANCEL: usize = 20;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn cursor() -> POINT {
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        p
    }
}
fn alert(hwnd: HWND, s: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(s).as_ptr(),
            w!("GameCinema"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

struct App {
    panel: HWND,
    window: HWND,
    picker: HWND,
    browser: Option<browser::Browser>,
    video: Option<Video>,
    prefs: Settings,
    picking: bool,
    locked: bool,
}

impl App {
    unsafe fn quick_actions(&mut self) {
        unsafe {
            while let Some(request) = quick::next() {
                if self.locked || self.picking || IsWindowVisible(self.window) == 0 {
                    quick::hide();
                    return;
                }
                match request {
                    quick::Request::Hide => quick::hide(),
                    quick::Request::Toggle => {
                        if quick::visible() {
                            quick::hide();
                            continue;
                        }
                        quick::show(
                            self.panel,
                            self.window,
                            self.prefs,
                            self.game(),
                            self.browser.is_some(),
                        );
                        if self.game() {
                            self.action(STATUS);
                        }
                    }
                    quick::Request::Action(id) if quick::visible() => self.action(id),
                    quick::Request::Seek(fraction) if quick::visible() && self.game() => {
                        let media = self.browser.as_ref().and_then(|b| b.seek(fraction));
                        quick::sync(media);
                    }
                    _ => (),
                }
            }
        }
    }
    fn game(&self) -> bool {
        self.browser.as_ref().is_some_and(|b| b.ratio > 0)
    }
    unsafe fn refresh(&self, message: &'static str) {
        unsafe {
            let hidden = self.video.as_ref().is_some_and(|v| v.hidden)
                || self.browser.as_ref().is_some_and(|b| b.hidden);
            ui::update(
                self.panel,
                self.video.is_some() || self.game(),
                hidden,
                self.prefs,
                self.locked,
                message,
            );
            if self.browser.is_some() {
                EnableWindow(bar::child(self.panel, STOP), 1);
            }
        }
    }
    unsafe fn disconnect(&mut self, reason: &'static str) {
        unsafe {
            drag::disable();
            KillTimer(self.panel, 1);
            KillTimer(self.panel, AD_TIMER);
            ShowWindow(self.window, SW_HIDE);
            self.video = None;
            self.refresh(reason);
        }
    }
    unsafe fn render(&mut self, center: Option<POINT>) {
        unsafe {
            if self.game() {
                let browser = self.browser.as_ref().unwrap();
                if !browser.draw(self.window, &mut self.prefs, center) {
                    self.back_to_browser();
                    alert(self.panel, "Не удалось вывести видео поверх игры.");
                    return;
                }
                if browser.hidden || self.locked {
                    drag::disable();
                } else if !drag::enable(self.panel, self.window) {
                    self.locked = true;
                }
                if !browser.hidden && browser.auto_skip_enabled() {
                    SetTimer(self.panel, AD_TIMER, 500, None);
                } else {
                    KillTimer(self.panel, AD_TIMER);
                }
                if !cfg!(test) {
                    self.prefs.save();
                }
                self.refresh("");
                return;
            }
            if let Some(video) = &mut self.video {
                if video.show(self.window, &mut self.prefs, center) {
                    if video.hidden || self.locked {
                        drag::disable();
                    } else if !drag::enable(self.panel, self.window) {
                        self.locked = true;
                        self.refresh("Не удалось включить перенос. Снимите закрепление.");
                        self.restore();
                        return;
                    }
                    if !cfg!(test) {
                        self.prefs.save();
                    }
                    self.refresh("");
                } else if video.alive() {
                    drag::disable();
                    ShowWindow(self.window, SW_HIDE);
                    self.refresh("Жду окно с видео. Показ возобновится сам.");
                } else {
                    self.disconnect("Окно с видео закрыто. Выделите плеер заново.")
                }
            }
        }
    }
    unsafe fn check_video(&mut self) {
        unsafe {
            if let Some(video) = &mut self.video {
                if !video.alive() {
                    self.disconnect("Окно с видео закрыто. Выделите плеер заново.");
                } else if video.needs_refresh(self.window) {
                    self.render(None);
                }
            }
        }
    }
    unsafe fn move_video(&mut self) {
        unsafe {
            let Some((origin, released)) = drag::take() else {
                return;
            };
            if self.locked || (!self.game() && self.video.as_ref().is_none_or(|v| v.hidden)) {
                return;
            }
            if quick::visible() {
                quick::hide();
            }
            if released {
                let mut r = RECT::default();
                if GetWindowRect(self.window, &mut r) != 0 {
                    self.render(Some(POINT {
                        x: origin.x + layout::width(r) / 2,
                        y: origin.y + layout::height(r) / 2,
                    }));
                }
            } else {
                SetWindowPos(
                    self.window,
                    null_mut(),
                    origin.x,
                    origin.y,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
                );
            }
        }
    }
    unsafe fn restore(&self) {
        unsafe {
            ShowWindow(self.panel, SW_RESTORE);
            SetForegroundWindow(self.panel);
        }
    }
    unsafe fn back_to_browser(&mut self) {
        unsafe {
            self.disconnect("");
            if let Some(b) = self.browser.as_mut() {
                if let Err(e) = b.leave() {
                    alert(self.panel, &e.to_string());
                    return;
                }
                ShowWindow(self.panel, SW_HIDE);
                ui::mode(self.panel, false, true);
                self.refresh("");
            }
        }
    }

    unsafe fn browser_action(&mut self, id: usize, value: isize) {
        unsafe {
            let Some(b) = self.browser.as_mut() else {
                return;
            };
            let owner = b.hwnd;
            match id {
                bar::QUIT => PostQuitMessage(0),
                bar::GAME if b.ratio == 0 && !b.capturing => {
                    if let Err(e) = b.enter(self.window) {
                        let msg = match e {
                            webview2_com::Error::CallbackError(s) => s,
                            _ => e.to_string(),
                        };
                        alert(owner, &msg);
                        return;
                    }
                    ui::mode(self.panel, true, true);
                    ShowWindow(self.panel, SW_SHOWMINNOACTIVE);
                    self.render(None);
                }
                bar::CAPTURE if b.ratio == 0 && !b.capturing => {
                    if let Err(e) = b.capture() {
                        alert(owner, &e.to_string());
                        return;
                    }
                    ui::mode(self.panel, false, true);
                    self.refresh("Покажите окно с видео и нажмите «Выделить».");
                    self.restore();
                }
                bar::LEAVE if b.ratio != 0 => self.back_to_browser(),
                _ => {
                    if let Err(e) = b.command(id, value) {
                        let msg = match e {
                            webview2_com::Error::CallbackError(s) => s,
                            _ => e.to_string(),
                        };
                        alert(owner, &msg);
                    }
                }
            }
        }
    }
    unsafe fn action(&mut self, id: usize) {
        unsafe {
            if self.picking {
                if !matches!(id, FINISH | CANCEL | STOP) {
                    return;
                }
                self.picking = false;
                ShowWindow(self.picker, SW_HIDE);
                ReleaseCapture();
                // Release the full-desktop layered surface between selections.
                SetWindowPos(
                    self.picker,
                    null_mut(),
                    0,
                    0,
                    1,
                    1,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                if id == FINISH
                    && let Some(sel) = select::take()
                {
                    let center = POINT {
                        x: (sel.left + sel.right) / 2,
                        y: (sel.top + sel.bottom) / 2,
                    };
                    let source = GetAncestor(WindowFromPoint(center), GA_ROOT);
                    match Video::attach(self.window, source, sel) {
                        Ok(video) => {
                            self.video = Some(video);
                            SetTimer(self.panel, 1, 1000, None);
                            self.render(None);
                            if self.video.is_some() {
                                return;
                            }
                        }
                        Err(msg) => self.refresh(msg),
                    }
                }
                self.restore();
                return;
            }
            if id == STOP && self.browser.is_some() {
                self.back_to_browser();
                return;
            }
            match id {
                PICK if !self.game() => {
                    self.disconnect("");
                    if IsIconic(self.panel) == 0 {
                        ShowWindow(self.panel, SW_MINIMIZE);
                    }
                    self.picking = true;
                    select::begin(self.picker, self.panel);
                }
                STOP => self.disconnect("Показ отключён"),
                PAUSE | REWIND | FORWARD | MUTE | DOWN | UP | STATUS | SKIP_AD | CAPTIONS
                    if self.game() =>
                {
                    let media = self.browser.as_ref().and_then(|b| b.media(id));
                    quick::refresh(self.prefs, media, media.is_none());
                    if media.is_some() {
                        self.refresh("");
                    } else {
                        self.refresh("Команда недоступна для этого видео.")
                    }
                }
                TOGGLE | LOCK | LARGE | SMALL | ALPHA if self.game() || self.video.is_some() => {
                    match id {
                        TOGGLE => {
                            if let Some(video) = self.video.as_mut() {
                                video.hidden = !video.hidden;
                            } else if let Some(b) = self.browser.as_mut() {
                                b.hidden = !b.hidden;
                            }
                        }
                        LOCK => self.locked = !self.locked,
                        LARGE => self.prefs.width = (self.prefs.width + 64).min(16384),
                        SMALL => self.prefs.width = (self.prefs.width - 64).max(160),
                        ALPHA => {
                            self.prefs.alpha = match self.prefs.alpha {
                                100 => 85,
                                85 => 70,
                                70 => 50,
                                _ => 100,
                            }
                        }
                        _ => (),
                    }
                    self.render(None);
                    quick::refresh(self.prefs, None, false);
                }
                _ => (),
            }
        }
    }
    unsafe fn run(mut self) {
        unsafe {
            self.refresh("");
            if !cfg!(test) {
                if let Some(b) = &self.browser {
                    ShowWindow(b.hwnd, SW_SHOWNORMAL);
                } else {
                    ShowWindow(self.panel, SW_SHOWNORMAL);
                }
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if let Some(b) = &self.browser {
                    if msg.hwnd == b.hwnd && msg.message == bar::EVENT {
                        self.browser_action(msg.wParam, msg.lParam);
                        continue;
                    }
                    if msg.message == WM_KEYDOWN && msg.hwnd == bar::child(b.hwnd, bar::ADDRESS) {
                        if msg.wParam == VK_RETURN as usize {
                            self.browser_action(bar::VISIT, 0);
                            continue;
                        }
                        if msg.wParam == b'A' as usize && GetKeyState(VK_CONTROL as i32) < 0 {
                            SendMessageW(msg.hwnd, 0xB1, 0, -1);
                            continue;
                        }
                    }
                }
                if msg.hwnd == self.panel {
                    match msg.message {
                        quick::WAKE => {
                            self.quick_actions();
                            continue;
                        }
                        DRAG => {
                            self.move_video();
                            continue;
                        }
                        ACTION => {
                            self.action(msg.wParam);
                            continue;
                        }
                        WM_TIMER if msg.wParam == 1 && msg.lParam == 0 => {
                            self.check_video();
                            continue;
                        }
                        WM_TIMER if msg.wParam == quick::PROGRESS_TIMER && msg.lParam == 0 => {
                            if quick::tracking() && self.game() {
                                quick::sync(self.browser.as_ref().and_then(|b| b.media(STATUS)));
                            }
                            continue;
                        }
                        WM_TIMER if msg.wParam == AD_TIMER && msg.lParam == 0 => {
                            if let Some(b) = &self.browser
                                && b.skip_ad(false)
                                && quick::tracking()
                            {
                                quick::sync(b.media(STATUS));
                            }
                            continue;
                        }
                        _ => (),
                    }
                }
                if !self.picking
                    && (msg.hwnd == self.panel || IsChild(self.panel, msg.hwnd) != 0)
                    && msg.message == WM_KEYDOWN
                    && msg.wParam == VK_TAB as usize
                {
                    let prev = GetKeyState(VK_SHIFT as i32) < 0;
                    SetFocus(GetNextDlgTabItem(self.panel, GetFocus(), prev.into()));
                    continue;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            self.disconnect("");
            quick::shutdown();
            if let Some(b) = self.browser.as_mut()
                && b.finish().is_err()
            {
                alert(
                    b.hwnd,
                    "Не удалось очистить историю и кэш. Повторите очистку в настройках.",
                );
            }
            self.browser.take();
            for h in [self.picker, self.window, self.panel] {
                DestroyWindow(h);
            }
        }
    }
}

unsafe fn create(
    class: *const u16,
    proc: WNDPROC,
    ex: u32,
    style: u32,
    cursor: *const u16,
) -> HWND {
    unsafe {
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            hInstance: instance,
            lpszClassName: class,
            lpfnWndProc: proc,
            hIcon: LoadIconW(instance, std::ptr::without_provenance(101)),
            hCursor: LoadCursorW(null_mut(), cursor),
            hbrBackground: GetStockObject(BLACK_BRUSH),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return null_mut();
        }
        CreateWindowExW(
            ex,
            class,
            w!("GameCinema"),
            style,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    }
}
fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut old = FindWindowW(PANEL, null());
        if !old.is_null() && IsWindowVisible(old) == 0 {
            let browser = FindWindowW(bar::CLASS, null());
            if !browser.is_null() {
                old = browser;
            }
        }
        if !old.is_null() {
            ShowWindow(old, SW_RESTORE);
            SetForegroundWindow(old);
            return;
        }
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
        if panel.is_null()
            || window.is_null()
            || picker.is_null()
            || SetLayeredWindowAttributes(picker, 0, 105, LWA_ALPHA) == 0
        {
            alert(null_mut(), "Windows не удалось создать окна GameCinema.");
            return;
        }
        ui::setup(panel);
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
        };
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let browser = if com {
            std::env::var_os("LOCALAPPDATA").and_then(|root| {
                match browser::Browser::new(std::path::PathBuf::from(root).join("GameCinema")) {
                    Ok(b) => Some(b),
                    Err(e) => {
                        alert(
                            panel,
                            &format!("Не удалось запустить WebView2. Доступен захват окна.\n{e}"),
                        );
                        None
                    }
                }
            })
        } else {
            None
        };
        ui::mode(panel, false, browser.is_some());
        App {
            panel,
            window,
            picker,
            browser,
            video: None,
            prefs: Settings::load(),
            picking: false,
            locked: false,
        }
        .run();
        if com {
            CoUninitialize();
        }
    }
}
