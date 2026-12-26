use std::path::PathBuf;
use windows_sys::Win32::Foundation::{POINT, RECT, SIZE};

pub fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
pub fn width(r: RECT) -> i32 {
    r.right - r.left
}
pub fn height(r: RECT) -> i32 {
    r.bottom - r.top
}
pub fn area(a: POINT, b: POINT) -> RECT {
    RECT {
        left: a.x.min(b.x),
        top: a.y.min(b.y),
        right: a.x.max(b.x),
        bottom: a.y.max(b.y),
    }
}

// DWM can report different dimensions from the desktop coordinates (DPI, borders).
pub fn crop(sel: RECT, frame: RECT, size: SIZE) -> Option<RECT> {
    let (w, h) = (width(frame), height(frame));
    if w < 1 || h < 1 || size.cx < 1 || size.cy < 1 {
        return None;
    }
    let scale = |v: i32, from: i32, to: i32| {
        ((i64::from(v.clamp(0, from)) * i64::from(to) + i64::from(from / 2)) / i64::from(from))
            as i32
    };
    let x = |p| scale(p - frame.left, w, size.cx);
    let y = |p| scale(p - frame.top, h, size.cy);
    let r = RECT {
        left: x(sel.left),
        top: y(sel.top),
        right: x(sel.right),
        bottom: y(sel.bottom),
    };
    (width(r) >= 24 && height(r) >= 16).then_some(r)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub origin: Option<(i32, i32)>,
    pub width: i32,
    pub alpha: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            origin: None,
            width: 480,
            alpha: 100,
        }
    }
}
impl Settings {
    fn path(folder: &str) -> Option<PathBuf> {
        Some(
            PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
                .join(folder)
                .join("view.txt"),
        )
    }
    fn parse(s: &str) -> Option<Self> {
        let mut v = s.split_whitespace();
        let mut next = || v.next()?.parse::<i32>().ok();
        let (x, y, w, a) = (next()?, next()?, next()?, next()?);
        if x.unsigned_abs() > 100_000
            || y.unsigned_abs() > 100_000
            || !(160..=16384).contains(&w)
            || !(30..=100).contains(&a)
        {
            return None;
        }
        Some(Self {
            origin: Some((x, y)),
            width: w,
            alpha: a as u8,
        })
    }
    pub fn load() -> Self {
        ["GameCinema", "GameCinima"]
            .into_iter()
            .filter_map(Self::path)
            .find_map(|p| Self::parse(&std::fs::read_to_string(p).ok()?))
            .unwrap_or_default()
    }
    pub fn save(self) {
        if let (Some((x, y)), Some(path)) = (self.origin, Self::path("GameCinema")) {
            let _ = std::fs::create_dir_all(path.parent().unwrap());
            let _ = std::fs::write(path, format!("{x} {y} {} {}\n", self.width, self.alpha));
        }
    }
    pub fn fit(self, src: RECT, work: RECT, center: Option<POINT>) -> RECT {
        let (sw, sh) = (width(src) as f64, height(src) as f64);
        let max_w = width(work).max(1);
        let max_h = height(work).max(1);
        let w = self
            .width
            .min(max_w)
            .min((max_h as f64 * sw / sh).floor() as i32)
            .max(1);
        let h = ((w as f64 * sh / sw).round() as i32).clamp(1, max_h);
        let (x, y) = center
            .map(|p| (p.x - w / 2, p.y - h / 2))
            .or(self.origin)
            .unwrap_or((work.left + 24, work.top + 24));
        rect(
            x.clamp(work.left, work.right - w),
            y.clamp(work.top, work.bottom - h),
            w,
            h,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_backwards() {
        let r = area(POINT { x: 90, y: 100 }, POINT { x: -50, y: 45 });
        assert_eq!((r.left, r.top, width(r), height(r)), (-50, 45, 140, 55));
    }
    #[test]
    fn scaled_crop() {
        let r = crop(
            rect(-1100, 150, 500, 500),
            rect(-1000, 100, 800, 400),
            SIZE { cx: 1200, cy: 600 },
        )
        .unwrap();
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 75, 600, 600));
    }
    #[test]
    fn no_overlap() {
        assert!(
            crop(
                rect(0, 0, 20, 20),
                rect(500, 500, 1000, 900),
                SIZE { cx: 1000, cy: 900 }
            )
            .is_none()
        )
    }
    #[test]
    fn negative_monitor() {
        let r = Settings::default().fit(
            rect(0, 0, 1920, 1080),
            rect(-1920, 0, 1920, 1040),
            Some(POINT { x: -1, y: 1040 }),
        );
        assert_eq!((r.left, r.top, width(r), height(r)), (-480, 770, 480, 270));
    }
    #[test]
    fn vertical() {
        let r = Settings::default().fit(rect(0, 0, 100, 400), rect(0, 0, 1200, 800), None);
        assert_eq!((width(r), height(r), r.top), (200, 800, 0));
    }
    #[test]
    fn persisted() {
        assert_eq!(
            Settings::parse("-900 150 560 75").unwrap().origin,
            Some((-900, 150))
        );
        assert!(Settings::parse("9999999 0 7 0").is_none());
    }
}
