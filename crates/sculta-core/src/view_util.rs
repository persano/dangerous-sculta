//! Shared plumbing for the diagnostic views (`section_view`, `label_view`): an orthographic
//! camera with the same named views as the studio renderer, a small depth + id buffered
//! rasterizer, bitmap text drawn with the built-in `text3d` 5x7 glyphs, and a part palette.
//!
//! Everything here is deterministic (no threads, no hashing order, no clocks) so the same
//! scene always produces byte-identical PNGs.

use crate::math::Vec3;

/// Distinct, print-safe part colours (cycled when a scene has more parts).
pub(crate) const PALETTE: [[u8; 3]; 10] = [
    [222, 96, 64],  // vermilion
    [52, 128, 196], // blue
    [92, 168, 72],  // green
    [232, 170, 40], // amber
    [146, 92, 186], // violet
    [40, 170, 170], // teal
    [208, 84, 140], // magenta
    [128, 112, 84], // umber
    [96, 120, 140], // slate
    [176, 190, 60], // olive
];

pub(crate) fn part_color(i: usize) -> [u8; 3] {
    PALETTE[i % PALETTE.len()]
}

pub(crate) fn scale_rgb(c: [u8; 3], f: f32) -> [u8; 3] {
    [
        (c[0] as f32 * f).clamp(0.0, 255.0) as u8,
        (c[1] as f32 * f).clamp(0.0, 255.0) as u8,
        (c[2] as f32 * f).clamp(0.0, 255.0) as u8,
    ]
}

pub(crate) fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let m = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

/// Orthographic camera basis; `fwd` points from the camera into the scene.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Camera {
    pub right: Vec3,
    pub up: Vec3,
    pub fwd: Vec3,
}

impl Camera {
    pub fn from_dir(view_dir: Vec3, world_up: Vec3) -> Self {
        let fwd = view_dir.normalized();
        let right = fwd.cross(world_up).normalized();
        let up = right.cross(fwd).normalized();
        Self { right, up, fwd }
    }

    /// Named views. The first seven match `render_view_png_bytes`; `bottom` and `iso_back`
    /// expose the faces those views cannot see.
    pub fn named(view: &str) -> Result<(Self, &'static str), String> {
        Ok(match view.to_ascii_lowercase().as_str() {
            "front" | "f" => (Self::from_dir(Vec3::new(0.0, 1.0, 0.0), Vec3::Z), "FRONT"),
            "back" | "b" => (Self::from_dir(Vec3::new(0.0, -1.0, 0.0), Vec3::Z), "BACK"),
            "right" | "r" => (Self::from_dir(Vec3::new(-1.0, 0.0, 0.0), Vec3::Z), "RIGHT"),
            "left" | "l" => (Self::from_dir(Vec3::new(1.0, 0.0, 0.0), Vec3::Z), "LEFT"),
            "top" | "t" => (Self::from_dir(Vec3::new(0.0, 0.0, -1.0), Vec3::Y), "TOP"),
            "bottom" => (Self::from_dir(Vec3::new(0.0, 0.0, 1.0), -Vec3::Y), "BOTTOM"),
            "iso" | "hero" => (Self::from_dir(Vec3::new(-1.0, 1.0, -0.78), Vec3::Z), "ISO"),
            "iso_back" => (
                Self::from_dir(Vec3::new(1.0, -1.0, -0.78), Vec3::Z),
                "ISO BACK",
            ),
            other => {
                return Err(format!(
                "unknown view '{other}' (expected front|back|right|left|top|bottom|iso|iso_back)"
            ))
            }
        })
    }
}

/// Screen mapping that fits a set of world points into a viewport.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Projector {
    pub cam: Camera,
    pub scale: f64,
    pub u_mid: f64,
    pub v_mid: f64,
    pub cx: f64,
    pub cy: f64,
    pub d_min: f64,
    pub inv_d_span: f64,
}

impl Projector {
    /// Fit `pts` into the pixel rectangle `(x0, y0, x1, y1)` with a fractional margin.
    pub fn fit<'a>(
        cam: Camera,
        pts: impl Iterator<Item = &'a Vec3>,
        vp: (i32, i32, i32, i32),
        fill: f64,
    ) -> Self {
        let (mut u0, mut u1) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut v0, mut v1) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut d0, mut d1) = (f64::INFINITY, f64::NEG_INFINITY);
        for &p in pts {
            let (u, v, d) = (p.dot(cam.right), p.dot(cam.up), p.dot(cam.fwd));
            u0 = u0.min(u);
            u1 = u1.max(u);
            v0 = v0.min(v);
            v1 = v1.max(v);
            d0 = d0.min(d);
            d1 = d1.max(d);
        }
        if !u0.is_finite() {
            (u0, u1, v0, v1, d0, d1) = (0.0, 1.0, 0.0, 1.0, 0.0, 1.0);
        }
        let vpw = (vp.2 - vp.0) as f64;
        let vph = (vp.3 - vp.1) as f64;
        let scale = (fill * vpw / (u1 - u0).max(1e-9)).min(fill * vph / (v1 - v0).max(1e-9));
        Self {
            cam,
            scale,
            u_mid: 0.5 * (u0 + u1),
            v_mid: 0.5 * (v0 + v1),
            cx: vp.0 as f64 + 0.5 * vpw,
            cy: vp.1 as f64 + 0.5 * vph,
            d_min: d0,
            inv_d_span: 1.0 / (d1 - d0).max(1e-9),
        }
    }

    /// `[screen_x, screen_y, depth01]` (depth grows away from the camera).
    pub fn project(&self, p: Vec3) -> [f32; 3] {
        [
            (self.cx + (p.dot(self.cam.right) - self.u_mid) * self.scale) as f32,
            (self.cy - (p.dot(self.cam.up) - self.v_mid) * self.scale) as f32,
            ((p.dot(self.cam.fwd) - self.d_min) * self.inv_d_span) as f32,
        ]
    }
}

/// RGB canvas with an optional depth + id buffer (`u32::MAX` = background).
pub(crate) struct Canvas {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
    pub depth: Vec<f32>,
    pub id: Vec<u32>,
}

pub(crate) const NO_ID: u32 = u32::MAX;

impl Canvas {
    pub fn new(w: usize, h: usize, bg: [u8; 3]) -> Self {
        let mut rgb = Vec::with_capacity(w * h * 3);
        for _ in 0..w * h {
            rgb.extend_from_slice(&bg);
        }
        Self {
            w,
            h,
            rgb,
            depth: vec![f32::INFINITY; w * h],
            id: vec![NO_ID; w * h],
        }
    }

    #[inline]
    pub fn set(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = (y as usize * self.w + x as usize) * 3;
        self.rgb[i..i + 3].copy_from_slice(&c);
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32) -> [u8; 3] {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return [0, 0, 0];
        }
        let i = (y as usize * self.w + x as usize) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    pub fn fill_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 3]) {
        for y in y0.max(0)..y1.min(self.h as i32) {
            for x in x0.max(0)..x1.min(self.w as i32) {
                self.set(x, y, c);
            }
        }
    }

    pub fn rect_outline(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 3]) {
        for x in x0..x1 {
            self.set(x, y0, c);
            self.set(x, y1 - 1, c);
        }
        for y in y0..y1 {
            self.set(x0, y, c);
            self.set(x1 - 1, y, c);
        }
    }

    /// Line with a square pen of `width` pixels (DDA, deterministic).
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: [u8; 3], width: i32) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
        let lo = -(width - 1) / 2;
        let hi = lo + width;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let x = (x0 + dx * t).floor() as i32;
            let y = (y0 + dy * t).floor() as i32;
            for oy in lo..hi {
                for ox in lo..hi {
                    self.set(x + ox, y + oy, c);
                }
            }
        }
    }

    /// Depth-tested flat triangle that also writes `id` (pixel centres, smaller depth wins).
    pub fn tri(&mut self, p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], c: [u8; 3], id: u32) {
        let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
        if area.abs() < 1e-6 {
            return;
        }
        let inv = 1.0 / area;
        let x0 = p0[0].min(p1[0]).min(p2[0]).floor().max(0.0) as i32;
        let x1 = p0[0].max(p1[0]).max(p2[0]).ceil().min(self.w as f32 - 1.0) as i32;
        let y0 = p0[1].min(p1[1]).min(p2[1]).floor().max(0.0) as i32;
        let y1 = p0[1].max(p1[1]).max(p2[1]).ceil().min(self.h as f32 - 1.0) as i32;
        for y in y0..=y1 {
            let py = y as f32 + 0.5;
            for x in x0..=x1 {
                let px = x as f32 + 0.5;
                let w0 = ((p1[0] - px) * (p2[1] - py) - (p2[0] - px) * (p1[1] - py)) * inv;
                let w1 = ((p2[0] - px) * (p0[1] - py) - (p0[0] - px) * (p2[1] - py)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 < -1e-6 || w1 < -1e-6 || w2 < -1e-6 {
                    continue;
                }
                let z = w0 * p0[2] + w1 * p1[2] + w2 * p2[2];
                let idx = y as usize * self.w + x as usize;
                if z < self.depth[idx] {
                    self.depth[idx] = z;
                    self.id[idx] = id;
                    let i = idx * 3;
                    self.rgb[i..i + 3].copy_from_slice(&c);
                }
            }
        }
    }

    /// Draw `text` with the 5x7 block font at integer `scale`; returns the advance in pixels.
    pub fn text(&mut self, x: i32, y: i32, text: &str, scale: i32, c: [u8; 3]) -> i32 {
        let mut cx = x;
        for ch in text.chars() {
            let rows = glyph(ch);
            for (ry, bits) in rows.iter().enumerate() {
                for col in 0..5 {
                    if (bits >> (4 - col)) & 1 != 0 {
                        let px = cx + col * scale;
                        let py = y + ry as i32 * scale;
                        self.fill_rect(px, py, px + scale, py + scale, c);
                    }
                }
            }
            cx += 6 * scale;
        }
        cx - x
    }

    pub fn png(&self) -> Vec<u8> {
        crate::render::encode_png_rgb(self.w as u32, self.h as u32, &self.rgb)
    }
}

/// Pixel width of `text` at `scale` (6 cells per character, last gap included).
pub(crate) fn text_width(text: &str, scale: i32) -> i32 {
    text.chars().count() as i32 * 6 * scale
}

/// The `text3d` 5x7 glyphs plus the punctuation the diagnostic legends need.
pub(crate) fn glyph(ch: char) -> [u8; 7] {
    let g = crate::primitives::text_glyph_5x7(ch);
    if g != [0; 7] || ch == ' ' {
        return g;
    }
    match ch {
        '=' => [0, 0, 0b11111, 0, 0b11111, 0, 0],
        ',' => [0, 0, 0, 0, 0b01100, 0b00100, 0b01000],
        '(' => [
            0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
        ],
        ')' => [
            0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
        ],
        '[' => [
            0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110,
        ],
        ']' => [
            0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110,
        ],
        '/' => [
            0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
        ],
        '+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],
        '^' => [0b00100, 0b01010, 0b10001, 0, 0, 0, 0],
        '<' => [
            0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010,
        ],
        '>' => [
            0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000,
        ],
        '@' => [
            0b01110, 0b10001, 0b10111, 0b10101, 0b10111, 0b10000, 0b01110,
        ],
        '&' => [
            0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101,
        ],
        '#' => [
            0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010,
        ],
        '%' => [
            0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011,
        ],
        '*' => [0, 0b10101, 0b01110, 0b11111, 0b01110, 0b10101, 0],
        '"' | '\'' => [0b01010, 0b01010, 0, 0, 0, 0, 0],
        _ => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0, 0b00100], // '?'
    }
}

/// Round a positive span to a 1-2-5 grid step giving roughly `target` divisions.
pub(crate) fn nice_step(span: f64, target: f64) -> f64 {
    if !(span.is_finite() && span > 0.0) {
        return 1.0;
    }
    let raw = span / target.max(1.0);
    let mag = 10f64.powf(raw.log10().floor());
    let r = raw / mag;
    let m = if r < 1.5 {
        1.0
    } else if r < 3.5 {
        2.0
    } else if r < 7.5 {
        5.0
    } else {
        10.0
    };
    m * mag
}

/// Compact fixed-point number for labels: enough decimals for `step`, no `-0`.
pub(crate) fn fmt_num(v: f64, step: f64) -> String {
    let dec = if step >= 1.0 {
        0
    } else {
        (-step.log10()).ceil().clamp(0.0, 6.0) as usize
    };
    let s = format!("{v:.dec$}");
    if s.trim_start_matches('-')
        .chars()
        .all(|c| c == '0' || c == '.')
    {
        s.trim_start_matches('-').to_string()
    } else {
        s
    }
}
