//! A translucent studio floor for specimens and a seeded moss and earth forest turntable.
use crate::Editor;
use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    transform::TransformSystems,
};
use treegen_core::num;
use treegen_forest::{Forest, trail_phase, trail_section};
use treegen_render::forest::Grove;

#[derive(Component)]
pub(crate) struct Ground;

pub(super) struct SoilPlugin;
impl Plugin for SoilPlugin {
    fn build(&self, app: &mut App) {
        // Grove insertion and removal are deferred commands from Update.
        app.add_systems(PostUpdate, sync_floor.before(TransformSystems::Propagate));
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    seed: u32,
    trees: usize,
    mix: usize,
    grouping: f32,
    trail: bool,
}

#[derive(Default)]
struct Floor {
    map: Option<(Layout, Handle<Image>)>,
    studio: Option<Handle<Image>>,
    turntable: Option<Transform>,
    forest_active: bool,
}

fn sync_floor(
    editor: Res<Editor>,
    ground: Single<(&MeshMaterial3d<StandardMaterial>, &mut Transform), With<Ground>>,
    groves: Query<&Grove>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut floor: Local<Floor>,
) {
    let (material, mut transform) = ground.into_inner();
    let handle = &material.0;
    let Ok(Grove(forest)) = groves.single() else {
        if floor.turntable.is_none()
            && let Some(m) = materials.get_mut(handle)
        {
            floor.turntable = Some(*transform);
            floor.forest_active = false;
            let texture = floor
                .studio
                .get_or_insert_with(|| images.add(studio_floor()));
            m.base_color = Color::WHITE;
            m.base_color_texture = Some(texture.clone());
            m.alpha_mode = AlphaMode::Blend;
            // Flatten the cylinder's barrel into the underside of its cap.
            // The surface remains lit so it receives real directional shadows.
            transform.scale = Vec3::new(RADIUS / DISK, 0.001, RADIUS / DISK);
            transform.translation.y = -0.003;
        }
        return;
    };

    // Spacing scales the whole plan, so normalized locations are independent
    // of spacing. Growth and understorey never move the primary stems.
    let p = &editor.p;
    let layout = Layout {
        seed: forest.prototypes[0]["seed"].as_u64().unwrap_or(734) as u32,
        trees: num(p, "trees", 24.).round().clamp(5., 100.) as usize,
        mix: num(p, "mix", 3.).round().clamp(1., 5.) as usize,
        grouping: num(p, "grouping", 0.8).clamp(0., 1.),
        trail: p["trail"].as_bool().unwrap_or(true),
    };
    if floor.map.as_ref().is_none_or(|(last, _)| *last != layout) {
        let spacing = num(p, "spacing", 11.).clamp(0.5, 64.);
        let image = paint(forest, layout, spacing);
        if let Some((last, id)) = &mut floor.map
            && let Some(prev) = images.get_mut(&*id)
        {
            *last = layout;
            *prev = image;
        } else {
            floor.map = Some((layout, images.add(image)));
        }
    }
    if !floor.forest_active
        && let Some(m) = materials.get_mut(handle)
    {
        if let Some(original) = floor.turntable.take() {
            *transform = original;
        }
        floor.forest_active = true;
        m.base_color = Color::WHITE;
        m.base_color_texture = floor.map.as_ref().map(|(_, id)| id.clone());
        m.alpha_mode = AlphaMode::Opaque;
    }
}

const RADIUS: f32 = 16.;
const STUDIO_SIDE: usize = 1024;

// In studio units the trunk is at (0, 0) and grid lines are a metre apart.
// Precompute both axes once. The soft perimeter falls fully transparent
// before reaching the circular cap, even with bilinear interpolation.
fn studio_floor() -> Image {
    let mut pixels = Vec::with_capacity((STUDIO_SIDE * STUDIO_SIDE * 4 - 1) * 4 / 3);
    let mut side = STUDIO_SIDE;
    // Integrate each grid line over its texel footprint at every mip. This
    // prevents the grid from flickering at grazing angles and extreme zoom.
    while side > 0 {
        let dx = 2. * RADIUS / side as f32;
        let axis: Vec<_> = (0..side)
            .map(|i| {
                let pos = (i as f32 + 0.5) * dx - RADIUS;
                let d = (pos - pos.round()).abs();
                let line = if dx >= 1. {
                    0.03
                } else {
                    ((0.5 * dx - d + 0.015) / dx).clamp(0., 1.)
                };
                (pos * pos, line)
            })
            .collect();
        for &(z2, row) in &axis {
            for &(x2, col) in &axis {
                let r2 = x2 + z2;
                let contact = smooth(1. - r2 / 1.24);
                let penumbra = smooth(1. - r2 / 6.25);
                let edge = smooth((234. - r2) / 206.);
                let grid = (row + col - row * col) * smooth(1. - r2 / 187.);
                let shade = 1. - 0.48 * contact - 0.15 * penumbra;
                let base = (150. - 26. * grid) * shade;
                let opacity = (0.54 + 0.23 * contact + 0.06 * penumbra) * edge;
                pixels.extend_from_slice(&[
                    base.round() as u8,
                    (base + 5. * shade).round() as u8,
                    (base + 2. * shade).round() as u8,
                    (255. * opacity).round() as u8,
                ]);
            }
        }
        side /= 2;
    }
    let mut map = Image::new_uninit(
        Extent3d {
            width: STUDIO_SIDE as u32,
            height: STUDIO_SIDE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    map.sampler = ImageSampler::linear();
    map.texture_descriptor.mip_level_count = STUDIO_SIDE.ilog2() + 1;
    map.data = Some(pixels);
    map
}

const SIDE: usize = 512;
const DISK: f32 = 7.4;
const GROVE: f32 = 6.9;

fn speck(x: i32, y: i32, seed: u32) -> f32 {
    let mut n = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ seed;
    n = (n ^ (n >> 16)).wrapping_mul(0x7feb_352d);
    n = (n ^ (n >> 15)).wrapping_mul(0x846c_a68b);
    ((n ^ (n >> 16)) >> 8) as f32 / 8_388_608. - 1.
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn noise(p: Vec2, seed: u32) -> f32 {
    let cell = p.floor();
    let f = p - cell;
    let x = cell.x as i32;
    let y = cell.y as i32;
    let tx = smooth(f.x);
    let ty = smooth(f.y);
    let row = |j| speck(x, j, seed) * (1. - tx) + speck(x + 1, j, seed) * tx;
    row(y) * (1. - ty) + row(y + 1) * ty
}

fn paint(forest: &Forest, layout: Layout, spacing: f32) -> Image {
    let phase = trail_phase(layout.seed);
    let per_metre = SIDE as f32 * 0.5 * GROVE / (DISK * forest.radius);
    let mid = (SIDE as f32 - 1.) * 0.5;
    let mut shade = vec![1_f32; SIDE * SIDE];
    // Soft contact shadows only around actual trunks. Paint small local
    // footprints instead of testing every tree against every pixel.
    for stem in forest.instances.iter().take(layout.trees) {
        let cx = mid + stem.position[0] * per_metre;
        let cy = mid - stem.position[2] * per_metre;
        let r = (spacing * per_metre * 0.44 * stem.scale).min(46.);
        for y in (cy - r) as usize..=(cy + r).min(SIDE as f32 - 1.) as usize {
            for x in (cx - r) as usize..=(cx + r).min(SIDE as f32 - 1.) as usize {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)) / (r * r);
                shade[y * SIDE + x] *= 1. - 0.18 * smooth(1. - d) - 0.26 * smooth(1. - d * 14.);
            }
        }
    }

    let mut rgba = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        // Bevy cylinder cap UVs run towards +X and -Z.
        let z = (mid - y as f32) / per_metre;
        let (center, half) = trail_section(phase, forest.radius, spacing, z);
        for x in 0..SIDE {
            let p = Vec2::new(x as f32, y as f32);
            let broad = noise(p / 57., layout.seed);
            let patch = noise(p / 19., layout.seed ^ 1997);
            let tuft = noise(p / 4.6, layout.seed ^ 4051);
            let grain = speck(x as i32, y as i32, layout.seed ^ 1729);
            let moss = smooth(0.51 + broad * 0.54 + patch * 0.32 + tuft * 0.19);
            let mut color = Vec3::new(66., 86., 57.).lerp(Vec3::new(117., 128., 72.), moss);
            let grit = tuft * 7. + grain * 10.;
            color += Vec3::splat(grit);
            if layout.trail {
                let distance = (((p.x - mid) / per_metre - center) / half).abs();
                let edge = 0.95 + patch * 0.1 + tuft * 0.12 + grain * 0.09;
                let worn = smooth((edge - distance) * 2.7);
                let clay =
                    Vec3::new(160., 133., 92.) + Vec3::splat(grit + patch * 8. - distance * 14.);
                color = color.lerp(clay, worn);
            }
            let rgb = color * shade[y * SIDE + x];
            rgba.extend([rgb.x as u8, rgb.y as u8, rgb.z as u8, 255]);
        }
    }
    let mut map = Image::new(
        Extent3d {
            width: SIDE as u32,
            height: SIDE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    map.sampler = ImageSampler::linear();
    map
}
