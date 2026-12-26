//! A non-activating popup. No child controls, focus changes or global hotkeys.
mod icons;
mod tip;
use super::*;
use layout::{height, rect, width};
use std::{
    cell::RefCell,
    collections::VecDeque,
    time::{Duration, Instant},
};

pub const WAKE: u32 = WM_APP + 3;
pub const PROGRESS_TIMER: usize = 2;
const DISMISS: usize = 80;
const SEEK: usize = 81;
const TRACK_HEIGHT: i32 = 14;
const TRACK_INSET: f64 = 17.;
const TRACK_Y: f32 = 11.;
const HEIGHT: i32 = 46;
const GAP: i32 = 5;
pub const SPACE: i32 = HEIGHT + TRACK_HEIGHT + GAP;
const GRACE: Duration = Duration::from_millis(480);
#[derive(Clone, Copy)]
pub enum Request {
    Toggle,
    Hide,
    Action(usize),
    Seek(f64),
}

#[derive(Default, Clone, Copy, PartialEq)]
pub struct Media {
    pub paused: bool,
    pub muted: bool,
    pub ad: bool,
    pub can_skip: bool,
    pub show_cc: bool,
    pub can_caption: bool,
    pub captioned: bool,
    pub volume: u8,
    pub position: Option<f64>,
    pub range: (f64, f64),
}

#[derive(Default, Clone, Copy)]
struct Popup {
    hwnd: HWND,
    panel: HWND,
    video: HWND,
    bounds: RECT,
    work_top: i32,
    compact: bool,
    shifted: Option<(i32, i32)>,
    entered: bool,
    open: bool,
    game: bool,
    has_browser: bool,
    preview: Option<f64>,
    prefs: Settings,
    media: Media,
    hovered: usize,
    seek_x: i32,
    pressed: usize,
    remainder: i32,
    left_at: Option<Instant>,
    failed: bool,
}
thread_local! {
    static STATE:Cell<Popup>=Cell::new(Popup::default());
    static QUEUE:RefCell<VecDeque<Request>>=const{RefCell::new(VecDeque::new())};
}

// Execute commands outside window procedures and hook callbacks. A WebView2
// completion can pump messages, so keep the actual requests in a separate queue.
pub fn post(panel: HWND, request: Request) {
    let wake = QUEUE.with_borrow_mut(|q| {
        let first = q.is_empty();
        if q.len() < 48 {
            q.push_back(request);
        }
        first
    });
    if wake {
        unsafe {
            PostMessageW(panel, WAKE, 0, 0);
        }
    }
}
pub fn next() -> Option<Request> {
    QUEUE.with_borrow_mut(|q| q.pop_front())
}
pub fn visible() -> bool {
    STATE.get().open
}
pub fn tracking() -> bool {
    let s = STATE.get();
    s.open && s.game && s.preview.is_none()
}
// Only repaint if a change is visible. The progress timer never moves the window.
pub fn sync(media: Option<Media>) {
    let mut s = STATE.get();
    if !tracking() {
        return;
    }
    let old = s.media;
    if let Some(media) = media {
        s.media = media;
    } else {
        s.media.position = None;
        s.media.can_skip = false;
    }
    STATE.set(s);
    tip::update(s);
    let pixel = |m: Media| {
        m.position
            .map(|p| (p * width(s.bounds) as f64).round() as i32)
    };
    if pixel(old) != pixel(s.media)
        || (Media {
            position: s.media.position,
            range: s.media.range,
            ..old
        }) != s.media
    {
        icons::present(s);
    }
}
pub fn contains(p: POINT) -> bool {
    let s = STATE.get();
    let mut r = RECT::default();
    s.open && unsafe { GetWindowRect(s.hwnd, &mut r) != 0 && PtInRect(&r, p) != 0 }
}

pub fn wheel(p: POINT, delta: i32) -> bool {
    let mut s = STATE.get();
    if !s.game || !contains(p) {
        return false;
    }
    s.remainder += delta;
    let steps = s.remainder / 120;
    s.remainder %= 120;
    STATE.set(s);
    for _ in 0..steps.abs().min(10) {
        post(s.panel, Request::Action(if steps > 0 { UP } else { DOWN }));
    }
    true
}

pub fn hide() {
    let mut s = STATE.get();
    QUEUE.with_borrow_mut(|q| q.clear());
    if !s.open {
        return;
    }
    s.open = false;
    s.preview = None;
    STATE.set(s);
    tip::hide();
    unsafe {
        KillTimer(s.hwnd, 1);
        KillTimer(s.panel, PROGRESS_TIMER);
        if GetCapture() == s.hwnd {
            ReleaseCapture();
        }
        ShowWindow(s.hwnd, SW_HIDE);
        let mut r = RECT::default();
        if let Some((from, to)) = s.shifted
            && GetWindowRect(s.video, &mut r) != 0
            && r.top == to
        {
            move_to(s.video, r.left, from);
        }
    }
}
pub fn shutdown() {
    hide();
    tip::shutdown();
    let h = STATE.take().hwnd;
    if !h.is_null() {
        unsafe {
            DestroyWindow(h);
        }
    }
}

impl Popup {
    fn design_height(self) -> i32 {
        if self.game {
            HEIGHT + TRACK_HEIGHT
        } else {
            HEIGHT
        }
    }
    fn fraction(self, x: i32) -> f64 {
        let w = self.design_width() as f64;
        ((x as f64 * w / width(self.bounds) as f64 - TRACK_INSET) / (w - 2. * TRACK_INSET))
            .clamp(0., 1.)
    }
    fn design_width(self) -> i32 {
        if !self.game {
            if self.has_browser { 206 } else { 168 }
        } else {
            let base = if self.compact { 380 } else { 456 };
            base + if self.media.show_cc { 38 } else { 0 }
        }
    }
    fn items(self) -> impl Iterator<Item = (usize, i32)> {
        [
            (REWIND, 24),
            (PAUSE, 62),
            (if self.media.ad { SKIP_AD } else { FORWARD }, 100),
            (DOWN, 149),
            (MUTE, 187),
            (UP, 225),
            (CAPTIONS, 263),
            (SMALL, 274),
            (LARGE, 312),
            (ALPHA, 350),
            (STOP, 395),
            (DISMISS, 433),
        ]
        .into_iter()
        .filter_map(move |(id, x)| {
            if id == CAPTIONS && (!self.game || !self.media.show_cc) {
                return None;
            }
            if !self.game {
                if !self.has_browser {
                    match id {
                        STOP => return None,
                        DISMISS => return Some((id, 145)),
                        _ => (),
                    }
                }
                return (x >= 274).then_some((id, x - 250));
            }
            let x = if self.media.show_cc && x >= 274 {
                x + 38
            } else {
                x
            };
            if !self.compact {
                return Some((id, x));
            }
            match id {
                DOWN | UP => None,
                MUTE => Some((id, 149)),
                _ => Some((id, if x >= 263 { x - 76 } else { x })),
            }
        })
    }
    fn placement(&mut self, video: RECT, work: RECT, dpi: u32) -> i32 {
        self.work_top = work.top;
        self.compact = width(video) < ui::px(dpi, 392);
        let w = ui::px(dpi, self.design_width())
            .min(width(video).max(ui::px(dpi, 296)))
            .min(width(work));
        let h = ui::px(dpi, self.design_height()).min(height(work));
        let x = (video.left + (width(video) - w) / 2).clamp(work.left, work.right - w);
        let gap = ui::px(dpi, self.design_height() + GAP) - h;
        let y = (video.bottom + gap).min(work.bottom - h);
        self.bounds = rect(x, y, w, h);
        y - gap - height(video)
    }
    fn arrange(&mut self) -> bool {
        unsafe {
            let mut r = RECT::default();
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetWindowRect(self.video, &mut r) == 0
                || GetMonitorInfoW(
                    MonitorFromWindow(self.video, MONITOR_DEFAULTTONEAREST),
                    &mut info,
                ) == 0
            {
                return false;
            }
            // The overlay's saved origin always refers to its position without the strip.
            let original = self.prefs.origin.map_or(r.top, |(_, y)| y);
            let top = self.placement(r, info.rcWork, GetDpiForWindow(self.video));
            if top != r.top && !move_to(self.video, r.left, top) {
                return false;
            }
            self.shifted = (top != original).then_some((original, top));
            true
        }
    }
}
fn move_to(h: HWND, x: i32, y: i32) -> bool {
    unsafe {
        SetWindowPos(
            h,
            null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        ) != 0
    }
}
pub fn show(panel: HWND, video: HWND, prefs: Settings, game: bool, has_browser: bool) {
    unsafe {
        let mut h = STATE.get().hwnd;
        if h.is_null() {
            h = create(
                w!("GameCinema.Quick"),
                Some(proc),
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                WS_POPUP,
                IDC_ARROW,
            );
            if h.is_null() {
                return;
            }
        }
        STATE.set(Popup {
            hwnd: h,
            panel,
            video,
            open: true,
            game,
            has_browser,
            prefs,
            ..Default::default()
        });
        refresh(prefs, None, false);
        if visible() {
            SetTimer(h, 1, 80, None);
            if game {
                SetTimer(panel, PROGRESS_TIMER, 500, None);
            }
        }
    }
}
pub fn refresh(prefs: Settings, media: Option<Media>, failed: bool) {
    let mut s = STATE.get();
    if !s.open {
        return;
    }
    s.prefs = prefs;
    if let Some(media) = media {
        s.media = media;
    } else if failed {
        s.media.can_skip = false;
        s.media.position = None;
    }
    s.failed = failed;
    if !s.arrange() {
        hide();
        return;
    }
    STATE.set(s);
    if !icons::present(s) {
        hide();
        return;
    }
    unsafe {
        SetWindowPos(
            s.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    tip::update(s);
}
fn hit(s: Popup, point: POINT) -> usize {
    if point.y < 0 || point.y >= height(s.bounds) {
        return 0;
    }
    let x = point.x * s.design_width() / width(s.bounds);
    if s.game && point.y * s.design_height() < 18 * height(s.bounds) {
        return if s.media.position.is_some() && (6..=s.design_width() - 6).contains(&x) {
            SEEK
        } else {
            0
        };
    }
    s.items()
        .filter(|(id, _)| match *id {
            SKIP_AD => s.media.can_skip,
            CAPTIONS => s.media.can_caption,
            REWIND => !s.media.ad,
            _ => true,
        })
        .find_map(|(id, center)| ((x - center).abs() <= 18).then_some(id))
        .unwrap_or(0)
}

fn pointer(h: HWND, p: POINT, now: Instant) {
    let mut s = STATE.get();
    if !s.open || s.preview.is_some() {
        return;
    }
    let mut point = p;
    let id = if contains(p) {
        s.entered = true;
        s.left_at = None;
        unsafe {
            ScreenToClient(h, &mut point);
        }
        hit(s, point)
    } else {
        s.pressed = 0;
        let mut video = RECT::default();
        if !s.entered
            && unsafe { GetWindowRect(s.video, &mut video) != 0 }
            && p.x >= video.left
            && p.x < video.right
            && p.y >= video.top
            && p.y < s.bounds.top
        {
            s.left_at = None;
        } else if now.duration_since(*s.left_at.get_or_insert(now)) >= GRACE {
            hide();
            return;
        }
        0
    };
    let changed = s.hovered != id;
    let moved = id == SEEK && s.seek_x != point.x;
    if id == SEEK {
        s.seek_x = point.x;
    }
    s.hovered = id;
    STATE.set(s);
    if changed || moved {
        tip::update(s);
    }
    if changed {
        icons::present(s);
    }
}

// Preview locally while dragging. Send a single seek on release, even if the
// pointer has left this non-activating window and Windows limits capture.
fn scrub(mut s: Popup, x: i32, release: bool) {
    let fraction = s.fraction(x);
    s.seek_x = x;
    if release {
        s.preview = None;
        s.media.position = Some(fraction);
        s.pressed = 0;
        STATE.set(s);
        unsafe {
            if GetCapture() == s.hwnd {
                ReleaseCapture();
            }
        }
        post(s.panel, Request::Seek(fraction));
    } else {
        if s.preview == Some(fraction) {
            return;
        }
        s.preview = Some(fraction);
        STATE.set(s);
    }
    tip::update(s);
    icons::present(s);
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
            WM_ERASEBKGND => return 1,
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                let mut s = STATE.get();
                if s.preview.take().is_some() {
                    s.pressed = 0;
                    s.hovered = 0;
                    tip::hide();
                    STATE.set(s);
                    if GetCapture() == h {
                        ReleaseCapture();
                    }
                    icons::present(s);
                }
            }
            WM_TIMER if STATE.get().preview.is_some() => {
                let s = STATE.get();
                scrub(
                    s,
                    cursor().x - s.bounds.left,
                    GetAsyncKeyState(VK_LBUTTON as i32) >= 0,
                );
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if STATE.get().preview.is_some() => {
                scrub(STATE.get(), l as i16 as i32, msg == WM_LBUTTONUP);
            }
            WM_TIMER | WM_MOUSEMOVE => pointer(h, cursor(), Instant::now()),
            WM_RBUTTONUP | WM_CLOSE => hide(),
            WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let mut s = STATE.get();
                if !s.open {
                    return 0;
                }
                let id = hit(
                    s,
                    POINT {
                        x: l as i16 as i32,
                        y: (l >> 16) as i16 as i32,
                    },
                );
                if msg == WM_LBUTTONDOWN {
                    s.pressed = id;
                    if id == SEEK {
                        s.entered = true;
                        s.left_at = None;
                        s.hovered = SEEK;
                        SetCapture(h);
                        scrub(s, l as i16 as i32, false);
                        return 0;
                    }
                } else {
                    let clicked = id != 0 && s.pressed == id;
                    s.pressed = 0;
                    if clicked && id == DISMISS {
                        hide();
                        return 0;
                    }
                    if clicked {
                        post(s.panel, Request::Action(id));
                    }
                }
                STATE.set(s);
                icons::present(s);
            }
            _ => return DefWindowProcW(h, msg, w, l),
        }
        0
    }
}

#[cfg(test)]
pub fn simulate_seek(app: &mut App, drag: bool) -> f64 {
    unsafe {
        let s = STATE.get();
        assert!(s.media.position.is_some());
        let fg = GetForegroundWindow();
        let x = width(s.bounds) / 2;
        let y = (TRACK_Y * height(s.bounds) as f32 / s.design_height() as f32).round() as i32;
        let point = |x: i32| x as isize | (y as isize) << 16;
        let hover = |x: i32, y: i32| {
            pointer(
                s.hwnd,
                POINT {
                    x: s.bounds.left + x,
                    y: s.bounds.top + y,
                },
                Instant::now(),
            )
        };
        hover(x, y);
        tip::verify(Some(12));
        hover(width(s.bounds) * 3 / 4, y);
        tip::verify(Some(19));
        assert_eq!(STATE.get().media.position, s.media.position);
        assert!(next().is_none());
        hover(x, height(s.bounds) / 2);
        tip::verify(None);
        hover(x, y);
        assert_eq!(GetForegroundWindow(), fg);
        assert_eq!(
            WindowFromPoint(POINT {
                x: s.bounds.left + x,
                y: s.bounds.top + y
            }),
            s.hwnd
        );
        SendMessageW(s.hwnd, WM_LBUTTONDOWN, 1, point(x));
        assert!(!tracking());
        let target = if drag { width(s.bounds) * 3 / 4 } else { x };
        if drag {
            SendMessageW(s.hwnd, WM_MOUSEMOVE, 1, point(target));
            assert_eq!(STATE.get().preview, Some(s.fraction(target)));
            tip::verify(Some(19));
        }
        assert!(next().is_none());
        SendMessageW(s.hwnd, WM_LBUTTONUP, 0, point(target));
        assert!(tracking());
        assert_ne!(GetCapture(), s.hwnd);
        app.quick_actions();
        assert_eq!(GetForegroundWindow(), fg);
        let expected = s.fraction(target);
        assert!((STATE.get().media.position.unwrap() - expected).abs() < 0.001);
        expected
    }
}
#[cfg(test)]
pub fn simulate_click(app: &mut App, id: usize) {
    unsafe {
        let s = STATE.get();
        assert!(s.open && IsWindowVisible(s.hwnd) != 0);
        assert_ne!(
            GetWindowLongW(s.hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE,
            0
        );
        assert_eq!(
            SendMessageW(s.hwnd, WM_MOUSEACTIVATE, 0, 0),
            MA_NOACTIVATE as isize
        );
        let x = s.items().find(|(btn, _)| *btn == id).unwrap().1;
        let p = POINT {
            x: x * width(s.bounds) / s.design_width(),
            y: height(s.bounds) / 2,
        };
        let mut video = RECT::default();
        assert_ne!(GetWindowRect(s.video, &mut video), 0);
        assert!(s.bounds.top > video.bottom);
        let l = p.x as isize | (p.y as isize) << 16;
        let mut screen = p;
        ClientToScreen(s.hwnd, &mut screen);
        assert_eq!(WindowFromPoint(screen), s.hwnd);
        pointer(s.hwnd, screen, Instant::now());
        let fg = GetForegroundWindow();
        SendMessageW(s.hwnd, WM_LBUTTONDOWN, 1, l);
        SendMessageW(s.hwnd, WM_LBUTTONUP, 0, l);
        app.quick_actions();
        assert_eq!(fg, GetForegroundWindow());
    }
}
#[cfg(test)]
pub fn simulate_leave() {
    let s = STATE.get();
    let now = Instant::now();
    let away = POINT {
        x: -100000,
        y: -100000,
    };
    pointer(s.hwnd, away, now);
    assert!(visible());
    pointer(s.hwnd, away, now + Duration::from_secs(1));
    assert!(!visible());
}

#[cfg(test)]
pub fn panel_point() -> POINT {
    let b = STATE.get().bounds;
    POINT {
        x: b.left + width(b) / 2,
        y: b.top + height(b) / 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seek_bounds() {
        for dpi in [96, 120, 144, 192] {
            for w in [240, 480, 1000] {
                let mut s = Popup {
                    game: true,
                    ..Default::default()
                };
                s.placement(rect(70, 50, w, 180), rect(0, 0, 1920, 1080), dpi);
                let p = POINT {
                    x: width(s.bounds) / 2,
                    y: ui::px(dpi, 11),
                };
                assert_eq!(hit(s, p), 0);
                s.media.position = Some(0.);
                assert_eq!(hit(s, p), SEEK);
                assert_eq!(s.fraction(-100), 0.);
                assert_eq!(s.fraction(width(s.bounds) + 20), 1.);
                assert!((s.fraction(p.x) - 0.5).abs() < 0.003);
                assert_ne!(
                    hit(
                        s,
                        POINT {
                            x: p.x,
                            y: ui::px(dpi, 25)
                        }
                    ),
                    SEEK
                );
            }
        }
    }
    #[test]
    fn monitor_edges() {
        let mut s = Popup {
            game: true,
            ..Default::default()
        };
        let work = rect(-1600, 0, 1600, 900);
        let y = s.placement(rect(-480, 630, 480, 270), work, 144);
        assert_eq!((s.bounds.right, s.bounds.bottom), (0, 900));
        assert!(y < 630 && y + 270 < s.bounds.top);
        let y = s.placement(rect(-1500, 100, 544, 240), work, 96);
        assert_eq!((y, s.bounds.left, s.bounds.top), (100, -1456, 345));
        s.placement(rect(-1600, 0, 160, 90), work, 96);
        assert_eq!(s.bounds.left, -1600);
        assert!(s.items().any(|(id, _)| id == MUTE));
    }
    #[test]
    fn controls() {
        for (game, w, muted) in [
            (true, 480, false),
            (true, 480, true),
            (true, 320, true),
            (false, 320, false),
        ] {
            let mut s = Popup {
                game,
                has_browser: true,
                media: Media {
                    show_cc: game,
                    can_caption: game,
                    captioned: game && !muted,
                    volume: 75,
                    muted,
                    paused: muted,
                    position: game.then_some(0.38),
                    range: (0., 3600.),
                    ..Default::default()
                },
                ..Default::default()
            };
            s.placement(rect(100, 50, w, 180), rect(0, 0, 1920, 1080), 96);
            for (id, x) in s.items() {
                assert_eq!(
                    hit(
                        s,
                        POINT {
                            x: x * width(s.bounds) / s.design_width(),
                            y: HEIGHT / 2
                        }
                    ),
                    id
                );
            }
            let image = icons::raster(s).unwrap();
            assert_eq!(image.data()[3], 0);
            assert_eq!(
                image.data()[4 * (width(s.bounds) as usize * 4 + 32) + 3],
                191
            );
            if std::env::var_os("GAMECINEMA_PREVIEW").is_some() {
                if game && w == 480 && !muted {
                    s.media.ad = true;
                    s.media.can_skip = true;
                    s.media.position = None;
                    std::fs::write(
                        "target/controls-true-ad.rgba",
                        icons::raster(s).unwrap().data(),
                    )
                    .unwrap();
                }
                std::fs::write(
                    format!("target/controls-{game}-{w}-{muted}.rgba"),
                    image.data(),
                )
                .unwrap();
            }
        }
    }
}
