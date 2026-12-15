//! Small CPU rasterizer for the opaque, sRGB graph texture. All coordinates are
//! physical pixels. Pixel (x, y) has its centre at (x + 0.5, y + 0.5).
use ab_glyph::{Font, FontRef, GlyphId, ScaleFont, point};
use bevy::prelude::Vec2;
use std::{collections::HashMap, sync::LazyLock};

static FONTS: LazyLock<[FontRef<'static>; 2]> = LazyLock::new(|| {
    [
        FontRef::try_from_slice(include_bytes!("../ui_assets/Inter-Regular.ttf")).expect("Inter"),
        FontRef::try_from_slice(include_bytes!("../ui_assets/Inter-SemiBold.ttf"))
            .expect("Inter SemiBold"),
    ]
});

type Pixel = [u8; 4];
type GlyphMask = Vec<(i32, i32, u8)>;

pub struct Ink {
    pub rgba: Vec<u8>,
    width: usize,
    height: usize,
    // Reuse the scratch coverage between wires, clearing only touched pixels.
    mask: Vec<u8>,
    touched: Vec<usize>,
    glyphs: HashMap<(bool, u32, GlyphId, u8), GlyphMask>,
}

fn opaque(rgb: u32) -> Pixel {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255]
}

#[inline]
fn blend(dst: &mut Pixel, src: Pixel, alpha: u8) {
    if alpha == 255 {
        *dst = src;
    } else if alpha != 0 {
        let a = u16::from(alpha);
        for i in 0..3 {
            dst[i] = ((dst[i] as u16 * (255 - a) + src[i] as u16 * a + 127) / 255) as u8;
        }
    }
}

impl Ink {
    pub fn new(width: u32, height: u32, bg: u32) -> Self {
        let (width, height) = (width as usize, height as usize);
        Self {
            rgba: vec![opaque(bg); width * height].into_flattened(),
            width,
            height,
            mask: Vec::new(),
            touched: Vec::new(),
            glyphs: HashMap::new(),
        }
    }

    pub fn rect(&mut self, pos: Vec2, size: Vec2, radius: f32, rgb: u32) {
        if size.min_element() <= 0. {
            return;
        }
        let end = pos + size;
        let x0 = pos.x.floor() as usize;
        let x1 = (end.x.ceil() as usize).min(self.width);
        if x0 >= x1 {
            return;
        }
        let r = radius.clamp(0., size.min_element() * 0.5);
        let half = size * 0.5;
        let centre = pos + half;
        let color = opaque(rgb);
        let pixels = self.rgba.as_chunks_mut::<4>().0;
        for y in pos.y.floor() as usize..(end.y.ceil() as usize).min(self.height) {
            let row = &mut pixels[y * self.width..(y + 1) * self.width];
            let dy = (y as f32 + 0.5 - centre.y).abs() - (half.y - r);
            // Fully covered spans can skip all the per-pixel distance math.
            let inset = if dy > 0. { r } else { 0. };
            let left = ((pos.x + inset).ceil() as usize).clamp(x0, x1);
            let right = ((end.x - inset).floor() as usize).clamp(x0, x1);
            let edge = |row: &mut [Pixel], start: usize, stop: usize| {
                for (i, dst) in row[start..stop].iter_mut().enumerate() {
                    let dx = ((start + i) as f32 + 0.5 - centre.x).abs() - (half.x - r);
                    let dist = if dx > 0. && dy > 0. {
                        (dx * dx + dy * dy).sqrt()
                    } else {
                        dx.max(dy)
                    };
                    blend(dst, color, ((r + 0.5 - dist) * 255. + 0.5) as u8);
                }
            };
            if left < right && dy <= r - 0.5 {
                edge(row, x0, left);
                row[left..right].fill(color);
                edge(row, right, x1);
            } else {
                edge(row, x0, x1);
            }
        }
    }

    pub fn circle(&mut self, center: Vec2, radius: f32, rgb: u32) {
        self.rect(
            center - Vec2::splat(radius),
            Vec2::splat(radius * 2.),
            radius,
            rgb,
        );
    }

    pub fn wire(&mut self, from: Vec2, to: Vec2, thickness: f32, rgb: u32) {
        if thickness <= 0. || !from.is_finite() || !to.is_finite() {
            return;
        }
        if from == to {
            self.circle(from, thickness * 0.5, rgb);
            return;
        }
        let d = to - from;
        // Both tangents point right, including when an input sits behind the output.
        let reach = if d.x >= 0. {
            (0.46 * d.x + 0.1 * d.y.abs())
                .min(0.8 * d.x)
                .clamp(16., 240.)
        } else {
            (56. - 0.4 * d.x + 0.25 * d.y.abs()).min(280.)
        };
        let handle = Vec2::X * reach;
        self.mask.resize(self.width * self.height, 0);
        self.curve(
            [from, from + handle, to - handle, to],
            thickness * 0.5 + 0.5,
            0,
        );
        let pixels = self.rgba.as_chunks_mut::<4>().0;
        let color = opaque(rgb);
        for i in self.touched.drain(..) {
            blend(&mut pixels[i], color, self.mask[i]);
            self.mask[i] = 0;
        }
    }

    fn curve(&mut self, [a, b, c, d]: [Vec2; 4], r: f32, depth: u8) {
        let lo = a.min(b).min(c).min(d) - Vec2::splat(r);
        let hi = a.max(b).max(c).max(d) + Vec2::splat(r);
        if hi.x <= 0. || hi.y <= 0. || lo.x >= self.width as f32 || lo.y >= self.height as f32 {
            return;
        }
        // Subdivide in screen space until each capsule has a small footprint
        // and the cubic's deviation from the chord is subpixel.
        let curvature = (a - 2. * b + c)
            .length_squared()
            .max((b - 2. * c + d).length_squared());
        if depth < 14 && ((a - d).length_squared() > 196. || curvature > 0.04) {
            let ab = (a + b) * 0.5;
            let bc = (b + c) * 0.5;
            let cd = (c + d) * 0.5;
            let abc = (ab + bc) * 0.5;
            let bcd = (bc + cd) * 0.5;
            let mid = (abc + bcd) * 0.5;
            self.curve([a, ab, abc, mid], r, depth + 1);
            self.curve([mid, bcd, cd, d], r, depth + 1);
            return;
        }
        let dir = d - a;
        let inv_len2 = dir.length_squared().max(1e-12).recip();
        for y in lo.y.floor() as usize..(hi.y.ceil() as usize).min(self.height) {
            for x in lo.x.floor() as usize..(hi.x.ceil() as usize).min(self.width) {
                let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a;
                let t = (q.dot(dir) * inv_len2).clamp(0., 1.);
                let dist2 = (q - dir * t).length_squared();
                if dist2 >= r * r {
                    continue;
                }
                let i = y * self.width + x;
                let alpha = ((r - dist2.sqrt()) * 255. + 0.5) as u8;
                if alpha > self.mask[i] {
                    if self.mask[i] == 0 {
                        self.touched.push(i);
                    }
                    self.mask[i] = alpha;
                }
            }
        }
    }

    pub fn text(
        &mut self,
        pos: Vec2,
        size: f32,
        strong: bool,
        rgb: u32,
        label: &str,
        max_width: f32,
    ) {
        if size <= 0.
            || max_width <= 0.
            || pos.x >= self.width as f32
            || pos.y >= self.height as f32
            || pos.x + max_width <= 0.
        {
            return;
        }
        let face = &FONTS[strong as usize];
        // CSS specifies pixels per em. ab_glyph instead wants ascent minus descent.
        let scale = size * face.height_unscaled() / face.units_per_em().unwrap();
        let font = face.as_scaled(scale);
        if pos.y + scale <= 0. {
            return;
        }
        let baseline = (pos.y + font.ascent()).round() as i32;
        let mut glyphs = Vec::with_capacity(label.len().min(64));
        let mut width = 0.;
        let mut previous = None;
        for ch in label.chars() {
            let id = font.glyph_id(ch);
            let x = width + previous.map_or(0., |prev| font.kern(prev, id));
            let next = x + font.h_advance(id);
            if next > max_width {
                let dots = font.glyph_id('…');
                let available = max_width - font.h_advance(dots);
                if available < 0. {
                    return;
                }
                while width > available {
                    let Some((_, _, before)) = glyphs.pop() else {
                        break;
                    };
                    width = before;
                }
                glyphs.push((dots, width, width));
                break;
            }
            glyphs.push((id, x, width));
            width = next;
            previous = Some(id);
        }
        let color = opaque(rgb);
        let pixels = self.rgba.as_chunks_mut::<4>().0;
        let right = ((pos.x + max_width).ceil() as usize).min(self.width);
        for (id, x, _) in glyphs {
            // Retain fractional spacing without re-rasterizing every occurrence.
            let origin = ((pos.x + x) * 4.).round() as i32;
            let fraction = origin.rem_euclid(4) as u8;
            let key = (strong, size.to_bits(), id, fraction);
            let mask = self.glyphs.entry(key).or_insert_with(|| {
                let glyph = id.with_scale_and_position(scale, point(fraction as f32 * 0.25, 0.));
                let mut mask = Vec::new();
                if let Some(outline) = face.outline_glyph(glyph) {
                    let lo = outline.px_bounds().min;
                    outline.draw(|x, y, a| {
                        if a > 0. {
                            mask.push((
                                x as i32 + lo.x as i32,
                                y as i32 + lo.y as i32,
                                (255. * a + 0.5) as u8,
                            ));
                        }
                    });
                }
                mask
            });
            for &(dx, dy, alpha) in mask.iter() {
                let x = (origin.div_euclid(4) + dx) as usize;
                let y = (baseline + dy) as usize;
                if x < right && y < self.height {
                    blend(&mut pixels[y * self.width + x], color, alpha);
                }
            }
        }
    }
}
