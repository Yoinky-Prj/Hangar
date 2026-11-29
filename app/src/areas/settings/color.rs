//! `<input type="color">`'s popover: the model of Chromium's colour picker (what WebView2 shows;
//! third_party/blink/renderer/core/html/forms/resources/color_picker.js), ported.
//! ui/areas/settings/color-picker.slint draws it from `SettingsApi.picker` in the app's own
//! look (by choice: WebView2's native popover looked out of place).
//!
//! - Colours keep Chromium's integer RGB / HSL and its rounding (`Color`): a colour made from
//!   HSL keeps those numbers, one made from RGB or hex derives them (rgbToHSL).
//! - The colour well and the hue slider are canvases in Chromium, and a pick reads the canvas
//!   pixel back (as HSL, the well's hue replaced by the slider's). `well_sl` and `hue_pixel`
//!   compute those pixels (the gradients at pixel centres, 8 bits a channel), so picks, ring
//!   positions and the values they give match Chromium's.
//! - The value goes to the owner on every change (`setValue`, React's onChange): the swatch
//!   follows `picker.hex` while `picker.key` is its key.
//! - The eyedropper (`dropper`): a screenshot of the whole desktop and an invisible top-most
//!   window over it; a click takes the screenshot's pixel under the pointer, a right click or
//!   Esc cancels.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use slint::{ComponentHandle, SharedString};

use crate::shell::layers::{self, Exit};
use crate::ui::{AppWindow, ColorPickerView, Overlay, Rect, SettingsApi};

/// The well canvas (offsetWidth x offsetHeight of Chromium's 232 x 137.625 well) and the hue
/// slider's width (148 px in the Slint popover; Chromium's canvas is 130).
const WELL_W: i32 = 232;
const WELL_H: i32 = 138;
const HUE_W: i32 = 148;

/// JavaScript's Math.round (halves go up).
fn js_round(v: f64) -> f64 {
    let f = v.floor();
    if v - f >= 0.5 { f + 1.0 } else { f }
}

/// JavaScript's Number(text) for the strings the fields can hold (NaN as None).
fn js_number(text: &str) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() {
        return Some(0.0);
    }
    if t.chars().any(|c| c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E')) {
        return None;
    }
    t.parse::<f64>().ok()
}

/// Chromium's Color: RGB 0..255 and HSL (h 0..359, s / l 0..100), equal when the hex is.
#[derive(Clone, Copy, Debug)]
struct Color {
    rgb: [i32; 3],
    hsl: [i32; 3],
}

impl Color {
    fn from_rgb(rgb: [i32; 3]) -> Self {
        Self { rgb, hsl: rgb_to_hsl(rgb) }
    }
    fn from_hsl(hsl: [i32; 3]) -> Self {
        Self { rgb: hsl_to_rgb(hsl), hsl }
    }
    fn from_hex(hex: &str) -> Self {
        let c = crate::convert::hex_color(hex);
        Self::from_rgb([c.red() as i32, c.green() as i32, c.blue() as i32])
    }
    /// hexValue: "rrggbb"
    fn hex(&self) -> String {
        format!("{:02x}{:02x}{:02x}", self.rgb[0], self.rgb[1], self.rgb[2])
    }
    fn same(&self, o: &Color) -> bool {
        self.rgb == o.rgb
    }
    fn slint(&self) -> slint::Color {
        slint::Color::from_rgb_u8(self.rgb[0] as u8, self.rgb[1] as u8, self.rgb[2] as u8)
    }
}

/// Color.rgbToHSL
fn rgb_to_hsl(rgb: [i32; 3]) -> [i32; 3] {
    let (r, g, b) = (rgb[0] as f64 / 255.0, rgb[1] as f64 / 255.0, rgb[2] as f64 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let (mut h, mut s) = (0.0, 0.0);
    let l = (max + min) / 2.0;
    if max != min {
        let diff = max - min;
        h = if max == r {
            (g - b) / diff
        } else if max == g {
            (b - r) / diff + 2.0
        } else {
            (r - g) / diff + 4.0
        };
        h = js_round(h * 60.0);
        if h < 0.0 {
            h += 360.0;
        }
        s = js_round(diff / (1.0 - (2.0 * l - 1.0).abs()) * 100.0);
    }
    [h as i32, s as i32, js_round(l * 100.0) as i32]
}

/// Color.hslToRGB
fn hsl_to_rgb(hsl: [i32; 3]) -> [i32; 3] {
    let (h, s, l) = (hsl[0] as f64 / 60.0, hsl[1] as f64 / 100.0, hsl[2] as f64 / 100.0);
    let (mut r, mut g, mut b) = (l, l, l);
    let mut m = 0.0;
    if s != 0.0 {
        let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = chroma * (1.0 - (h % 2.0 - 1.0).abs());
        m = l - chroma / 2.0;
        (r, g, b) = if (0.0..=1.0).contains(&h) {
            (chroma, x, 0.0)
        } else if 1.0 < h && h <= 2.0 {
            (x, chroma, 0.0)
        } else if 2.0 < h && h <= 3.0 {
            (0.0, chroma, x)
        } else if 3.0 < h && h <= 4.0 {
            (0.0, x, chroma)
        } else if 4.0 < h && h <= 5.0 {
            (x, 0.0, chroma)
        } else {
            (chroma, 0.0, x)
        };
    }
    [js_round((r + m) * 255.0) as i32, js_round((g + m) * 255.0) as i32, js_round((b + m) * 255.0) as i32]
}

/// A canvas gradient's alpha with stops 1 at 0.01 and 0 at 0.99 (padded beyond them).
fn ramp(t: f64) -> f64 {
    if t <= 0.01 {
        1.0
    } else if t >= 0.99 {
        0.0
    } else {
        1.0 - (t - 0.01) / 0.98
    }
}

/// The well canvas's saturation and lightness at each pixel (row-major): any hue at full
/// saturation (one channel 255, one 0), white from the left, black from the bottom. Only the
/// largest and smallest channel matter, so the result doesn't depend on the hue.
fn well_sl() -> &'static [[i32; 2]] {
    static SL: OnceLock<Vec<[i32; 2]>> = OnceLock::new();
    SL.get_or_init(|| {
        let mut v = Vec::with_capacity((WELL_W * WELL_H) as usize);
        for y in 0..WELL_H {
            let black = ramp((WELL_H as f64 - (y as f64 + 0.5)) / WELL_H as f64);
            for x in 0..WELL_W {
                let white = ramp((x as f64 + 0.5) / WELL_W as f64);
                let lo = js_round(255.0 * white);
                let hi = js_round(255.0 * (1.0 - black));
                let lo = js_round(lo * (1.0 - black));
                let hsl = rgb_to_hsl([hi as i32, lo as i32, lo as i32]);
                v.push([hsl[1], hsl[2]]);
            }
        }
        v
    })
}

/// The hue canvas's pixel colour at x (its gradient, 8 bits a channel).
fn hue_pixel(x: i32) -> [i32; 3] {
    const STOPS: [(f64, [f64; 3]); 7] = [
        (0.01, [255.0, 0.0, 0.0]),
        (0.17, [255.0, 0.0, 255.0]),
        (0.33, [0.0, 0.0, 255.0]),
        (0.5, [0.0, 255.0, 255.0]),
        (0.67, [0.0, 255.0, 0.0]),
        (0.83, [255.0, 255.0, 0.0]),
        (0.99, [255.0, 0.0, 0.0]),
    ];
    let t = (x as f64 + 0.5) / HUE_W as f64;
    let mut c = STOPS[0].1;
    if t >= STOPS[6].0 {
        c = STOPS[6].1;
    } else if t > STOPS[0].0 {
        for w in STOPS.windows(2) {
            let ((t0, a), (t1, b)) = (w[0], w[1]);
            if t <= t1 {
                let f = (t - t0) / (t1 - t0);
                c = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f];
                break;
            }
        }
    }
    [js_round(c[0]) as i32, js_round(c[1]) as i32, js_round(c[2]) as i32]
}

/// The hue slider's colour at x: the canvas pixel read back as HSL.
fn hue_color_at(x: i32) -> Color {
    Color::from_hsl(rgb_to_hsl(hue_pixel(x)))
}

#[derive(Clone, Copy, PartialEq)]
enum Chan {
    Hex,
    R,
    G,
    B,
    H,
    S,
    L,
}

/// A ChannelValueContainer (an <input>): its value as typed and the last valid channel value.
struct Input {
    chan: Chan,
    value: String,
    num: i32,
    hex: String,
}

impl Input {
    fn new(chan: Chan) -> Self {
        Self { chan, value: String::new(), num: -1, hex: String::new() }
    }
    fn max_len(&self) -> usize {
        match self.chan {
            Chan::Hex => 7,
            Chan::S | Chan::L => 4,
            _ => 3,
        }
    }
    /// setValue(color)
    fn set(&mut self, c: &Color) {
        let n = match self.chan {
            Chan::Hex => {
                if self.hex != c.hex() {
                    self.hex = c.hex();
                    self.value = format!("#{}", self.hex);
                }
                return;
            }
            Chan::R => c.rgb[0],
            Chan::G => c.rgb[1],
            Chan::B => c.rgb[2],
            Chan::H => c.hsl[0],
            Chan::S => c.hsl[1],
            Chan::L => c.hsl[2],
        };
        if self.num != n {
            self.num = n;
            self.value = if matches!(self.chan, Chan::S | Chan::L) { format!("{n}%") } else { n.to_string() };
        }
    }
    /// onValueChange_: a valid value becomes the channel value.
    fn input(&mut self) {
        let mut v = self.value.clone();
        if v.is_empty() {
            return;
        }
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        match self.chan {
            Chan::Hex => {
                if let Some(rest) = v.strip_prefix('#') {
                    v = rest.to_lowercase();
                }
                if !v.is_empty() && v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                    let padded = format!("000000{v}");
                    self.hex = padded[padded.len() - 6..].to_string();
                }
            }
            Chan::R | Chan::G | Chan::B => {
                if digits(&v) && v.parse::<f64>().is_ok_and(|n| n <= 255.0) {
                    self.num = v.parse::<f64>().unwrap() as i32;
                }
            }
            Chan::H => {
                if digits(&v) && v.parse::<f64>().is_ok_and(|n| n < 360.0) {
                    self.num = v.parse::<f64>().unwrap() as i32;
                }
            }
            Chan::S | Chan::L => {
                if let Some(rest) = v.strip_suffix('%') {
                    v = rest.to_string();
                }
                if digits(&v) && v.parse::<f64>().is_ok_and(|n| n <= 100.0) {
                    self.num = v.parse::<f64>().unwrap() as i32;
                }
            }
        }
    }
    /// onBlur_: back to the channel value when the text says something else.
    fn blur(&mut self) {
        match self.chan {
            Chan::Hex => {
                let want = format!("#{}", self.hex);
                if self.value.to_lowercase() != want {
                    self.value = want;
                }
            }
            Chan::R | Chan::G | Chan::B | Chan::H => {
                if js_number(&self.value) != Some(self.num as f64) {
                    self.value = self.num.to_string();
                }
            }
            Chan::S | Chan::L => {
                let mut cut = self.value.clone();
                cut.pop();
                if js_number(&cut) != Some(self.num as f64) {
                    self.value = format!("{}%", self.num);
                }
            }
        }
    }
    /// What the field shows (text-transform: uppercase).
    fn shown(&self) -> String {
        self.value.to_uppercase()
    }
}

/// ColorFormat
const HEX: i32 = 0;
const RGB: i32 = 1;
const HSL: i32 = 2;

/// The open picker (ColorPicker and its parts), plus what outlives it.
struct Picker {
    open: bool,
    key: SharedString,
    anchor: Rect,
    /// colorWhenOpened_ and selectedColor
    opened: Color,
    selected: Color,
    /// ColorWell: its fill (and the palette's hue), selectedColor_, the ring
    well_fill: Color,
    well_hue: i32,
    well_sel: Color,
    well_pos: (i32, i32),
    well_ring: Color,
    /// HueSlider: color_, the ring
    hue: Color,
    hue_x: i32,
    hue_ring: Color,
    /// ColorViewer
    viewer: Color,
    /// ManualColorPicker: hex, r, g, b, h, s, l
    inputs: [Input; 7],
    format: i32,
    /// processingManualColorChange_
    processing: bool,
    eyedropping: bool,
    /// Overlay.popover-outside when it opened (a press that came before doesn't close it)
    outside_at_open: i32,
    seq: i32,
    refocus: i32,
}

impl Picker {
    fn new() -> Self {
        let black = Color::from_rgb([0, 0, 0]);
        Self {
            open: false,
            key: SharedString::new(),
            anchor: Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 },
            opened: black,
            selected: black,
            well_fill: black,
            well_hue: 0,
            well_sel: black,
            well_pos: (0, 0),
            well_ring: black,
            hue: black,
            hue_x: 0,
            hue_ring: black,
            viewer: black,
            inputs: [Chan::Hex, Chan::R, Chan::G, Chan::B, Chan::H, Chan::S, Chan::L].map(Input::new),
            format: RGB,
            processing: false,
            eyedropping: false,
            outside_at_open: 0,
            seq: 0,
            refocus: 0,
        }
    }

    /// The inputs of the shown format.
    fn shown(&self) -> std::ops::Range<usize> {
        match self.format {
            HEX => 0..1,
            HSL => 4..7,
            _ => 1..4,
        }
    }

    fn well_color_at(&self, (x, y): (i32, i32)) -> Color {
        let sl = well_sl()[(y * WELL_W + x) as usize];
        Color::from_hsl([self.well_hue, sl[0], sl[1]])
    }

    /// new ColorPicker(initialColor): the hue slider initialises first, then the well; the
    /// events they send meanwhile have no listeners yet.
    fn open(&mut self, key: SharedString, start: Color, anchor: Rect) {
        self.open = true;
        self.key = key;
        self.anchor = anchor;
        self.opened = start;
        self.selected = start;
        self.format = RGB;
        self.eyedropping = false;
        // HueSlider: the ring starts at the left, then moves to the colour's hue
        self.hue = Color::from_hsl([start.hsl[0], 100, 50]);
        self.hue_x = 0;
        self.hue_ring = hue_color_at(0);
        if start.hsl[0] != self.hue_ring.hsl[0] {
            let x = closest_hue(start.hsl[0]);
            if x != 0 {
                self.hue_x = x;
                self.hue_ring = hue_color_at(x);
                self.hue = self.hue_ring;
            }
        }
        // ColorWell: filled with the colour's hue, the ring starts top left and moves to the
        // closest pixel
        self.well_fill = Color::from_hsl([start.hsl[0], 100, 50]);
        self.well_hue = start.hsl[0];
        self.well_sel = start;
        self.well_pos = (0, 0);
        self.well_ring = self.well_color_at((0, 0));
        let p = self.closest_well(&start);
        if p != (0, 0) {
            self.well_pos = p;
            self.well_ring = self.well_color_at(p);
            self.well_sel = self.well_ring;
        }
        self.viewer = start;
        for i in self.inputs.iter_mut() {
            i.num = -1;
            i.hex.clear();
            i.value.clear();
            i.set(&start);
        }
    }

    /// ColorWell.moveColorSelectionRingTo_(color): the first pixel closest in HSL.
    fn closest_well(&self, c: &Color) -> (i32, i32) {
        let dist = |s: i32, l: i32| {
            let (dh, ds, dl) = ((self.well_hue - c.hsl[0]) as f64, (s - c.hsl[1]) as f64, (l - c.hsl[2]) as f64);
            (dh * dh + ds * ds + dl * dl).sqrt()
        };
        let sl = well_sl();
        let mut best = 0;
        let mut best_d = dist(sl[0][0], sl[0][1]);
        for (i, p) in sl.iter().enumerate().skip(1) {
            let d = dist(p[0], p[1]);
            if d < best_d {
                best = i;
                best_d = d;
            }
        }
        (best as i32 % WELL_W, best as i32 / WELL_W)
    }

    /// The well ring moved or its palette changed: its colour, a visual-color-change.
    fn well_ring_update(&mut self) {
        self.well_ring = self.well_color_at(self.well_pos);
        self.well_sel = self.well_ring;
        self.visual_change(self.well_ring);
    }

    fn well_set(&mut self, p: (i32, i32)) {
        if p != self.well_pos {
            self.well_pos = p;
            self.well_ring_update();
        }
    }

    /// ColorWell.fillColor = color
    fn well_fill(&mut self, c: Color) {
        if !self.well_fill.same(&c) {
            self.well_fill = c;
            self.well_hue = c.hsl[0];
            self.well_ring_update();
        }
    }

    /// The hue ring moved: its colour, hue-slider-update (the well takes the hue).
    fn hue_set_x(&mut self, x: i32) {
        if x != self.hue_x {
            self.hue_x = x;
            self.hue_ring = hue_color_at(x);
            self.hue = self.hue_ring;
            self.well_fill(self.hue);
        }
    }

    /// visual-color-change: the viewer, and (unless a manual change caused it) the value.
    fn visual_change(&mut self, c: Color) {
        self.viewer = c;
        if self.processing {
            return;
        }
        let c = Color::from_rgb(c.rgb); // withAlpha() rebuilds it from RGB
        if !self.selected.same(&c) {
            self.selected = c;
            self.set_inputs(&c);
            self.viewer = c;
        }
    }

    fn set_inputs(&mut self, c: &Color) {
        for i in self.inputs.iter_mut() {
            i.set(c);
        }
    }

    /// manual-color-change (typing, Esc's undo): the fields, then the value and the visual
    /// part (updateVisualColorPicker, which leaves the typed values alone).
    fn manual_change(&mut self, c: Color) {
        self.set_inputs(&c);
        if !self.selected.same(&c) {
            self.selected = c;
            self.update_visual(c);
        }
    }

    /// updateVisualColorPicker / VisualColorPicker.color = c
    fn update_visual(&mut self, c: Color) {
        self.processing = true;
        // HueSlider.color = c
        if self.hue.hsl[0] != c.hsl[0] {
            self.hue = Color::from_hsl([c.hsl[0], 100, 50]);
            if c.hsl[0] != self.hue_ring.hsl[0] {
                let x = closest_hue(c.hsl[0]);
                self.hue_set_x(x);
            }
        }
        // ColorWell.selectedColor = c
        if !self.well_sel.same(&c) {
            self.well_sel = c;
            let p = self.closest_well(&c);
            self.well_set(p);
        }
        self.viewer = c;
        self.processing = false;
    }

    /// The colour the container of input `i` describes (ColorValueContainer.color).
    fn container_color(&self, i: usize) -> Color {
        let n = |k: usize| self.inputs[k].num;
        match i {
            0 => Color::from_hex(&self.inputs[0].hex),
            1..=3 => Color::from_rgb([n(1), n(2), n(3)]),
            _ => Color::from_hsl([n(4), n(5), n(6)]),
        }
    }

    /// Typing in field `f` of the shown format: the text as typed (the field shows it upper-
    /// cased, so the typed case is recovered from the edit). Returns what the field shows.
    fn field(&mut self, f: usize, text: &str) -> String {
        let i = self.shown().start + f;
        if i >= self.inputs.len() || !self.shown().contains(&i) {
            return text.to_string();
        }
        let input = &mut self.inputs[i];
        if text.chars().count() > input.max_len() {
            return input.shown();
        }
        input.value = recover_case(&input.value, &input.shown(), text);
        input.input();
        let c = self.container_color(i);
        self.manual_change(c);
        self.inputs[i].shown()
    }

    fn field_blur(&mut self, f: usize) {
        let i = self.shown().start + f;
        if self.shown().contains(&i) {
            self.inputs[i].blur();
        }
    }

    /// ColorSelectionRing.move for the focused ring.
    fn arrow(&mut self, well: bool, dir: i32, fast: bool) {
        let step = if fast { 20 } else { 1 };
        if well {
            let (x, y) = self.well_pos;
            match dir {
                1 => self.well_set(((x - step).max(0), y)),
                2 => self.well_set(((x + step).min(WELL_W - 1), y)),
                3 => self.well_set((x, (y - step).max(0))),
                4 => self.well_set((x, (y + step).min(WELL_H - 1))),
                _ => {}
            }
        } else {
            match dir {
                1 => self.hue_set_x((self.hue_x - step).max(0)),
                2 => self.hue_set_x((self.hue_x + step).min(HUE_W - 1)),
                _ => {}
            }
        }
    }

    /// The eyedropper's colour (window.updateData): a colour made from RGB.
    fn eyedropped(&mut self, rgb: [u8; 3]) {
        let c = Color::from_rgb(rgb.map(|v| v as i32));
        self.selected = c;
        self.set_inputs(&c);
        self.update_visual(c);
    }

    fn view(&self) -> ColorPickerView {
        let shown = self.shown();
        let field = |k: usize| self.inputs.get(shown.start + k).filter(|_| shown.contains(&(shown.start + k))).map(|i| i.shown()).unwrap_or_default();
        ColorPickerView {
            open: self.open,
            key: self.key.clone(),
            anchor: self.anchor.clone(),
            hex: format!("#{}", self.selected.hex()).into(),
            selected: self.viewer.slint(),
            well_hue: Color::from_hsl([self.well_hue, 100, 50]).slint(),
            well_x: self.well_pos.0,
            well_y: self.well_pos.1,
            well_color: self.well_ring.slint(),
            hue_x: self.hue_x,
            hue_color: self.hue_ring.slint(),
            format: self.format,
            f0: field(0).into(),
            f1: field(1).into(),
            f2: field(2).into(),
            eyedropping: self.eyedropping,
            seq: self.seq,
            refocus: self.refocus,
        }
    }
}

/// HueSlider.moveColorSelectionRingTo_(color): the first pixel whose hue is closest.
fn closest_hue(h: i32) -> i32 {
    let mut best = 0;
    let mut best_d = (hue_color_at(0).hsl[0] - h).abs();
    for x in 1..HUE_W {
        let d = (hue_color_at(x).hsl[0] - h).abs();
        if d < best_d {
            best = x;
            best_d = d;
        }
    }
    best
}

/// The field shows `shown` (= `value` upper-cased) and now holds `text`: carry the unchanged
/// head and tail over from `value`, keep what was typed in between as typed.
fn recover_case(value: &str, shown: &str, text: &str) -> String {
    let (v, s, t): (Vec<char>, Vec<char>, Vec<char>) = (value.chars().collect(), shown.chars().collect(), text.chars().collect());
    if v.len() != s.len() {
        return text.to_string();
    }
    let head = s.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let tail = s.iter().rev().zip(t.iter().rev()).take_while(|(a, b)| a == b).count().min(s.len() - head).min(t.len() - head);
    let mut out: String = v[..head].iter().collect();
    out.extend(&t[head..t.len() - tail]);
    out.extend(&v[v.len() - tail..]);
    out
}

/// Wire SettingsApi.picker-*.
pub(super) fn install(app: &AppWindow) {
    let api = app.global::<SettingsApi>();
    let model = Rc::new(RefCell::new(Picker::new()));

    // Publish the model (bumps seq: the owner and the fields follow it).
    let push = {
        let weak = app.as_weak();
        let model = model.clone();
        Rc::new(move || {
            let Some(app) = weak.upgrade() else { return };
            let view = {
                let mut m = model.borrow_mut();
                m.seq += 1;
                m.view()
            };
            app.global::<SettingsApi>().set_picker(view);
        })
    };
    // Close it: the eyedropper stops, the overlay forgets it.
    let close = {
        let weak = app.as_weak();
        let (model, push) = (model.clone(), push.clone());
        Rc::new(move |refocus: bool| {
            if !model.borrow().open {
                return;
            }
            dropper::cancel();
            {
                let mut m = model.borrow_mut();
                m.open = false;
                m.eyedropping = false;
                if refocus {
                    m.refocus += 1;
                }
            }
            if let Some(app) = weak.upgrade() {
                app.global::<Overlay>().set_popover_open(false);
                let api = app.global::<SettingsApi>();
                layers::show(&app, &api.get_picker_layers(), false, Exit::Pop);
            }
            push();
        })
    };

    let weak = app.as_weak();
    let (m, p) = (model.clone(), push.clone());
    api.on_picker_open(move |key, hex, anchor| {
        let Some(app) = weak.upgrade() else { return };
        dropper::cancel();
        let ov = app.global::<Overlay>();
        {
            let mut m = m.borrow_mut();
            m.outside_at_open = ov.get_popover_outside();
            m.open(key, Color::from_hex(&hex), anchor.clone());
        }
        ov.set_popover_anchor(anchor);
        ov.set_popover_open(true);
        p();
        // A fresh instance at the swatch (one for another swatch goes at once).
        let l = app.global::<SettingsApi>().get_picker_layers();
        layers::close(&l, None, 0);
        layers::open(&l);
    });

    let c = close.clone();
    api.on_picker_close(move |refocus| c(refocus));

    let (m, c) = (model.clone(), close.clone());
    api.on_picker_outside(move |n| {
        if n > m.borrow().outside_at_open {
            c(false);
        }
    });

    let (m, p, c) = (model.clone(), push.clone(), close.clone());
    api.on_picker_escape(move || {
        let close = {
            let mut m = m.borrow_mut();
            if m.eyedropping {
                // the eyedropper takes Esc: it stops, the picker stays
                m.eyedropping = false;
                dropper::cancel();
                false
            } else if m.selected.same(&m.opened) {
                true
            } else {
                let opened = m.opened;
                m.manual_change(opened);
                false
            }
        };
        if close { c(true) } else { p() }
    });

    let (m, p) = (model.clone(), push.clone());
    api.on_picker_well(move |x, y| {
        m.borrow_mut().well_set((x.clamp(0, WELL_W - 1), y.clamp(0, WELL_H - 1)));
        p();
    });

    let (m, p) = (model.clone(), push.clone());
    api.on_picker_hue(move |x| {
        m.borrow_mut().hue_set_x(x.clamp(0, HUE_W - 1));
        p();
    });

    let (m, p) = (model.clone(), push.clone());
    api.on_picker_move(move |well, dir, fast| {
        m.borrow_mut().arrow(well, dir, fast);
        p();
    });

    let (m, p) = (model.clone(), push.clone());
    api.on_picker_field(move |f, text| {
        let shown = m.borrow_mut().field(f.max(0) as usize, &text);
        p();
        shown.into()
    });

    let (m, p) = (model.clone(), push.clone());
    api.on_picker_field_blur(move |f| {
        m.borrow_mut().field_blur(f.max(0) as usize);
        p();
    });

    let (m, p) = (model.clone(), push.clone());
    api.on_picker_format(move |step| {
        {
            let mut m = m.borrow_mut();
            m.format = (m.format + step).rem_euclid(3);
        }
        p();
    });

    let (m, p) = (model.clone(), push.clone());
    api.on_picker_eyedropper(move || {
        // (not again while it's picking, as Chromium)
        if !m.borrow().open || m.borrow().eyedropping {
            return;
        }
        let (m2, p2) = (Rc::downgrade(&m), p.clone());
        let started = dropper::start(Box::new(move |picked| {
            let Some(m) = m2.upgrade() else { return };
            {
                let mut m = m.borrow_mut();
                if !m.open || !m.eyedropping {
                    return;
                }
                m.eyedropping = false;
                if let Some(rgb) = picked {
                    m.eyedropped(rgb);
                }
            }
            p2();
        }));
        m.borrow_mut().eyedropping = started;
        p();
    });
}

/// The eyedropper (Chromium's EyeDropper: pick a colour anywhere on screen).
#[cfg(windows)]
mod dropper {
    use std::cell::{Cell, RefCell};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDC, ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetSystemMetrics, IDC_CROSS, LWA_ALPHA, LoadCursorW,
        MA_NOACTIVATE, RegisterClassW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        SW_SHOWNOACTIVATE, SetCursor, SetLayeredWindowAttributes, ShowWindow, WM_LBUTTONDOWN, WM_MOUSEACTIVATE,
        WM_RBUTTONDOWN, WM_SETCURSOR, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_POPUP,
    };

    type Done = Box<dyn FnOnce(Option<[u8; 3]>)>;

    /// The desktop as it was when picking started (BGRA, top-down).
    struct Shot {
        left: i32,
        top: i32,
        width: i32,
        height: i32,
        px: Vec<u8>,
    }

    struct Active {
        hwnd: HWND,
        shot: Shot,
        done: Done,
    }

    thread_local! {
        static ACTIVE: RefCell<Option<Active>> = const { RefCell::new(None) };
        static CLASS: Cell<bool> = const { Cell::new(false) };
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn capture() -> Option<Shot> {
        // SAFETY: plain GDI calls on handles created and released here; the DIB's bits are
        // copied out before it's deleted.
        unsafe {
            let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            if width <= 0 || height <= 0 {
                return None;
            }
            let screen = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(screen);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            let mut shot = None;
            if !bmp.is_null() && !bits.is_null() {
                let old = SelectObject(mem, bmp);
                if BitBlt(mem, 0, 0, width, height, screen, left, top, SRCCOPY | CAPTUREBLT) != 0 {
                    let len = width as usize * height as usize * 4;
                    let px = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
                    shot = Some(Shot { left, top, width, height, px });
                }
                SelectObject(mem, old);
                DeleteObject(bmp);
            }
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
            shot
        }
    }

    /// Start picking; `done` gets the colour (None: cancelled). False if it couldn't start.
    pub fn start(done: Done) -> bool {
        cancel();
        let Some(shot) = capture() else { return false };
        let class = wide("HangarEyeDropper");
        // SAFETY: the class and window use this module's window procedure; the window is
        // destroyed in `finish` (or with the thread).
        let hwnd = unsafe {
            if !CLASS.get() {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(proc),
                    hCursor: LoadCursorW(std::ptr::null_mut(), IDC_CROSS),
                    lpszClassName: class.as_ptr(),
                    ..std::mem::zeroed()
                };
                if RegisterClassW(&wc) == 0 {
                    return false;
                }
                CLASS.set(true);
            }
            let title = wide("Eye dropper");
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                shot.left,
                shot.top,
                shot.width,
                shot.height,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return false;
            }
            // all but invisible, yet it takes the clicks
            SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            hwnd
        };
        ACTIVE.with_borrow_mut(|a| *a = Some(Active { hwnd, shot, done }));
        true
    }

    /// Stop picking (nothing picked).
    pub fn cancel() {
        finish(None);
    }

    fn finish(pick: Option<(i32, i32)>) {
        let Some(active) = ACTIVE.with_borrow_mut(|a| a.take()) else { return };
        // SAFETY: the window was created by `start` and is destroyed once.
        unsafe { DestroyWindow(active.hwnd) };
        let s = &active.shot;
        let rgb = pick.and_then(|(x, y)| {
            let (x, y) = (x - s.left, y - s.top);
            if x < 0 || y < 0 || x >= s.width || y >= s.height {
                return None;
            }
            let i = (y as usize * s.width as usize + x as usize) * 4;
            Some([s.px[i + 2], s.px[i + 1], s.px[i]])
        });
        let done = active.done;
        // outside the window procedure
        slint::Timer::single_shot(Duration::ZERO, move || done(rgb));
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_SETCURSOR => {
                // SAFETY: a system cursor.
                unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_CROSS)) };
                1
            }
            WM_LBUTTONDOWN => {
                let mut p = POINT { x: 0, y: 0 };
                // SAFETY: writes the cursor position into `p`.
                let ok = unsafe { GetCursorPos(&mut p) } != 0;
                finish(ok.then_some((p.x, p.y)));
                0
            }
            WM_RBUTTONDOWN => {
                finish(None);
                0
            }
            // SAFETY: the default procedure with the message as received.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }
}

#[cfg(not(windows))]
mod dropper {
    pub fn start(_done: Box<dyn FnOnce(Option<[u8; 3]>)>) -> bool {
        false
    }
    pub fn cancel() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_and_reads_numbers_as_javascript_does() {
        assert_eq!(js_round(0.5), 1.0);
        assert_eq!(js_round(2.4), 2.0);
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-0.5), 0.0, "halves go up, also below zero");
        assert_eq!(js_round(-1.6), -2.0);

        assert_eq!(js_number(""), Some(0.0), "an empty field counts as 0");
        assert_eq!(js_number(" 12 "), Some(12.0));
        assert_eq!(js_number("1e2"), Some(100.0));
        assert_eq!(js_number("7.5"), Some(7.5));
        assert_eq!(js_number("12px"), None);
        assert_eq!(js_number("abc"), None);
        assert_eq!(js_number("1 2"), None);
    }

    #[test]
    fn rgb_and_hsl_agree() {
        // RGB, and the HSL Chromium's picker shows for it.
        let known = [
            ([0, 0, 0], [0, 0, 0]),
            ([255, 255, 255], [0, 0, 100]),
            ([128, 128, 128], [0, 0, 50]),
            ([255, 0, 0], [0, 100, 50]),
            ([0, 255, 0], [120, 100, 50]),
            ([0, 0, 255], [240, 100, 50]),
            ([0, 128, 0], [120, 100, 25]),
            ([255, 255, 0], [60, 100, 50]),
            ([255, 0, 255], [300, 100, 50]),
            ([102, 51, 153], [270, 50, 40]),
        ];
        for (rgb, hsl) in known {
            assert_eq!(rgb_to_hsl(rgb), hsl, "rgb {rgb:?}");
            assert_eq!(hsl_to_rgb(hsl), rgb, "hsl {hsl:?}");
        }
        // Whole-number HSL can't name every colour, but the six pure hues and every grey
        // come back as they went in.
        for v in 0..=255 {
            let grey = Color::from_rgb([v, v, v]);
            assert_eq!(grey.hsl[1], 0, "grey {v} has no saturation");
        }
    }

    #[test]
    fn a_colour_is_written_as_six_hex_digits() {
        assert_eq!(Color::from_rgb([255, 136, 0]).hex(), "ff8800");
        assert_eq!(Color::from_rgb([0, 0, 0]).hex(), "000000");
        assert_eq!(Color::from_rgb([1, 2, 3]).hex(), "010203");
        assert_eq!(Color::from_hex("#FF8800").rgb, [255, 136, 0]);
        assert_eq!(Color::from_hex("#ff8800").hex(), "ff8800");
        assert!(Color::from_hsl([0, 100, 50]).same(&Color::from_rgb([255, 0, 0])));
        assert!(!Color::from_rgb([255, 0, 0]).same(&Color::from_rgb([254, 0, 0])));
    }

    #[test]
    fn the_hue_slider_goes_round_the_hues_and_finds_its_way_back() {
        let hues: Vec<i32> = (0..HUE_W).map(|x| hue_color_at(x).hsl[0]).collect();
        assert!(hues.iter().all(|h| (0..360).contains(h)), "{hues:?}");
        // Red at both ends, and in between down through magenta, blue, cyan, green and yellow.
        assert_eq!((hues[0], hues[HUE_W as usize - 1]), (0, 0), "{hues:?}");
        let first = hues.iter().position(|h| *h != 0).unwrap();
        assert!(hues[first] > 350, "just right of red comes the top of the circle: {hues:?}");
        assert!(hues[first..].windows(2).all(|w| w[0] > w[1] || w == [0, 0]), "from there the hue only falls, to red: {hues:?}");
        assert!((hues[HUE_W as usize / 2] - 180).abs() <= 3, "cyan in the middle: {hues:?}");
        // The ring goes to the first pixel with the closest hue: for a hue the slider has,
        // that pixel shows exactly it.
        for x in [0, 1, HUE_W / 3, HUE_W / 2, HUE_W - 1] {
            let hue = hues[x as usize];
            let at = closest_hue(hue);
            assert_eq!(hues[at as usize], hue, "pixel {x}");
            assert!(at <= x, "the first such pixel");
        }
    }

    #[test]
    fn typing_in_a_field_shown_in_capitals_keeps_what_was_typed() {
        // The field holds "ff88cc" and shows "FF88CC".
        assert_eq!(recover_case("ff88cc", "FF88CC", "FF88CC"), "ff88cc", "nothing typed: the value as it was");
        assert_eq!(recover_case("ff88cc", "FF88CC", "FF8a8CC"), "ff8a8cc", "a letter typed in the middle");
        assert_eq!(recover_case("ff88cc", "FF88CC", "FF88CCd"), "ff88ccd", "at the end");
        assert_eq!(recover_case("ff88cc", "FF88CC", "AFF88CC"), "Aff88cc", "at the start, as typed");
        assert_eq!(recover_case("ff88cc", "FF88CC", "FF8CC"), "ff8cc", "a character deleted");
        assert_eq!(recover_case("ff88cc", "FF88CC", ""), "", "all deleted");
        assert_eq!(recover_case("ff88cc", "FF88CC", "abc"), "abc", "all replaced");
        assert_eq!(recover_case("ff", "FF88CC", "FF8"), "FF8", "value and shown out of step: the text as it is");
    }
}
