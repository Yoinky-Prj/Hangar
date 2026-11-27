// Hangar patch (see HANGAR-PATCH.md): text gamma and contrast for glyph coverage.
//
// Slint blends glyph coverage linearly, the same for dark text on a light background as for
// light text on a dark one. Chrome on Windows (WebView2, Hangar's previous UI) runs glyph
// coverage through Skia's "mask gamma" pre-blend first: a table picked by the text colour's
// luminance that boosts light-on-dark text noticeably and dark-on-light text a little. Without
// it, text in a dark theme looks about a weight lighter than in the browser. This is Skia's
// `build_gamma_table` (src/core/SkMaskGamma.cpp), with 8 luminance levels as Skia uses.

#[cfg(feature = "std")]
mod imp {
    use i_slint_core::Color;
    use std::sync::OnceLock;

    /// Fitted against Chrome on Windows 11 (Segoe UI Variable and Cascadia Mono, 12-15 px,
    /// weights 400-700, dark on light and light on dark): see HANGAR-PATCH.md. DirectWrite's own
    /// defaults for grayscale text are in the same place (gamma 1.8-2.2, enhanced contrast 1).
    /// Skia requires contrast <= 1 (above it the table passes full coverage).
    const GAMMA: f32 = 2.0;
    const CONTRAST: f32 = 1.0;
    const LEVELS: usize = 8;

    fn apply_contrast(srca: f32, contrast: f32) -> f32 {
        srca + ((1.0 - srca) * contrast * srca)
    }

    /// The coverage table for text of luminance `src` (0..1, gamma-encoded).
    fn build(src: f32, gamma: f32, contrast: f32) -> [u8; 256] {
        let to_luma = |x: f32| x.powf(gamma);
        let from_luma = |x: f32| x.powf(1.0 / gamma);
        let lin_src = to_luma(src);
        // Skia guesses the background as the perceptual inverse of the text.
        let dst = 1.0 - src;
        let lin_dst = to_luma(dst);
        // Contrast tapers off to 0 as the text becomes white.
        let adjusted_contrast = contrast * lin_dst;
        let mut table = [0u8; 256];
        for (i, out) in table.iter_mut().enumerate() {
            let raw = i as f32 / 255.0;
            let srca = apply_contrast(raw, adjusted_contrast);
            let value = if (src - dst).abs() < 1.0 / 256.0 {
                srca
            } else {
                let lin_out = lin_src * srca + (1.0 - srca) * lin_dst;
                // Undo what the linear blend will do.
                (from_luma(lin_out) - dst) / (src - dst)
            };
            *out = (255.0 * value).round().clamp(0.0, 255.0) as u8;
        }
        table
    }

    fn tables() -> &'static [[u8; 256]; LEVELS] {
        static TABLES: OnceLock<[[u8; 256]; LEVELS]> = OnceLock::new();
        TABLES.get_or_init(|| {
            core::array::from_fn(|k| build(k as f32 / (LEVELS - 1) as f32, GAMMA, CONTRAST))
        })
    }

    /// The pre-blend table for glyphs drawn in `color`.
    /// The pre-blend table for glyphs drawn in `color`. Called for every glyph row, so the
    /// last colour's level is kept (text runs share a colour).
    pub fn table(color: Color) -> &'static [u8; 256] {
        std::thread_local! {
            static LAST: std::cell::Cell<(u32, usize)> = const { std::cell::Cell::new((0, 0)) };
        }
        let key = color.as_argb_encoded() | 0x0100_0000; // never 0, the empty cache
        let (k, cached) = LAST.with(|l| l.get());
        let level = if k == key {
            cached
        } else {
            let lin = |c: u8| (c as f32 / 255.0).powf(GAMMA);
            // Skia's luminance: Rec. 709 weights in linear light, encoded again.
            let luma = 0.2126 * lin(color.red()) + 0.7152 * lin(color.green()) + 0.0722 * lin(color.blue());
            let lum = luma.powf(1.0 / GAMMA).clamp(0.0, 1.0);
            let level = (((lum * 255.0).round() as usize) >> 5).min(LEVELS - 1); // Skia's 3 luminance bits
            LAST.with(|l| l.set((key, level)));
            level
        };
        &tables()[level]
    }
}

#[cfg(feature = "std")]
pub use imp::table;

#[cfg(not(feature = "std"))]
pub fn table(_color: i_slint_core::Color) -> &'static [u8; 256] {
    static IDENTITY: [u8; 256] = {
        let mut t = [0u8; 256];
        let mut i = 0;
        while i < 256 {
            t[i] = i as u8;
            i += 1;
        }
        t
    };
    &IDENTITY
}
