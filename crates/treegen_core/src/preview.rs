//! GPU-independent previews for the catalog and interactive views.
use crate::{
    bark::{self, Bark},
    leaf::{self, Leaf},
};
use bevy_color::{Color, ColorToPacked};
use bevy_math::{Quat, Vec2, Vec3, Vec4};
use std::sync::OnceLock;

/// A reusable wood texture with repeating UVs.
pub struct BarkTexture(Texture);
impl BarkTexture {
    /// Number of packed RGBA8 bytes, including every mip level.
    pub fn byte_len(&self) -> usize {
        self.0.pixels.len()
    }

    pub fn new(bark: Bark) -> Self {
        Self(Texture::new(bark.rgba_mips(), bark::SIZE, true))
    }
}

/// A reusable leaf texture with clamp-to-edge addressing, linear-light
/// filtering of sRGB texels, and coverage-preserving alpha mips.
pub struct LeafTexture(Texture);
impl LeafTexture {
    /// Number of packed RGBA8 bytes, including every mip level.
    pub fn byte_len(&self) -> usize {
        self.0.pixels.len()
    }

    pub fn new(leaf: Leaf) -> Self {
        Self(Texture::new(leaf.rgba_mips(), leaf::SIZE, false))
    }

    /// Sample a specific mip using normalized UVs, returning linear RGBA.
    pub fn sample(&self, uv: Vec2, mip: u8) -> Vec4 {
        self.0.level(mip).sample(uv)
    }

    /// Filter a projected orthographic triangle using its UV derivatives.
    /// The two screen-space edges start at the first vertex in `uv`.
    pub fn triangle(&self, uv: [Vec2; 3], u: Vec3, v: Vec3, inv_area: f32) -> TriangleSampler<'_> {
        self.0.sampler(uv, u, v, inv_area)
    }
}

struct Texture {
    pixels: Vec<u8>,
    side: usize,
    repeat: bool,
    linear: &'static [f32; 256],
}
impl Texture {
    fn new(pixels: Vec<u8>, side: usize, repeat: bool) -> Self {
        static LINEAR: OnceLock<[f32; 256]> = OnceLock::new();
        Self {
            pixels,
            side,
            repeat,
            linear: LINEAR.get_or_init(|| {
                std::array::from_fn(|i| Color::srgb_u8(i as u8, 0, 0).to_linear().red)
            }),
        }
    }
    fn level(&self, mip: u8) -> Level<'_> {
        let side = self.side >> u32::from(mip).min(self.side.ilog2());
        let offset = (self.side * self.side - side * side) * 16 / 3;
        Level {
            pixels: &self.pixels[offset..offset + side * side * 4],
            side,
            repeat: self.repeat,
            linear: self.linear,
        }
    }
    fn sampler(&self, uv: [Vec2; 3], u: Vec3, v: Vec3, inv_area: f32) -> TriangleSampler<'_> {
        let du = uv[1] - uv[0];
        let dv = uv[2] - uv[0];
        let dx = (du * v.y - dv * u.y) * inv_area;
        let dy = (dv * u.x - du * v.x) * inv_area;
        let footprint =
            dx.length_squared().max(dy.length_squared()) * (self.side * self.side) as f32;
        // Round the power-of-two footprint to the nearest mip. The exponent
        // of twice the squared footprint gives floor(log2(rho)+0.5) directly.
        let exponent = ((2. * footprint).to_bits() >> 23).saturating_sub(127);
        let mip = (exponent / 2).min(self.side.ilog2()) as u8;
        TriangleSampler {
            level: self.level(mip),
            origin: uv[0],
            du,
            dv,
        }
    }
}

struct Level<'a> {
    pixels: &'a [u8],
    linear: &'static [f32; 256],
    side: usize,
    repeat: bool,
}

impl Level<'_> {
    fn sample(&self, uv: Vec2) -> Vec4 {
        let mask = self.side - 1;
        let uv = uv * self.side as f32 - Vec2::splat(0.5);
        let coord = if self.repeat {
            uv
        } else {
            uv.clamp(Vec2::ZERO, Vec2::splat(mask as f32))
        };
        let base = coord.floor();
        let f = coord - base;
        // At the clamped upper edge, f is exactly zero. The wrapped
        // second texel then has no weight, even in the 1 x 1 mip.
        let x = base.x as i32 as usize & mask;
        let y = base.y as i32 as usize & mask;
        let read = |x: usize, y: usize| {
            let i = 4 * ((y & mask) * self.side + (x & mask));
            let channel = |i: usize| self.linear[self.pixels[i] as usize];
            Vec4::new(
                channel(i),
                channel(i + 1),
                channel(i + 2),
                self.pixels[i + 3] as f32 / 255.,
            )
        };
        let line = |y| read(x, y).lerp(read(x + 1, y), f.x);
        line(y).lerp(line(y + 1), f.y)
    }
}

/// One mip and one affine UV interpolation per projected face.
pub struct TriangleSampler<'a> {
    level: Level<'a>,
    origin: Vec2,
    du: Vec2,
    dv: Vec2,
}
impl TriangleSampler<'_> {
    pub fn sample(&self, s: f32, t: f32) -> Vec4 {
        self.level.sample(self.origin + self.du * s + self.dv * t)
    }
}

struct Vertex {
    position: Vec3,
    light: Vec3,
}

fn rasterize(
    tri: [&Vertex; 3],
    texture: Option<(&Texture, [Vec2; 3])>,
    alpha: Option<[f32; 3]>,
    depth: &mut [f32],
    rgb: &mut [Vec3],
    res: usize,
) {
    let [a, b, c] = tri.map(|v| v.position);
    let u = b - a;
    let v = c - a;
    let area = u.x * v.y - v.x * u.y;
    if area.abs() < 1e-6 {
        return;
    }
    let lo = a.min(b).min(c);
    let hi = a.max(b).max(c);
    if hi.x < 0. || hi.y < 0. || lo.x >= res as f32 || lo.y >= res as f32 {
        return;
    }
    let x0 = lo.x.ceil() as usize;
    let y0 = lo.y.ceil() as usize;
    let x1 = (hi.x as usize).min(res - 1);
    let y1 = (hi.y as usize).min(res - 1);
    if x0 > x1 || y0 > y1 {
        return;
    }
    let inv_area = area.recip();
    let sampler = texture.map(|(tile, uv)| tile.sampler(uv, u, v, inv_area));
    for y in y0..=y1 {
        let dy = y as f32 - a.y;
        for x in x0..=x1 {
            let dx = x as f32 - a.x;
            let s = (dx * v.y - dy * v.x) * inv_area;
            let t = (dy * u.x - dx * u.y) * inv_area;
            if s < 0. || t < 0. || s + t > 1. {
                continue;
            }
            let z = a.z + s * u.z + t * v.z;
            let i = y * res + x;
            if z > depth[i] {
                // Cut out before writing depth so holes reveal lower leaves.
                if let Some([a, b, c]) = alpha
                    && a * (1. - s - t) + b * s + c * t < 0.5
                {
                    continue;
                }
                let lit = tri[0].light * (1. - s - t) + tri[1].light * s + tri[2].light * t;
                let shaded = if let Some(tile) = &sampler {
                    let texel = tile.sample(s, t);
                    if texel.w < leaf::CUTOFF {
                        continue;
                    }
                    lit * texel.truncate()
                } else {
                    lit
                };
                depth[i] = z;
                rgb[i] = shaded;
            }
        }
    }
}

/// Render a square orthographic preview, top row first, in straight-alpha sRGB.
/// Camera angles are radians. The catalog view uses yaw 0.45 and pitch 0.16.
/// Output width and height are each `size.min(1024)` pixels.
pub fn rgba(model: &crate::Model, size: usize, yaw: f32, pitch: f32) -> Vec<u8> {
    rgba_with_bark(model, size, yaw, pitch, None)
}

/// As [`rgba`], with an optional repeating bark multiplier on wood only.
/// Graph opacity is interpolated with a 0.5 cutout threshold.
pub fn rgba_with_bark(
    model: &crate::Model,
    size: usize,
    yaw: f32,
    pitch: f32,
    bark: Option<&BarkTexture>,
) -> Vec<u8> {
    rgba_with_textures(model, size, yaw, pitch, bark, None)
}

/// As [`rgba_with_bark`], with an optional leaf silhouette and vein map.
/// The cutout test runs before each depth write to reveal internal branches.
pub fn rgba_with_textures(
    model: &crate::Model,
    size: usize,
    yaw: f32,
    pitch: f32,
    bark: Option<&BarkTexture>,
    leaf: Option<&LeafTexture>,
) -> Vec<u8> {
    rgba_zoom(model, size, yaw, pitch, 1., bark, leaf)
}

/// Change the orthographic scale before rasterizing to preserve detail when
/// zooming in. Exposure and depth stay fixed in the original camera space.
pub fn rgba_zoom(
    model: &crate::Model,
    size: usize,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    bark: Option<&BarkTexture>,
    leaf: Option<&LeafTexture>,
) -> Vec<u8> {
    let zoom = if zoom.is_finite() {
        zoom.clamp(0.5, 4.)
    } else {
        1.
    };
    let size = size.min(1024);
    if size == 0 {
        return Vec::new();
    }
    // Only tiny catalog thumbnails need supersampling. Standard 128, 256,
    // 512 and 1024 px previews all use the same one-sample raster path.
    let aa = if size <= 96 { 2 } else { 1 };
    let res = size * aa;
    let view = Quat::from_rotation_x(pitch) * Quat::from_rotation_y(-yaw);
    let sun = Vec3::new(-0.55, 0.72, 0.42).normalize();
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for (_, s) in model.parts() {
        for p in &s.positions {
            let q = view * Vec3::from(*p);
            lo = lo.min(q);
            hi = hi.max(q);
        }
    }
    let extent = hi - lo;
    let span = extent.truncate().max_element();
    if !span.is_finite() || span <= 0. {
        return vec![0; size * size * 4];
    }
    let scale = (res as f32 * 0.94) / span;
    let center = (lo + hi) * 0.5;
    let mut depth = vec![f32::NEG_INFINITY; res * res];
    let mut pixels = vec![Vec3::ZERO; res * res];
    for (s, texture) in [
        (&model.wood, bark.map(|t| &t.0)),
        (&model.foliage, leaf.map(|t| &t.0)),
    ] {
        let texture = texture.filter(|_| s.uv.len() == s.positions.len());
        let points: Vec<_> = s
            .positions
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let offset = (view * Vec3::from(*p) - center) * scale;
                let mut n = view * Vec3::from(s.normals[i]);
                if n.z < 0. {
                    n = -n;
                }
                let sunlit = n.dot(sun).max(0.);
                let sky = 0.54 + 0.17 * n.y;
                let exposure =
                    1. + (0.68 * offset.y + 0.38 * offset.z - 0.38 * offset.x) / res as f32;
                let color = Vec4::from(s.colors[i]).truncate();
                Vertex {
                    position: offset * Vec3::new(zoom, -zoom, 1.)
                        + Vec3::splat((res - 1) as f32 * 0.5),
                    light: if s.material.unlit {
                        color
                    } else {
                        color * (sky + 1.14 * sunlit) * exposure.max(0.4)
                    },
                }
            })
            .collect();
        for tri in s.indices.chunks_exact(3) {
            let idx = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            rasterize(
                idx.map(|i| &points[i]),
                texture.map(|tile| (tile, idx.map(|i| Vec2::from(s.uv[i])))),
                s.material.blend.then(|| idx.map(|i| s.colors[i][3])),
                &mut depth,
                &mut pixels,
                res,
            );
        }
    }

    // Larger previews use one sample per pixel to keep orbiting responsive.
    if aa == 1 {
        let mut bytes = vec![0; size * size * 4];
        for ((pixel, z), c) in bytes.chunks_exact_mut(4).zip(depth).zip(pixels) {
            if z.is_finite() {
                pixel.copy_from_slice(&Color::linear_rgb(c.x, c.y, c.z).to_srgba().to_u8_array());
            }
        }
        return bytes;
    }
    // Resolve multisampling in linear space before converting to straight-alpha sRGB.
    let mut bytes = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let mut color = Vec3::ZERO;
            let mut coverage = 0;
            for iy in 0..aa {
                for ix in 0..aa {
                    let i = (y * aa + iy) * res + x * aa + ix;
                    if depth[i].is_finite() {
                        color += pixels[i];
                        coverage += 1;
                    }
                }
            }
            if coverage > 0 {
                let c = color / coverage as f32;
                bytes.extend(
                    Color::linear_rgba(c.x, c.y, c.z, coverage as f32 / (aa * aa) as f32)
                        .to_srgba()
                        .to_u8_array(),
                );
            } else {
                bytes.extend([0; 4]);
            }
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Model, Surface};

    fn panel(z: f32) -> Surface {
        let mut s = Surface {
            positions: vec![[-1., -1., z], [1., -1., z], [1., 1., z], [-1., 1., z]],
            normals: vec![[0., 0., 1.]; 4],
            colors: vec![[1.; 4]; 4],
            uv: vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        s.material.unlit = true;
        s
    }

    #[test]
    fn bark_repeats_and_affects_only_wood() {
        let bark = Bark::from_recipe(&serde_json::json!({"species": "English Oak"})).unwrap();
        let texture = BarkTexture::new(bark);
        assert_eq!(texture.0.pixels.len(), crate::bark::mip_offset(1) + 4);
        let sample = |uv| {
            texture
                .0
                .sampler([uv; 3], Vec3::X, Vec3::Y, 1.)
                .sample(0., 0.)
        };
        assert_eq!(sample(Vec2::new(-0.25, 1.5)), sample(Vec2::new(0.75, 0.5)));
        let mut model = Model {
            wood: panel(0.),
            ..Default::default()
        };
        let preview = |m: &Model| rgba_with_bark(m, 48, 0., 0., Some(&texture));
        assert_ne!(rgba(&model, 48, 0., 0.), preview(&model));
        model.foliage = std::mem::take(&mut model.wood);
        assert_eq!(rgba(&model, 48, 0., 0.), preview(&model));
    }

    #[test]
    fn leaf_texture_reveals_wood_and_modulates_the_blade() {
        let p = crate::preset_by_name("English Oak").unwrap();
        let texture = LeafTexture::new(Leaf::from_recipe(&p.recipe).unwrap());
        let mut model = Model {
            wood: panel(0.),
            foliage: panel(1.),
        };
        model.wood.colors.fill([1., 0., 0., 1.]);
        model.foliage.colors.fill([0., 1., 0., 1.]);
        for size in [48, 256] {
            let image = rgba_with_textures(&model, size, 0., 0., None, Some(&texture));
            let count = |test: fn(&[u8]) -> bool| image.chunks_exact(4).filter(|p| test(p)).count();
            assert!(count(|p| p[0] == 255 && p[1] == 0) > size * size / 10);
            assert!(count(|p| p[0] == 0 && p[1] > 50 && p[1] < 255) > size * size / 20);
        }
        assert_eq!(
            texture.sample(Vec2::splat(-1.), 0),
            texture.sample(Vec2::ZERO, 0)
        );
        assert_eq!(
            texture.sample(Vec2::splat(2.), 0),
            texture.sample(Vec2::ONE, 0)
        );
    }

    #[test]
    fn zoom_reprojects_without_stretching_or_changing_exposure() {
        let model = Model {
            foliage: panel(0.),
            ..Default::default()
        };
        let texture = LeafTexture::new(Leaf::from_recipe(&crate::catalog()[0].recipe).unwrap());
        let render = |n, z| rgba_zoom(&model, n, 0., 0., z, None, Some(&texture));
        assert_eq!(
            render(256, 1.),
            rgba_with_textures(&model, 256, 0., 0., None, Some(&texture))
        );
        // A zoomed 256px viewport should match the centre of a 512px render,
        // including fine vein detail and the selected mip level.
        let zoomed = render(256, 2.);
        let full = render(512, 1.);
        let mismatch = zoomed
            .chunks_exact(256 * 4)
            .enumerate()
            .map(|(y, row)| {
                let i = 4 * ((128 + y) * 512 + 128);
                row.iter()
                    .zip(&full[i..i + 256 * 4])
                    .filter(|(a, b)| a.abs_diff(**b) > 1)
                    .count()
            })
            .sum::<usize>();
        assert!(mismatch < 32, "{mismatch} channels disagree");
    }

    #[test]
    fn interpolated_cutouts_reveal_the_surface_behind_them() {
        let mut m = Model {
            wood: panel(0.),
            foliage: panel(1.),
        };
        m.wood.colors.fill([1., 0., 0., 1.]);
        m.foliage.material.blend = true;
        for (c, uv) in m.foliage.colors.iter_mut().zip(&m.foliage.uv) {
            *c = [0., 1., 0., uv[0]];
        }
        for size in [48, 256] {
            let bytes = rgba(&m, size, 0., 0.);
            let pixel = |x| (size / 2 * size + x) * 4;
            let left = pixel(size / 4);
            let right = pixel(size * 3 / 4);
            assert!(bytes[left] > 250 && bytes[left + 1] == 0);
            assert!(bytes[right] == 0 && bytes[right + 1] > 250);
        }
    }
}
