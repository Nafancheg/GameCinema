use super::*;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

const INK: u32 = 0xf5f8ff;
const MINT: u32 = 0x70f3c8;
const RED: u32 = 0xff858b;
const DARK: u32 = 0x12201f;

// Draw at logical size, preserving per-pixel alpha on the background and glyphs.
struct Canvas {
    image: Pixmap,
    transform: Transform,
}
fn brush(rgb: u32, alpha: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, alpha);
    paint
}
impl Canvas {
    fn fill(&mut self, path: &Path, color: u32, a: u8) {
        self.image.fill_path(
            path,
            &brush(color, a),
            FillRule::Winding,
            self.transform,
            None,
        );
    }
    fn circle(&mut self, x: f32, y: f32, r: f32, color: u32, a: u8) {
        self.fill(&PathBuilder::from_circle(x, y, r).unwrap(), color, a);
    }
    fn stroke(&mut self, path: &Path, color: u32, thickness: f32) {
        let stroke = Stroke {
            width: thickness,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.image
            .stroke_path(path, &brush(color, 255), &stroke, self.transform, None);
    }
    fn line(&mut self, p: &[(f32, f32)], color: u32, w: f32) {
        let mut b = PathBuilder::new();
        b.move_to(p[0].0, p[0].1);
        for &(x, y) in &p[1..] {
            b.line_to(x, y);
        }
        self.stroke(&b.finish().unwrap(), color, w);
    }
    fn solid(&mut self, p: &[(f32, f32)], color: u32) {
        let mut b = PathBuilder::new();
        b.move_to(p[0].0, p[0].1);
        for &(x, y) in &p[1..] {
            b.line_to(x, y);
        }
        b.close();
        self.fill(&b.finish().unwrap(), color, 255);
    }
    fn speaker(&mut self, media: Media) {
        let mute = media.muted || media.volume == 0;
        let color = if mute { RED } else { INK };
        self.solid(
            &[
                (-10., -3.5),
                (-6., -3.5),
                (-1., -8.),
                (-1., 8.),
                (-6., 3.5),
                (-10., 3.5),
            ],
            color,
        );
        if mute {
            self.line(&[(3., -3.), (9., 3.)], color, 2.);
            self.line(&[(3., 3.), (9., -3.)], color, 2.);
        } else {
            for i in 0..if media.volume > 45 { 2 } else { 1 } {
                let x = 2.3 + 3.3 * i as f32;
                let y = 3.4 + 3.1 * i as f32;
                let mut b = PathBuilder::new();
                b.move_to(x, -y);
                b.quad_to(x + y, 0., x, y);
                self.stroke(&b.finish().unwrap(), INK, 1.8);
            }
        }
        self.line(&[(-10., 12.), (10., 12.)], 0x52616e, 2.);
        if media.volume > 0 {
            self.line(
                &[(-10., 12.), (-10. + media.volume as f32 * 0.2, 12.)],
                if mute { RED } else { MINT },
                2.,
            );
        }
    }
    fn glyph(&mut self, id: usize, s: Popup) {
        let hover = s.hovered == id;
        let color = if hover { MINT } else { INK };
        if id == SKIP_AD && s.media.can_skip {
            self.circle(
                0.,
                0.,
                16.,
                if s.pressed == id {
                    0xe0a12d
                } else if hover {
                    0xffe493
                } else {
                    0xffcd56
                },
                255,
            );
        } else if id == PAUSE {
            self.circle(
                0.,
                0.,
                16.,
                if s.pressed == id {
                    0x36bd99
                } else if hover {
                    0x9cffde
                } else {
                    MINT
                },
                255,
            );
        } else if s.pressed == id || hover {
            self.circle(0., 0., 16., 0xffffff, if s.pressed == id { 65 } else { 32 });
        }
        match id {
            PAUSE if s.media.paused => self.solid(&[(-4., -7.), (7., 0.), (-4., 7.)], DARK),
            PAUSE => {
                for x in [-3.4, 3.4] {
                    self.line(&[(x, -5.), (x, 5.)], DARK, 3.4)
                }
            }
            SKIP_AD => {
                let ink = if s.media.can_skip { DARK } else { 0x8593a6 };
                self.solid(&[(-7., -7.), (3., 0.), (-7., 7.)], ink);
                self.line(&[(6., -6.), (6., 6.)], ink, 2.4);
            }
            REWIND | FORWARD => {
                let d = if id == REWIND { -1.0 } else { 1.0 };
                for x in [-4., 4.] {
                    self.line(
                        &[(x - 3. * d, -6.), (x + 3. * d, 0.), (x - 3. * d, 6.)],
                        if s.media.ad {
                            0x637084
                        } else if s.failed {
                            RED
                        } else {
                            color
                        },
                        2.2,
                    );
                }
            }
            MUTE => self.speaker(s.media),
            CAPTIONS => {
                let ink = if !s.media.can_caption {
                    0x758396
                } else if s.media.captioned {
                    MINT
                } else {
                    color
                };
                for x in [-5., 5.] {
                    let mut b = PathBuilder::new();
                    b.move_to(x + 3., -4.);
                    b.cubic_to(x - 5.8, -10., x - 5.8, 10., x + 3., 4.);
                    self.stroke(&b.finish().unwrap(), ink, 2.2);
                }
                if s.media.captioned {
                    self.line(&[(-8., 10.), (8., 10.)], MINT, 2.2);
                }
            }
            UP | DOWN => {
                self.line(&[(-6., 0.), (6., 0.)], color, 2.);
                if id == UP {
                    self.line(&[(0., -6.), (0., 6.)], color, 2.);
                }
            }
            SMALL | LARGE => {
                for d in [-1., 1.] {
                    let t = if id == LARGE { 7.5 * d } else { 2. * d };
                    let a = if id == LARGE { 2. * d } else { 7.5 * d };
                    self.line(&[(t, -a), (t, -t), (a, -t)], color, 1.9);
                    self.line(&[(7. * d, -7. * d), (2. * d, -2. * d)], color, 1.9);
                }
            }
            ALPHA => {
                let mut b = PathBuilder::new();
                b.move_to(0., -8.);
                b.cubic_to(-10.7, -8., -10.7, 8., 0., 8.);
                b.close();
                self.fill(
                    &b.finish().unwrap(),
                    color,
                    (s.prefs.alpha as u16 * 255 / 100) as u8,
                );
                self.stroke(&PathBuilder::from_circle(0., 0., 8.).unwrap(), color, 1.8);
            }
            STOP => {
                self.line(
                    &[(8., 1.), (8., 7.), (-8., 7.), (-8., -6.), (-2., -6.)],
                    color,
                    1.8,
                );
                self.line(&[(0., 1.), (8., -7.)], color, 1.9);
                self.line(&[(2., -7.), (8., -7.), (8., -1.)], color, 1.9);
            }
            DISMISS => {
                self.line(&[(-5., -5.), (5., 5.)], color, 1.9);
                self.line(&[(-5., 5.), (5., -5.)], color, 1.9);
            }
            _ => (),
        }
    }
}

pub(super) fn raster(s: Popup) -> Option<Pixmap> {
    let w = width(s.bounds);
    let h = height(s.bounds);
    let base = Transform::from_scale(
        w as f32 / s.design_width() as f32,
        h as f32 / s.design_height() as f32,
    );
    let mut canvas = Canvas {
        image: Pixmap::new(w as u32, h as u32)?,
        transform: base,
    };
    let (a, b) = (s.design_width() as f32, s.design_height() as f32);
    let r = 15.;
    let mut path = PathBuilder::new();
    path.move_to(r, 0.5);
    path.line_to(a - r, 0.5);
    path.quad_to(a - 0.5, 0.5, a - 0.5, r);
    path.line_to(a - 0.5, b - r);
    path.quad_to(a - 0.5, b - 0.5, a - r, b - 0.5);
    path.line_to(r, b - 0.5);
    path.quad_to(0.5, b - 0.5, 0.5, b - r);
    path.line_to(0.5, r);
    path.quad_to(0.5, 0.5, r, 0.5);
    path.close();
    let path = path.finish()?;
    canvas.fill(&path, 0x10151e, 191);
    canvas
        .image
        .stroke_path(&path, &brush(0xcedbeb, 68), &Stroke::default(), base, None);
    if s.game {
        let left = TRACK_INSET as f32;
        let right = a - left;
        let hot = s.hovered == SEEK || s.preview.is_some();
        let thickness = if hot { 4. } else { 2.6 };
        let y = TRACK_Y;
        canvas.line(&[(left, y), (right, y)], 0x586579, thickness);
        if let Some(position) = s.preview.or(s.media.position) {
            let x = left + (right - left) * position as f32;
            if x > left {
                canvas.line(&[(left, y), (x, y)], MINT, thickness);
            }
            canvas.circle(
                x,
                y,
                if hot { 5. } else { 3.5 },
                if hot { INK } else { MINT },
                255,
            );
        }
    }
    let center = b - HEIGHT as f32 / 2.;
    let mut prev = 0;
    for (id, x) in s.items() {
        if prev > 0 && x - prev > 40 {
            canvas.transform = base;
            let x = (x + prev) as f32 / 2.;
            canvas.line(&[(x, center - 9.), (x, center + 9.)], 0x505664, 1.);
        }
        prev = x;
        let scale = base.sx.min(base.sy);
        canvas.transform =
            Transform::from_row(scale, 0., 0., scale, x as f32 * base.sx, center * base.sy);
        canvas.glyph(id, s);
    }
    Some(canvas.image)
}

// UpdateLayeredWindow expects a premultiplied BGRA DIB, top row first.
pub(super) fn present(s: Popup) -> bool {
    let Some(mut image) = raster(s) else {
        return false;
    };
    let (w, h) = (width(s.bounds), height(s.bounds));
    for pixel in image.data_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = null_mut();
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return false;
        }
        let mut ok = false;
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
        if !bmp.is_null() {
            std::ptr::copy_nonoverlapping(
                image.data().as_ptr(),
                data.cast::<u8>(),
                image.data().len(),
            );
            let old = SelectObject(dc, bmp);
            let dst = POINT {
                x: s.bounds.left,
                y: s.bounds.top,
            };
            let size = SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            ok = UpdateLayeredWindow(
                s.hwnd,
                null_mut(),
                &dst,
                &size,
                dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) != 0;
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        ok
    }
}
