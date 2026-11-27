//! The two images React shows with <img>: VS Code's own logo (Launchers.tsx useAppIcons:
//! `app_icons`, a PNG data URL, read once) and the GitHub avatar (Sidebar's account button).
//!
//! Chromium scales images down with a smooth filter; Slint's software renderer samples, which
//! aliases a 150 px logo drawn at 20 px. Both are scaled down here (area average) to the size
//! they're drawn at, and the avatar is cut into its circle with an anti-aliased edge.
//! App.icons and App.account.avatar get the images too, for the other areas.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

use super::Ws;
use crate::shell::Ctx;
use crate::ui::{App, AppIcons, WorkspaceApi};

/// "data:image/png;base64,..." -> the bytes.
fn data_url_bytes(url: &str) -> Option<Vec<u8>> {
    let b64 = url.split_once(";base64,")?.1;
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(b64.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in b64.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        acc = (acc << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Area-average scale to `n` x `n` (premultiplied while averaging); `circle` masks it round.
fn shrink(img: &Image, n: u32, circle: bool) -> Option<Image> {
    let src = img.to_rgba8()?;
    let (w, h) = (src.width(), src.height());
    if w == 0 || h == 0 || n == 0 {
        return None;
    }
    let px = src.as_slice();
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(n, n);
    let dst = out.make_mut_slice();
    let (sx, sy) = (w as f32 / n as f32, h as f32 / n as f32);
    for oy in 0..n {
        for ox in 0..n {
            let (x0, x1) = (ox as f32 * sx, (ox + 1) as f32 * sx);
            let (y0, y1) = (oy as f32 * sy, (oy + 1) as f32 * sy);
            let mut acc = [0f32; 4];
            let mut area = 0f32;
            let mut y = y0.floor() as u32;
            while (y as f32) < y1 && y < h {
                let wy = ((y + 1) as f32).min(y1) - (y as f32).max(y0);
                let mut x = x0.floor() as u32;
                while (x as f32) < x1 && x < w {
                    let wx = ((x + 1) as f32).min(x1) - (x as f32).max(x0);
                    let p = px[(y * w + x) as usize];
                    let a = p.a as f32 / 255.0;
                    let k = wx * wy;
                    acc[0] += p.r as f32 * a * k;
                    acc[1] += p.g as f32 * a * k;
                    acc[2] += p.b as f32 * a * k;
                    acc[3] += a * k;
                    area += k;
                    x += 1;
                }
                y += 1;
            }
            let mut alpha = if area > 0.0 { acc[3] / area } else { 0.0 };
            if circle {
                let c = n as f32 / 2.0;
                let d = ((ox as f32 + 0.5 - c).powi(2) + (oy as f32 + 0.5 - c).powi(2)).sqrt();
                alpha *= (c - d + 0.5).clamp(0.0, 1.0);
            }
            let un = |v: f32| if acc[3] > 0.0 { (v / acc[3]).round().clamp(0.0, 255.0) as u8 } else { 0 };
            dst[(oy * n + ox) as usize] = Rgba8Pixel { r: un(acc[0]), g: un(acc[1]), b: un(acc[2]), a: (alpha * 255.0).round() as u8 };
        }
    }
    Some(Image::from_rgba8(out))
}

fn scale_factor(ctx: &Ctx) -> f32 {
    ctx.app().map(|a| a.window().scale_factor()).unwrap_or(1.0)
}

/// `s=` for avatars.githubusercontent.com: twice Settings' 46 px avatar.
fn sized(url: &str, px: u32) -> String {
    if !url.contains("githubusercontent.com") {
        return url.to_string();
    }
    format!("{url}{}s={px}", if url.contains('?') { "&" } else { "?" })
}

pub fn install(ctx: &Rc<Ctx>, ws: &Rc<Ws>) {
    let Some(app) = ctx.app() else { return };

    // useAppIcons(): VS Code's logo, drawn at 20 px (the launcher) and 15 px (the menu).
    let c = Rc::downgrade(ctx);
    ctx.bridge.blocking(
        |h| h.app_icons().vscode.and_then(|u| data_url_bytes(&u)),
        move |bytes| {
            let (Some(ctx), Some(bytes)) = (c.upgrade(), bytes) else { return };
            let Some(app) = ctx.app() else { return };
            let Ok(img) = Image::load_from_data(&bytes, None) else { return };
            let n = (20.0 * scale_factor(&ctx)).round() as u32;
            let img = shrink(&img, n, false).unwrap_or(img);
            app.global::<App>().set_icons(AppIcons { has_vscode: true, vscode: img });
        },
    );

    // The GitHub avatar, fetched once per URL.
    let cache: Rc<RefCell<HashMap<String, (Image, Image)>>> = Rc::default();
    let w = Rc::downgrade(ws);
    app.global::<WorkspaceApi>().on_load_avatar(move |url| {
        let Some(ws) = w.upgrade() else { return };
        let Some(ctx) = ws.ctx() else { return };
        let url = url.to_string();
        let apply = {
            let c = Rc::downgrade(&ctx);
            move |url: &str, full: &Image, small: &Image| {
                let Some(app) = c.upgrade().and_then(|c| c.app()) else { return };
                let api = app.global::<WorkspaceApi>();
                api.set_avatar(small.clone());
                api.set_avatar_for(url.into());
                let g = app.global::<App>();
                let mut a = g.get_account();
                if a.avatar_url == url && a.avatar.size().width == 0 {
                    a.avatar = full.clone();
                    g.set_account(a);
                }
            }
        };
        if let Some((full, small)) = cache.borrow().get(&url) {
            apply(&url, full, small);
            return;
        }
        let sf = scale_factor(&ctx);
        let fetch = sized(&url, (46.0 * sf * 2.0).ceil() as u32);
        let cache = cache.clone();
        let c = Rc::downgrade(&ctx);
        ctx.bridge.run(
            move |_h| async move {
                let r = hangar_core::github::client().get(&fetch).send().await.map_err(|e| e.to_string())?;
                let r = r.error_for_status().map_err(|e| e.to_string())?;
                r.bytes().await.map(|b| b.to_vec()).map_err(|e| e.to_string())
            },
            move |res: Result<Vec<u8>, String>| {
                let Some(ctx) = c.upgrade() else { return };
                let Ok(bytes) = res else { return };
                let Ok(full) = Image::load_from_data(&bytes, None) else { return };
                let n = (20.0 * scale_factor(&ctx)).round() as u32;
                let Some(small) = shrink(&full, n, true) else { return };
                cache.borrow_mut().insert(url.clone(), (full.clone(), small.clone()));
                apply(&url, &full, &small);
            },
        );
    });
}
