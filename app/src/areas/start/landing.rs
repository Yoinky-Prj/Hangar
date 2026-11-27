//! The landing page's background (start.css `.landing`): the two radial glows and the hero's
//! floor grid (`.landing-hero::before`). Slint has no elliptical gradients or CSS masks, so
//! they are drawn here. The glows come out opaque, composited over the app background: the
//! software renderer's blending rounds down, which would leave contour lines in them.

use slint::{Color, ComponentHandle, Image, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer};

use crate::ui::{AppWindow, PickerApi, Rect};

/// One `radial-gradient(<rx> <ry> at <px> <py>, color, transparent 68%)` over `bg`, for the
/// part of a w x h window (physical px) it tints: the image and its rectangle (physical px).
fn glow(w: f32, h: f32, at: (f32, f32), radii: (f32, f32), bg: Color, color: Color, alpha: f32) -> (Image, (u32, u32, u32, u32)) {
    let (cx, cy) = (w * at.0, h * at.1);
    let (rx, ry) = (radii.0 * 0.68, radii.1 * 0.68);
    let x0 = (cx - rx).floor().clamp(0.0, w) as u32;
    let y0 = (cy - ry).floor().clamp(0.0, h) as u32;
    let x1 = (cx + rx).ceil().clamp(0.0, w) as u32;
    let y1 = (cy + ry).ceil().clamp(0.0, h) as u32;
    let (iw, ih) = ((x1 - x0).max(1), (y1 - y0).max(1));
    let mut buf = SharedPixelBuffer::<Rgb8Pixel>::new(iw, ih);
    let px = buf.make_mut_slice();
    let mix = |b: u8, c: u8, a: f32| (b as f32 + (c as f32 - b as f32) * a).round().clamp(0.0, 255.0) as u8;
    for y in 0..ih {
        let dy = (y0 as f32 + y as f32 + 0.5 - cy) / ry;
        for x in 0..iw {
            let dx = (x0 as f32 + x as f32 + 0.5 - cx) / rx;
            let a = alpha * (1.0 - (dx * dx + dy * dy).sqrt()).max(0.0);
            px[(y * iw + x) as usize] = Rgb8Pixel { r: mix(bg.red(), color.red(), a), g: mix(bg.green(), color.green(), a), b: mix(bg.blue(), color.blue(), a) };
        }
    }
    (Image::from_rgb8(buf), (x0, y0, iw, ih))
}

/// How much of the pixel [p, p + 1) (physical) a 1 px line at logical [32k, 32k + 1) covers,
/// at scale `s`.
fn line_cover(p: u32, s: f32) -> f32 {
    let (a, b) = (p as f32 / s, (p + 1) as f32 / s);
    let k = (a / 32.0).floor();
    let mut cover = 0.0;
    for kk in [k, k + 1.0] {
        let (l0, l1) = (kk * 32.0, kk * 32.0 + 1.0);
        cover += (b.min(l1) - a.max(l0)).max(0.0);
    }
    (cover * s).clamp(0.0, 1.0)
}

/// The floor grid, w x h logical px: `linear-gradient(grid 1px, transparent 1px)` and its
/// 90° twin every 32 px, under `mask-image: radial-gradient(closest-side, #000 35%,
/// transparent)`. One line is alpha 0.5 and a crossing ~0.98 (two layers of the grid colour),
/// so Slint tints it with twice the grid colour's alpha.
pub fn grid(w: f32, h: f32, scale: f32) -> Image {
    let (pw, ph) = ((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32);
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(pw, ph);
    let px = buf.make_mut_slice();
    let cols: Vec<f32> = (0..pw).map(|x| line_cover(x, scale)).collect();
    let rows: Vec<f32> = (0..ph).map(|y| line_cover(y, scale)).collect();
    let (cx, cy) = (pw as f32 / 2.0, ph as f32 / 2.0);
    for y in 0..ph {
        let dy = (y as f32 + 0.5 - cy) / cy;
        for x in 0..pw {
            let (cv, rv) = (cols[x as usize], rows[y as usize]);
            if cv == 0.0 && rv == 0.0 {
                continue;
            }
            let dx = (x as f32 + 0.5 - cx) / cx;
            let d = (dx * dx + dy * dy).sqrt();
            let mask = ((1.0 - d) / 0.65).clamp(0.0, 1.0);
            if mask == 0.0 {
                continue;
            }
            // two layers of alpha g each: 1 - (1 - g cv)(1 - g rv), in units of 2g (g ~ 0.04)
            let g = 0.04f32;
            let both = 1.0 - (1.0 - g * cv) * (1.0 - g * rv);
            let a = ((both / (2.0 * g)) * mask * 255.0).round().clamp(0.0, 255.0) as u8;
            px[(y * pw + x) as usize] = Rgba8Pixel { r: a, g: a, b: a, a };
        }
    }
    Image::from_rgba8_premultiplied(buf)
}

pub fn install(app: &AppWindow) {
    let api = app.global::<PickerApi>();
    let weak = app.as_weak();
    api.on_glows(move |w, h, bg, blue, blue_a, teal, teal_a| {
        let Some(app) = weak.upgrade() else { return };
        let s = app.window().scale_factor();
        let (pw, ph) = ((w * s).round(), (h * s).round());
        let rect = |r: (u32, u32, u32, u32)| Rect { x: r.0 as f32 / s, y: r.1 as f32 / s, width: r.2 as f32 / s, height: r.3 as f32 / s };
        let api = app.global::<PickerApi>();
        let (img, r) = glow(pw, ph, (0.08, -0.05), (760.0 * s, 460.0 * s), bg, blue, blue_a);
        api.set_glow_a(img);
        api.set_glow_a_rect(rect(r));
        let (img, r) = glow(pw, ph, (0.96, 1.08), (640.0 * s, 420.0 * s), bg, teal, teal_a);
        api.set_glow_b(img);
        api.set_glow_b_rect(rect(r));
    });
    let weak = app.as_weak();
    api.on_grid_size(move |w, h| {
        let Some(app) = weak.upgrade() else { return };
        let scale = app.window().scale_factor();
        app.global::<PickerApi>().set_grid(grid(w, h, scale));
    });
}
