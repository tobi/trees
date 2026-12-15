//! CPU ring impostors for generated models. The same view volume is used at
//! every azimuth so the foot of the trunk stays fixed through a full rotation.
//!
//! To reconstruct a point in metres from local tile UVs and linear depth D,
//! use the per-frame basis and shared dimensions in metadata.json:
//! `pivot + span * ((u - 0.5) * right + (0.5 - v) * up) + depthSpan * (0.5 - D) * direction`.
//! UVs start at the upper left. The direction points from pivot toward camera.
use bevy_math::{Vec2, Vec3, Vec4};
use serde_json::{Value, json};
use std::f32::consts::TAU;
use treegen_core::bark::{Bark, SIZE};
use treegen_core::{
    Model, Surface,
    leaf::{self, Leaf},
    preview::LeafTexture,
};

const COLS: usize = 4;
const PAD: usize = 3;
const SS: usize = 2;
const ALPHA_CUTOFF: f32 = 0.01;

/// All channels use row-major, top-left image order. Use the albedo alpha
/// as a mask for every auxiliary map, including depth.
pub struct Atlas {
    pub width: usize,
    pub height: usize,
    /// Unlit sRGB and straight alpha, four bytes per pixel.
    pub rgba: Vec<u8>,
    /// Object-space unit normals encoded as linear RGB8.
    pub normals: Vec<u8>,
    /// Orthographic depth, near 0 and far 255.
    pub depth: Vec<u8>,
    /// Perceptual roughness, linear grayscale.
    pub roughness: Vec<u8>,
    pub metadata: Value,
}

impl Atlas {
    /// Encode standard PNGs and a self-contained description of the cameras.
    pub fn files(&self) -> Vec<(&'static str, Vec<u8>)> {
        use png::ColorType::{Grayscale, Rgb, Rgba};
        let encode = |color, pixels: &[u8]| {
            let mut data = Vec::new();
            let mut encoder = png::Encoder::new(&mut data, self.width as u32, self.height as u32);
            encoder.set_compression(png::Compression::Fast);
            encoder.set_color(color);
            encoder.set_depth(png::BitDepth::Eight);
            if color == Rgba {
                encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            }
            let mut writer = encoder.write_header().expect("valid in-memory PNG header");
            writer
                .write_image_data(pixels)
                .expect("complete atlas buffer");
            writer.finish().expect("in-memory PNG output");
            data
        };
        let coverage: Vec<_> = self.rgba.chunks_exact(4).map(|p| p[3]).collect();
        vec![
            ("albedo.png", encode(Rgba, &self.rgba)),
            ("normals.png", encode(Rgb, &self.normals)),
            ("depth.png", encode(Grayscale, &self.depth)),
            ("roughness.png", encode(Grayscale, &self.roughness)),
            ("coverage.png", encode(Grayscale, &coverage)),
            (
                "metadata.json",
                serde_json::to_vec_pretty(&self.metadata).unwrap(),
            ),
        ]
    }
}

struct Volume {
    pivot: Vec3,
    span: f32,
    depth_span: f32,
}

// At fixed elevation each vertex traces a circle around Y relative to the
// camera. The extrema over this circle give conservative bounds for all views
// without a separate fit pass per frame.
fn volume(model: &Model, tile: usize, elevation: f32) -> Volume {
    let (bottom, top) = model.bounds();
    let pivot = Vec3::Y * (0.5 * (bottom.y + top.y));
    let (sin, cos) = elevation.abs().sin_cos();
    let mut half_span = 0.0001_f32;
    let mut half_depth = 0.0001_f32;
    for (_, part) in model.parts() {
        for &[x, y, z] in &part.positions {
            let h = (y - pivot.y).abs();
            let r = (x * x + z * z).sqrt();
            half_span = half_span.max(r).max(h * cos + r * sin);
            half_depth = half_depth.max(r * cos + h * sin);
        }
    }
    Volume {
        pivot,
        span: 2.0 * half_span * tile as f32 / (tile - PAD * 2) as f32,
        depth_span: 2.0 * half_depth,
    }
}

struct View {
    right: Vec3,
    up: Vec3,
    direction: Vec3,
}

impl View {
    fn new(azimuth: f32, elevation: f32) -> Self {
        let (sa, ca) = azimuth.sin_cos();
        let (se, ce) = elevation.sin_cos();
        let right = Vec3::new(ca, 0., -sa);
        let direction = Vec3::new(sa * ce, se, ca * ce);
        Self {
            right,
            up: direction.cross(right),
            direction,
        }
    }
}

// Record the nearest face, barycentrics and filtered linear leaf multiplier.
// Reusing the cutout sample keeps the final maps in agreement at every edge.
// At 2x supersampling a 512 px view uses 20 MiB for these hits.
#[derive(Clone, Copy)]
struct Hit {
    z: f32,
    face: u32,
    tint: [u8; 3],
    s: f32,
    t: f32,
}
const EMPTY: Hit = Hit {
    z: f32::NEG_INFINITY,
    face: 0,
    tint: [255; 3],
    s: 0.,
    t: 0.,
};

fn capture(
    part: &Surface,
    layer: u32,
    screen: &[Vec3],
    samples: &mut [Hit],
    res: usize,
    leaf: Option<&LeafTexture>,
) {
    for (face, tri) in part.indices.chunks_exact(3).enumerate() {
        let [i, j, k] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        let (a, b, c) = (screen[i], screen[j], screen[k]);
        let u = b - a;
        let v = c - a;
        let det = u.x * v.y - v.x * u.y;
        if det.abs() < 1e-7 {
            continue;
        }
        let inv = det.recip();
        let (alpha, beta, gamma) = (part.colors[i][3], part.colors[j][3], part.colors[k][3]);
        let lo = a.min(b).min(c);
        let hi = a.max(b).max(c);
        let x0 = lo.x.ceil() as usize;
        let x1 = (hi.x as usize).min(res - 1);
        let y0 = lo.y.ceil() as usize;
        let y1 = (hi.y as usize).min(res - 1);
        if x0 > x1 || y0 > y1 {
            continue;
        }
        let sampler = leaf.map(|tile| {
            tile.triangle([i, j, k].map(|index| Vec2::from(part.uv[index])), u, v, inv)
        });
        for y in y0..=y1 {
            let dy = y as f32 - a.y;
            for x in x0..=x1 {
                let dx = x as f32 - a.x;
                let s = (dx * v.y - dy * v.x) * inv;
                let t = (dy * u.x - dx * u.y) * inv;
                if s < 0. || t < 0. || s + t > 1. {
                    continue;
                }
                let z = a.z + s * u.z + t * v.z;
                let hit = &mut samples[y * res + x];
                if z > hit.z && alpha + s * (beta - alpha) + t * (gamma - alpha) >= ALPHA_CUTOFF {
                    // Reject clear pixels before updating depth. A hole must
                    // reveal whatever is behind it in all five exported maps.
                    let tint = if let Some(tile) = &sampler {
                        let texel = tile.sample(s, t);
                        if texel.w < leaf::CUTOFF {
                            continue;
                        }
                        texel.truncate().to_array().map(byte)
                    } else {
                        [255; 3]
                    };
                    *hit = Hit {
                        z,
                        tint,
                        face: (face as u32) * 2 + layer,
                        s,
                        t,
                    };
                }
            }
        }
    }
}

fn byte(x: f32) -> u8 {
    (x.clamp(0., 1.) * 255. + 0.5) as u8
}

// Reuse the same 12-bit linear to sRGB lookup across every tile. This keeps
// the encoder's power function out of the WebAssembly pixel loop.
fn srgb_table() -> [u8; 4096] {
    std::array::from_fn(|i| {
        let x = i as f32 / 4095.;
        byte(if x <= 0.0031308 {
            12.92 * x
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        })
    })
}

// Decode once per atlas. Like a repeating sRGB texture sampler, interpolate
// neighbouring texels in linear space and wrap both sides of each seam.
struct BarkTile(Vec<Vec3>);
impl BarkTile {
    fn new(bark: Bark) -> Self {
        let linear: [f32; 256] = std::array::from_fn(|i| {
            let x = i as f32 / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        });
        Self(
            bark.rgba()
                .chunks_exact(4)
                .map(|p| {
                    Vec3::new(
                        linear[p[0] as usize],
                        linear[p[1] as usize],
                        linear[p[2] as usize],
                    )
                })
                .collect(),
        )
    }
    fn sample(&self, uv: Vec2) -> Vec3 {
        let coord = uv * SIZE as f32 - Vec2::splat(0.5);
        let base = coord.floor();
        let f = coord - base;
        let x = (base.x as i32).rem_euclid(SIZE as i32) as usize;
        let y = (base.y as i32).rem_euclid(SIZE as i32) as usize;
        let row = |j: usize| self.0[j * SIZE + x].lerp(self.0[j * SIZE + (x + 1) % SIZE], f.x);
        row(y).lerp(row((y + 1) % SIZE), f.y)
    }
}

fn resolve(
    atlas: &mut Atlas,
    frame: usize,
    view: &View,
    model: &Model,
    samples: &[Hit],
    srgb: &[u8; 4096],
    bark: Option<&BarkTile>,
) {
    let tile = atlas.width / COLS;
    let res = tile * SS;
    let origin = (frame / COLS * atlas.width + frame % COLS) * tile;
    let parts = [&model.wood, &model.foliage];
    for y in 0..tile {
        for x in 0..tile {
            let mut color = Vec3::ZERO;
            let mut coverage = 0.;
            let mut nearest = EMPTY;
            for sy in 0..SS {
                let offset = (y * SS + sy) * res + x * SS;
                for &hit in &samples[offset..offset + SS] {
                    if !hit.z.is_finite() {
                        continue;
                    }
                    let part = parts[(hit.face & 1) as usize];
                    let base = (hit.face >> 1) as usize * 3;
                    let c = |i: usize| Vec4::from(part.colors[part.indices[base + i] as usize]);
                    let rgba = c(0) * (1. - hit.s - hit.t) + c(1) * hit.s + c(2) * hit.t;
                    let alpha = rgba.w.clamp(0., 1.);
                    let mut albedo = rgba.truncate();
                    if hit.face & 1 == 1 {
                        albedo *= Vec3::from(hit.tint.map(|v| v as f32 / 255.));
                    }
                    if hit.face & 1 == 0
                        && let Some(tile) = bark
                    {
                        let uv = |i: usize| Vec2::from(part.uv[part.indices[base + i] as usize]);
                        albedo *= tile
                            .sample(uv(0) * (1. - hit.s - hit.t) + uv(1) * hit.s + uv(2) * hit.t);
                    }
                    color += albedo * alpha;
                    coverage += alpha;
                    if hit.z > nearest.z {
                        nearest = hit;
                    }
                }
            }
            if coverage <= 0. {
                continue;
            }
            let index = origin + y * atlas.width + x;
            let rgb = (color / coverage)
                .to_array()
                .map(|v| srgb[(v.clamp(0., 1.) * 4095. + 0.5) as usize]);
            atlas.rgba[index * 4..index * 4 + 3].copy_from_slice(&rgb);
            atlas.rgba[index * 4 + 3] = byte(coverage / (SS * SS) as f32);
            // Use one coherent surface at silhouette boundaries. Averaging depth
            // across separate layers would introduce nonexistent floating faces.
            let part = parts[(nearest.face & 1) as usize];
            let base = (nearest.face >> 1) as usize * 3;
            let n = |i: usize| Vec3::from(part.normals[part.indices[base + i] as usize]);
            let mut normal =
                (n(0) * (1. - nearest.s - nearest.t) + n(1) * nearest.s + n(2) * nearest.t)
                    .normalize_or(view.direction);
            if normal.dot(view.direction) < 0. {
                normal = -normal;
            }
            let encoded = normal.to_array().map(|f| byte(f * 0.5 + 0.5));
            atlas.normals[index * 3..index * 3 + 3].copy_from_slice(&encoded);
            atlas.depth[index] = byte(0.5 - nearest.z);
            atlas.roughness[index] = byte(part.material.roughness.unwrap_or(0.7));
        }
    }
}

// Extend visible RGB by one texel into the transparent area around each
// silhouette. Linear sampling then fades only the coverage at the outline.
// The padded capture never touches a tile boundary.
fn dilate_albedo(atlas: &mut Atlas) {
    let stride = atlas.width * 4;
    let rgba = &mut atlas.rgba;
    for y in 1..atlas.height - 1 {
        for x in 1..atlas.width - 1 {
            let i = y * stride + 4 * x;
            if rgba[i + 3] != 0 {
                continue;
            }
            let mut best = i;
            for j in [
                i - 4,
                i + 4,
                i - stride,
                i + stride,
                i - stride - 4,
                i - stride + 4,
                i + stride - 4,
                i + stride + 4,
            ] {
                if rgba[j + 3] > rgba[best + 3] {
                    best = j;
                }
            }
            if best != i {
                rgba.copy_within(best..best + 3, i);
            }
        }
    }
}

/// Bake 4, 8 or 16 evenly spaced azimuths in four columns, with tile sizes of
/// 128, 256 or 512 px. Other counts and sizes round up to the next preset
/// within these limits. Elevation is in radians, clamped to ±85 degrees.
/// Angle zero looks toward the trunk from positive Z, rotating toward positive X.
/// Supply a generated model with matching position, normal and colour buffers.
/// Roughness comes from material overrides and defaults to 0.7.
pub fn bake(model: &Model, frames: usize, size: usize, elevation: f32) -> Atlas {
    bake_impl(model, frames, size, elevation, None, None)
}

/// Apply repeating bark and masked, veined foliage when the recipe supports
/// them. Surfaces without UVs retain their original vertex colours.
pub fn bake_textured(
    model: &Model,
    frames: usize,
    size: usize,
    elevation: f32,
    recipe: &Value,
) -> Atlas {
    let bark =
        if !model.wood.indices.is_empty() && model.wood.uv.len() == model.wood.positions.len() {
            Bark::from_recipe(recipe).map(BarkTile::new)
        } else {
            None
        };
    let leaf = if !model.foliage.indices.is_empty()
        && model.foliage.uv.len() == model.foliage.positions.len()
    {
        Leaf::from_recipe(recipe).map(LeafTexture::new)
    } else {
        None
    };
    bake_impl(model, frames, size, elevation, bark.as_ref(), leaf.as_ref())
}

fn bake_impl(
    model: &Model,
    frames: usize,
    size: usize,
    elevation: f32,
    bark: Option<&BarkTile>,
    leaf: Option<&LeafTexture>,
) -> Atlas {
    let frames = frames.clamp(4, 16).next_power_of_two();
    let size = size.clamp(128, 512).next_power_of_two();
    let limit = 85_f32.to_radians();
    let elevation = if elevation.is_finite() {
        elevation.clamp(-limit, limit)
    } else {
        0.
    };
    let volume = volume(model, size, elevation);
    let width = COLS * size;
    let height = frames / COLS * size;
    let count = width * height;
    let mut atlas = Atlas {
        width,
        height,
        rgba: vec![0; count * 4],
        normals: vec![0; count * 3],
        depth: vec![255; count],
        roughness: vec![0; count],
        metadata: Value::Null,
    };
    let res = size * SS;
    let scale = res as f32 / volume.span;
    let center = (res - 1) as f32 * 0.5;
    let mut samples = vec![EMPTY; res * res];
    let mut projected = Vec::new();
    let mut views = Vec::with_capacity(frames);
    let srgb = srgb_table();
    for frame in 0..frames {
        let azimuth = TAU * frame as f32 / frames as f32;
        let view = View::new(azimuth, elevation);
        samples.fill(EMPTY);
        for (layer, (_, part)) in model.parts().iter().enumerate() {
            projected.clear();
            projected.extend(part.positions.iter().map(|&position| {
                let p = Vec3::from(position) - volume.pivot;
                Vec3::new(
                    center + p.dot(view.right) * scale,
                    center - p.dot(view.up) * scale,
                    p.dot(view.direction) / volume.depth_span,
                )
            }));
            capture(
                part,
                layer as u32,
                &projected,
                &mut samples,
                res,
                if layer == 1 { leaf } else { None },
            );
        }
        resolve(&mut atlas, frame, &view, model, &samples, &srgb, bark);
        let x = frame % COLS * size;
        let y = frame / COLS * size;
        views.push(json!({
            "index":frame, "azimuth":azimuth, "elevation":elevation,
            "direction":view.direction.to_array(), "right":view.right.to_array(), "up":view.up.to_array(),
            "rect":[x,y,size,size],
            "uvMin":[x as f32 / width as f32,y as f32 / height as f32],
            "uvMax":[(x+size) as f32 / width as f32,(y+size) as f32 / height as f32]
        }));
    }
    dilate_albedo(&mut atlas);
    atlas.metadata = json!({
        "version":1,"system":"ring","projection":"orthographic",
        "width":width,"height":height,"columns":COLS,"rows":frames/COLS,"frameCount":frames,
        "tileSize":size,"padding":PAD,"supersample":SS,"alphaCutoff":ALPHA_CUTOFF,
        "origin":"top-left","rectFormat":"x,y,width,height","angleUnits":"radians","lengthUnits":"metres",
        "elevation":elevation,"pivot":volume.pivot.to_array(),"span":volume.span,"depthSpan":volume.depth_span,
        "groundUv":[0.5,0.5+volume.pivot.y*elevation.cos()/volume.span],
        "reconstruction":"pivot + span * ((u - 0.5) * right + (0.5 - v) * up) + depthSpan * (0.5 - D) * direction",
        "sampling":"Use tile-local UV coordinates and normalized depth D. Direction points toward the camera. Ignore pixels with zero coverage.",
        "channels":{
            "albedo.png":"sRGB RGB, straight alpha coverage",
            "coverage.png":"linear R8 coverage",
            "depth.png":"linear R8 orthographic depth, near 0 and far 1",
            "normals.png":"linear RGB8 object normal, normalize(rgb * 2 - 1)",
            "roughness.png":"linear R8 perceptual roughness, default 0.7"
        },
        "frames":views
    });
    if leaf.is_some() {
        atlas.metadata["leafAlphaCutoff"] = json!(leaf::CUTOFF);
    }
    atlas
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn card(z: f32, color: [f32; 4], roughness: f32) -> Surface {
        let mut surface = Surface {
            positions: vec![[-1., 0., z], [1., 0., z], [1., 2., z], [-1., 2., z]],
            normals: vec![[0., 0., 1.]; 4],
            colors: vec![color; 4],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        surface.material.roughness = Some(roughness);
        surface
    }

    #[test]
    fn opposing_views_resolve_the_front_surface_and_depth() {
        let mut model = Model {
            wood: card(0.5, [1., 0., 0., 1.], 0.8),
            foliage: card(-0.5, [0., 0., 1., 1.], 0.2),
        };
        let atlas = bake(&model, 4, 128, 0.);
        let front = 64 * atlas.width + 64;
        let back = front + 2 * 128;
        assert_eq!(&atlas.rgba[4 * front..4 * front + 4], &[255, 0, 0, 255]);
        assert_eq!(&atlas.rgba[4 * back..4 * back + 4], &[0, 0, 255, 255]);
        assert_eq!(atlas.roughness[front], 204);
        assert_eq!(atlas.roughness[back], 51);
        assert_eq!(atlas.normals[front * 3 + 2], 255);
        assert_eq!(atlas.normals[back * 3 + 2], 0);
        let span = atlas.metadata["depthSpan"].as_f64().unwrap();
        let z = span * (0.5 - f64::from(atlas.depth[front]) / 255.);
        assert!((z - 0.5).abs() < span / 255.);
        // The alpha test must precede depth writes.
        model.wood.colors.fill([1., 0., 0., 0.]);
        let cutout = bake(&model, 4, 128, 0.);
        assert_eq!(&cutout.rgba[4 * front..4 * front + 4], &[0, 0, 255, 255]);
    }

    #[test]
    fn ring_shares_ground_alignment_and_respects_gutters() {
        let model = treegen_core::generate(&treegen_core::catalog()[0].recipe, 2);
        let atlas = bake(&model, 8, 128, 0.1);
        assert_eq!((atlas.width, atlas.height), (512, 256));
        assert_eq!(
            atlas.metadata["frames"][4]["rect"],
            json!([0, 128, 128, 128])
        );
        let anchor = atlas.metadata["groundUv"][1].as_f64().unwrap();
        let pivot_y = atlas.metadata["pivot"][1].as_f64().unwrap();
        let span = atlas.metadata["span"].as_f64().unwrap();
        for camera in atlas.metadata["frames"].as_array().unwrap() {
            let up_y = camera["up"][1].as_f64().unwrap();
            assert!((anchor - 0.5 - pivot_y * up_y / span).abs() < 1e-6);
            let left = camera["rect"][0].as_u64().unwrap() as usize;
            let top = camera["rect"][1].as_u64().unwrap() as usize;
            let mut covered = 0;
            for y in 0..128 {
                for x in 0..128 {
                    let alpha = atlas.rgba[((top + y) * atlas.width + left + x) * 4 + 3];
                    if alpha > 0 {
                        assert!((PAD..128 - PAD).contains(&x));
                        assert!((PAD..128 - PAD).contains(&y));
                        covered += 1;
                    }
                }
            }
            assert!(covered > 100);
        }
    }

    #[test]
    fn encoded_maps_match_raw_buffers() {
        let model = Model {
            wood: card(0., [0.5, 0., 0., 0.5], 0.5),
            ..Default::default()
        };
        let atlas = bake(&model, 4, 128, 0.);
        let outputs = atlas.files();
        let mask: Vec<_> = atlas.rgba.chunks_exact(4).map(|c| c[3]).collect();
        assert_eq!(outputs.len(), 6);
        for (name, bytes) in outputs {
            let expected = match name {
                "albedo.png" => &atlas.rgba,
                "normals.png" => &atlas.normals,
                "roughness.png" => &atlas.roughness,
                "depth.png" => &atlas.depth,
                "coverage.png" => &mask,
                "metadata.json" => {
                    let meta: Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(meta["frames"].as_array().unwrap().len(), 4);
                    continue;
                }
                _ => panic!("unexpected file {name}"),
            };
            let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
            let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut decoded).unwrap();
            assert_eq!((info.width, info.height), (512, 128));
            assert!(decoded == *expected);
        }
    }

    #[test]
    fn bark_repeats_and_only_modifies_visible_wood_albedo() {
        let mut model = Model {
            wood: card(0.5, [1.; 4], 0.8),
            foliage: card(-0.5, [1.; 4], 0.2),
        };
        model.wood.uv = vec![[0., 0.], [2., 0.], [2., 2.], [0., 2.]];
        let recipe = json!({"species":"English Oak","barkDetail":1.0});
        let tile = BarkTile::new(Bark::from_recipe(&recipe).unwrap());
        let uv = Vec2::new(-0.25, 0.125);
        assert_eq!(tile.sample(uv), tile.sample(uv + Vec2::new(1., -2.)));
        assert_eq!(tile.sample(Vec2::ZERO), tile.sample(Vec2::ONE));

        let flat = bake(&model, 4, 128, 0.);
        let textured = bake_textured(&model, 4, 128, 0., &recipe);
        let front = 4 * (flat.width * 64 + 64);
        let back = front + 4 * 2 * 128;
        assert!(
            (front - 4 * 40..front + 4 * 40)
                .step_by(4)
                .any(|i| textured.rgba[i] < flat.rgba[i])
        );
        assert_eq!(&textured.rgba[back..back + 4], &flat.rgba[back..back + 4]);
        assert!(textured.normals == flat.normals && textured.depth == flat.depth);
        assert!(
            textured
                .rgba
                .chunks_exact(4)
                .zip(flat.rgba.chunks_exact(4))
                .all(|(a, b)| a[3] == b[3])
        );
        let disabled = json!({"species":"English Oak","barkDetail":0.0});
        assert!(bake_textured(&model, 4, 128, 0., &disabled).rgba == flat.rgba);
    }

    #[test]
    fn leaf_mask_uses_the_same_nearest_visible_surface_in_every_map() {
        let mut model = Model {
            wood: card(-0.5, [1., 0., 0., 1.], 0.8),
            foliage: card(0.5, [0., 1., 0., 1.], 0.2),
        };
        model.foliage.uv = vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        model.foliage.normals.fill([0.6, 0., 0.8]);
        let recipe = &treegen_core::preset_by_name("English Oak").unwrap().recipe;
        let atlas = bake_textured(&model, 4, 128, 0., recipe);
        let mut wood = 0;
        let mut leaves = 0;
        for y in 14..114 {
            for x in 14..114 {
                let i = y * atlas.width + x;
                let [r, g, _, a] = std::array::from_fn(|c| atlas.rgba[i * 4 + c]);
                assert_eq!(a, 255);
                if r > 0 && g == 0 {
                    wood += 1;
                    assert_eq!(atlas.roughness[i], 204);
                    assert_eq!(atlas.normals[i * 3 + 2], 255);
                    assert!(atlas.depth[i] > 127);
                } else if g > 0 && r == 0 {
                    leaves += 1;
                    assert_eq!(atlas.roughness[i], 51);
                    assert!((229..=230).contains(&atlas.normals[i * 3 + 2]));
                    assert!(atlas.depth[i] < 127);
                }
            }
        }
        assert!(wood > 250 && leaves > 250);
    }

    #[test]
    fn transparent_borders_keep_colour_without_changing_coverage() {
        let model = Model {
            wood: card(0., [0., 1., 0., 1.], 0.4),
            ..Default::default()
        };
        let atlas = bake(&model, 4, 128, 0.);
        let row = &atlas.rgba[64 * atlas.width * 4..][..128 * 4];
        let first = row.chunks_exact(4).position(|p| p[3] != 0).unwrap();
        assert!(first >= 2);
        assert_eq!(&row[(first - 1) * 4..first * 4], &[0, 255, 0, 0]);
        assert_eq!(&row[(first - 2) * 4..(first - 1) * 4], &[0, 0, 0, 0]);
    }

    #[test]
    fn empty_input_is_transparent_and_finite() {
        let atlas = bake(&Model::default(), 0, 0, f32::NAN);
        assert_eq!(atlas.metadata["elevation"], json!(0.));
        assert!(atlas.rgba.iter().all(|&v| v == 0));
        assert!(atlas.metadata["span"].as_f64().unwrap() > 0.);
    }
}
