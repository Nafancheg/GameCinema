use super::*;
use layout::{Settings, crop, height, rect, width};

pub struct Video {
    thumb: isize,
    source: HWND,
    pid: u32,
    region: RECT,
    size: SIZE,
    displayed: Option<SIZE>,
    pub hidden: bool,
}

impl Drop for Video {
    fn drop(&mut self) {
        unsafe {
            if self.thumb != 0 {
                DwmUnregisterThumbnail(self.thumb);
            }
        }
    }
}

impl Video {
    pub unsafe fn attach(window: HWND, source: HWND, sel: RECT) -> Result<Self, &'static str> {
        unsafe {
            let mut frame = RECT::default();
            let mut pid = 0;
            GetWindowThreadProcessId(source, &mut pid);
            if source.is_null()
                || pid == 0
                || pid == std::process::id()
                || source == GetDesktopWindow()
                || source == GetShellWindow()
                || GetWindowRect(source, &mut frame) == 0
                || IsIconic(source) != 0
            {
                return Err("Выделите плеер в открытом окне браузера.");
            }
            let mut thumb = 0;
            if DwmRegisterThumbnail(window, source, &mut thumb) < 0 {
                return Err("Windows не может показать это окно.");
            }
            let mut video = Self {
                thumb,
                source,
                pid,
                region: RECT::default(),
                size: SIZE::default(),
                displayed: None,
                hidden: false,
            };
            if DwmQueryThumbnailSourceSize(thumb, &mut video.size) < 0 {
                return Err("Не удалось определить размер окна.");
            }
            video.region = crop(sel, frame, video.size).ok_or("Выделите область видео целиком.")?;
            Ok(video)
        }
    }

    pub unsafe fn alive(&self) -> bool {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(self.source, &mut pid);
            pid == self.pid
        }
    }

    // A minimized window can still own the same player. Keep its original crop
    // and only reconnect to that exact HWND while its owning process is alive.
    unsafe fn current_size(&mut self, window: HWND) -> Option<SIZE> {
        unsafe {
            if !self.alive() || IsWindowVisible(self.source) == 0 || IsIconic(self.source) != 0 {
                return None;
            }
            if self.thumb == 0 {
                let mut thumb = 0;
                if DwmRegisterThumbnail(window, self.source, &mut thumb) < 0 {
                    return None;
                }
                self.thumb = thumb;
            }
            let mut size = SIZE::default();
            if DwmQueryThumbnailSourceSize(self.thumb, &mut size) < 0 {
                self.reset_thumbnail();
                return None;
            }
            (size.cx > 0 && size.cy > 0).then_some(size)
        }
    }

    fn reset_thumbnail(&mut self) {
        if self.thumb != 0 {
            unsafe {
                DwmUnregisterThumbnail(self.thumb);
            }
            self.thumb = 0;
        }
    }

    pub unsafe fn needs_refresh(&mut self, window: HWND) -> bool {
        if self.hidden {
            return false;
        }
        unsafe {
            match (self.displayed, self.current_size(window)) {
                (Some(old), Some(cur)) => {
                    old.cx != cur.cx
                        || old.cy != cur.cy
                        || IsWindowVisible(window) == 0
                        || IsIconic(window) != 0
                        || GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0
                }
                (None, None) => false,
                _ => true,
            }
        }
    }

    pub unsafe fn show(
        &mut self,
        window: HWND,
        prefs: &mut Settings,
        center: Option<POINT>,
    ) -> bool {
        unsafe {
            self.displayed = None;
            if self.hidden {
                ShowWindow(window, SW_HIDE);
                return true;
            }
            let Some(size) = self.current_size(window) else {
                return false;
            };
            // Scale from the selection at capture time, never from a previous resize.
            let Some(region) = crop(self.region, rect(0, 0, self.size.cx, self.size.cy), size)
            else {
                return false;
            };
            let Some((w, h)) = place(window, self.source, prefs, region, center) else {
                return false;
            };
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_RECTSOURCE
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_OPACITY,
                rcSource: region,
                rcDestination: rect(0, 0, w, h),
                opacity: 255,
                fVisible: 1,
                ..Default::default()
            };
            if DwmUpdateThumbnailProperties(self.thumb, &props) < 0 {
                self.reset_thumbnail();
                return false;
            }
            ShowWindow(window, SW_SHOWNOACTIVATE);
            self.displayed = Some(size);
            true
        }
    }
}

pub const STYLE: u32 =
    WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
            WM_NCHITTEST => HTTRANSPARENT as isize,
            WM_CLOSE => 0,
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

pub unsafe fn place(
    window: HWND,
    source: HWND,
    prefs: &mut Settings,
    region: RECT,
    center: Option<POINT>,
) -> Option<(i32, i32)> {
    unsafe {
        let screen = if let Some(p) = center.or_else(|| prefs.origin.map(|(x, y)| POINT { x, y })) {
            MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(source, MONITOR_DEFAULTTONEAREST)
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(screen, &mut info) == 0 {
            return None;
        }
        let mut work = info.rcWork;
        let mut r = prefs.fit(region, work, center);
        // Even a portrait video must leave room for the controls when raised.
        let space = ui::px(GetDpiForWindow(window), quick::SPACE);
        if height(r) + space > height(work) && height(work) > space {
            work.bottom -= space;
            r = prefs.fit(region, work, center);
        }
        let (w, h) = (width(r), height(r));
        prefs.origin = Some((r.left, r.top));
        if SetLayeredWindowAttributes(window, 0, (prefs.alpha as u32 * 255 / 100) as u8, LWA_ALPHA)
            == 0
            || SetWindowPos(window, HWND_TOPMOST, r.left, r.top, w, h, SWP_NOACTIVATE) == 0
        {
            return None;
        }
        Some((w, h))
    }
}
