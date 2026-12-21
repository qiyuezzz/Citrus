//! 将封面缩小到固定网格后模糊和调色，为主背景与侧栏生成不同宽度的纹理。

use adw::prelude::*;
use gtk::{gdk, glib};

const BLUR_SIZE: usize = 32;
const DRAWER_COLS: usize = 10;
const BLUR_RADIUS: isize = 5;
const BLUR_PASSES: usize = 3;

#[derive(Clone)]
pub(crate) struct BlurredCover {
    pixels: Vec<[f32; 3]>,
}

impl BlurredCover {
    pub(crate) fn from_texture(texture: &gdk::Texture) -> Option<Self> {
        let width = usize::try_from(texture.width()).ok()?;
        let height = usize::try_from(texture.height()).ok()?;
        if width == 0 || height == 0 {
            return None;
        }
        let stride = width.checked_mul(4)?;
        let len = stride.checked_mul(height)?;
        let mut buf = vec![0_u8; len];
        texture.download(&mut buf, stride);
        Self::from_argb(width, height, &buf)
    }

    fn from_argb(width: usize, height: usize, pixels: &[u8]) -> Option<Self> {
        if width == 0 || height == 0 || pixels.len() < width * height * 4 {
            return None;
        }

        let mut grid = vec![[0.0_f32; 3]; BLUR_SIZE * BLUR_SIZE];
        let mut counts = vec![0_u32; BLUR_SIZE * BLUR_SIZE];
        let mut global_sum = [0.0_f64; 3];
        let mut global_count = 0_u64;

        for dy in 0..BLUR_SIZE {
            let y0 = dy * height / BLUR_SIZE;
            let y1 = ((dy + 1) * height / BLUR_SIZE).max(y0 + 1).min(height);
            for dx in 0..BLUR_SIZE {
                let x0 = dx * width / BLUR_SIZE;
                let x1 = ((dx + 1) * width / BLUR_SIZE).max(x0 + 1).min(width);
                let mut sum = [0.0_f32; 3];
                let mut count = 0_u32;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let idx = (y * width + x) * 4;
                        let px = u32::from_ne_bytes([
                            pixels[idx],
                            pixels[idx + 1],
                            pixels[idx + 2],
                            pixels[idx + 3],
                        ]);
                        let a = ((px >> 24) & 0xff) as f32;
                        if a < 16.0 {
                            continue;
                        }
                        // 纹理通道已经乘过透明度，求平均前还原颜色，避免半透明边缘使背景变暗。
                        let scale = if a < 255.0 { 255.0 / a } else { 1.0 };
                        let r = (((px >> 16) & 0xff) as f32 * scale / 255.0).clamp(0.0, 1.0);
                        let g = (((px >> 8) & 0xff) as f32 * scale / 255.0).clamp(0.0, 1.0);
                        let b = ((px & 0xff) as f32 * scale / 255.0).clamp(0.0, 1.0);
                        sum[0] += r;
                        sum[1] += g;
                        sum[2] += b;
                        count += 1;
                    }
                }
                let cell = dy * BLUR_SIZE + dx;
                if count > 0 {
                    let inv = 1.0 / count as f32;
                    let mean = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
                    grid[cell] = mean;
                    counts[cell] = count;
                    global_sum[0] += f64::from(mean[0]);
                    global_sum[1] += f64::from(mean[1]);
                    global_sum[2] += f64::from(mean[2]);
                    global_count += 1;
                }
            }
        }

        if global_count == 0 {
            return None;
        }
        let fallback = [
            (global_sum[0] / global_count as f64) as f32,
            (global_sum[1] / global_count as f64) as f32,
            (global_sum[2] / global_count as f64) as f32,
        ];
        for (cell, count) in counts.iter().enumerate() {
            if *count == 0 {
                grid[cell] = fallback;
            }
        }

        let mut temp = vec![[0.0_f32; 3]; BLUR_SIZE * BLUR_SIZE];
        let diameter = (BLUR_RADIUS * 2 + 1) as f32;
        let max_idx = BLUR_SIZE as isize - 1;

        for _ in 0..BLUR_PASSES {
            for y in 0..BLUR_SIZE {
                for x in 0..BLUR_SIZE {
                    let mut sum = [0.0_f32; 3];
                    for k in -BLUR_RADIUS..=BLUR_RADIUS {
                        let sx = (x as isize + k).clamp(0, max_idx) as usize;
                        let c = grid[y * BLUR_SIZE + sx];
                        sum[0] += c[0];
                        sum[1] += c[1];
                        sum[2] += c[2];
                    }
                    temp[y * BLUR_SIZE + x] =
                        [sum[0] / diameter, sum[1] / diameter, sum[2] / diameter];
                }
            }
            for y in 0..BLUR_SIZE {
                for x in 0..BLUR_SIZE {
                    let mut sum = [0.0_f32; 3];
                    for k in -BLUR_RADIUS..=BLUR_RADIUS {
                        let sy = (y as isize + k).clamp(0, max_idx) as usize;
                        let c = temp[sy * BLUR_SIZE + x];
                        sum[0] += c[0];
                        sum[1] += c[1];
                        sum[2] += c[2];
                    }
                    grid[y * BLUR_SIZE + x] =
                        [sum[0] / diameter, sum[1] / diameter, sum[2] / diameter];
                }
            }
        }

        Some(Self { pixels: grid })
    }

    fn to_rgba_region(&self, dark: bool, cols: usize) -> Vec<u8> {
        let cols = cols.min(BLUR_SIZE);
        let (cover_weight, base) = if dark {
            (0.44, [0.13, 0.13, 0.15])
        } else {
            (0.36, [0.96, 0.96, 0.965])
        };
        let mut bytes = Vec::with_capacity(BLUR_SIZE * cols * 4);
        for y in 0..BLUR_SIZE {
            for x in 0..cols {
                let [r, g, b] =
                    tone_map_rgb(self.pixels[y * BLUR_SIZE + x], dark, cover_weight, base);
                bytes.push(r);
                bytes.push(g);
                bytes.push(b);
                bytes.push(255);
            }
        }
        bytes
    }

    pub fn dialog_gradient_colors(&self, dark: bool) -> [[u8; 3]; 3] {
        let (cover_weight, base) = if dark {
            (0.36, [0.155, 0.155, 0.17])
        } else {
            (0.28, [0.975, 0.975, 0.98])
        };
        let sample = |x: usize, y: usize| {
            let x = x.min(BLUR_SIZE - 1);
            let y = y.min(BLUR_SIZE - 1);
            tone_map_rgb(self.pixels[y * BLUR_SIZE + x], dark, cover_weight, base)
        };
        [sample(6, 6), sample(16, 16), sample(25, 25)]
    }

    pub fn dialog_css(&self, dark: bool) -> String {
        let [c0, c1, c2] = self.dialog_gradient_colors(dark);
        let topbar_alpha = if dark { "0.18" } else { "0.24" };
        let card_alpha = if dark { "0.56" } else { "0.62" };
        format!(
            "dialog-host > dialog sheet,\n\
             floating-sheet > sheet,\n\
             bottom-sheet > sheet,\n\
             window.dialog-window,\n\
             window.dialog-window.alert,\n\
             popover:not(.osd) > contents {{\n\
               background-color: rgb({r1}, {g1}, {b1});\n\
               background-image: linear-gradient(145deg, rgb({r0}, {g0}, {b0}) 0%, rgb({r1}, {g1}, {b1}) 52%, rgb({r2}, {g2}, {b2}) 100%);\n\
             }}\n\
             popover:not(.osd) > arrow {{\n\
               background-color: rgb({r1}, {g1}, {b1});\n\
             }}\n\
             dialog-host > dialog sheet toolbarview > .top-bar.raised,\n\
             dialog-host > dialog sheet toolbarview > .bottom-bar.raised,\n\
             window.dialog-window toolbarview > .top-bar.raised,\n\
             window.dialog-window toolbarview > .bottom-bar.raised {{\n\
               background-color: alpha(@window_bg_color, {topbar_alpha});\n\
               background-image: none;\n\
             }}\n\
             dialog-host > dialog sheet list.boxed-list,\n\
             dialog-host > dialog sheet list.content,\n\
             dialog-host > dialog sheet .card:not(.qr-card),\n\
             window.dialog-window list.boxed-list,\n\
             window.dialog-window list.content,\n\
             window.dialog-window .card:not(.qr-card) {{\n\
               background-color: alpha(@card_bg_color, {card_alpha});\n\
               border: 1px solid alpha(currentColor, 0.06);\n\
             }}\n",
            r0 = c0[0],
            g0 = c0[1],
            b0 = c0[2],
            r1 = c1[0],
            g1 = c1[1],
            b1 = c1[2],
            r2 = c2[0],
            g2 = c2[1],
            b2 = c2[2],
        )
    }

    pub fn to_texture(&self, dark: bool) -> gdk::MemoryTexture {
        let bytes = self.to_rgba_region(dark, BLUR_SIZE);
        gdk::MemoryTexture::new(
            BLUR_SIZE as i32,
            BLUR_SIZE as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned(bytes),
            BLUR_SIZE * 4,
        )
    }

    pub fn to_drawer_texture(&self, dark: bool) -> gdk::MemoryTexture {
        let bytes = self.to_rgba_region(dark, DRAWER_COLS);
        gdk::MemoryTexture::new(
            DRAWER_COLS as i32,
            BLUR_SIZE as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned(bytes),
            DRAWER_COLS * 4,
        )
    }
}

fn tone_map_rgb(rgb: [f32; 3], dark: bool, cover_weight: f64, base: [f64; 3]) -> [u8; 3] {
    let (h, s, l) = rgb_to_hsl(f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2]));
    let (s_boost, l_adj) = if dark {
        let s = if s > 0.04 {
            (s * 1.18).clamp(0.0, 0.90)
        } else {
            s
        };
        (s, l.min(0.45))
    } else {
        let s = if s > 0.04 {
            (s * 1.15).clamp(0.0, 0.90)
        } else {
            s
        };
        (s, l.max(0.30))
    };
    let [cr, cg, cb] = hsl_to_rgb(h, s_boost, l_adj);
    let base_weight = 1.0 - cover_weight;
    let channel = |c: f64, bg: f64| {
        ((cover_weight * c + base_weight * bg) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [
        channel(cr, base[0]),
        channel(cg, base[1]),
        channel(cb, base[2]),
    ]
}

fn rgb_to_hsl(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [f64; 3] {
    if s < 1e-6 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue_to_rgb = |t: f64| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [
        hue_to_rgb(h + 1.0 / 3.0).clamp(0.0, 1.0),
        hue_to_rgb(h).clamp(0.0, 1.0),
        hue_to_rgb(h - 1.0 / 3.0).clamp(0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_argb(
        width: usize,
        height: usize,
        mut color_at: impl FnMut(usize, usize) -> (u8, u8, u8, u8),
    ) -> Vec<u8> {
        let mut out = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let (a, r, g, b) = color_at(x, y);
                let px = (u32::from(a) << 24)
                    | (u32::from(r) << 16)
                    | (u32::from(g) << 8)
                    | u32::from(b);
                out.extend_from_slice(&px.to_ne_bytes());
            }
        }
        out
    }

    #[test]
    fn blurs_regions_smoothly_and_tone_maps_light_and_dark() {
        let pixels = make_argb(40, 40, |x, y| {
            if y < 20 && x < 20 {
                (255, 220, 45, 45)
            } else if y < 20 {
                (255, 45, 110, 220)
            } else {
                (255, 220, 175, 55)
            }
        });
        let blurred = BlurredCover::from_argb(40, 40, &pixels).expect("blurred cover");
        assert_eq!(blurred.pixels.len(), BLUR_SIZE * BLUR_SIZE);

        let top_left = blurred.pixels[2 * BLUR_SIZE + 2];
        let top_right = blurred.pixels[2 * BLUR_SIZE + (BLUR_SIZE - 3)];
        let bottom = blurred.pixels[(BLUR_SIZE - 3) * BLUR_SIZE + (BLUR_SIZE / 2)];
        assert!(top_left[0] > top_left[2]);
        assert!(top_right[2] > top_right[0]);
        assert!(bottom[0] > bottom[2]);

        let light = blurred.to_rgba_region(false, BLUR_SIZE);
        let dark = blurred.to_rgba_region(true, BLUR_SIZE);
        let drawer = blurred.to_rgba_region(false, DRAWER_COLS);
        assert_eq!(light.len(), BLUR_SIZE * BLUR_SIZE * 4);
        assert_eq!(dark.len(), BLUR_SIZE * BLUR_SIZE * 4);
        assert_eq!(drawer.len(), BLUR_SIZE * DRAWER_COLS * 4);
        assert_eq!(drawer[3], 255);
        // 浅色模式保持明亮，深色模式压低亮度。
        assert!(light[0] > 140 && light[3] == 255);
        assert!(dark[0] < 130 && dark[3] == 255);

        let dlg_light = blurred.dialog_gradient_colors(false);
        let dlg_dark = blurred.dialog_gradient_colors(true);
        assert!(dlg_light.iter().all(|c| c[0] > 170));
        assert!(dlg_dark.iter().all(|c| c[0] < 130));
        assert!(
            blurred
                .dialog_css(false)
                .contains("linear-gradient(145deg,")
        );
    }

    #[test]
    fn skips_fully_transparent_images() {
        let transparent = make_argb(16, 16, |_, _| (0, 255, 0, 0));
        assert!(BlurredCover::from_argb(16, 16, &transparent).is_none());
    }
}
