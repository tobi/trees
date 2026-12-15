//! Instantiate plants in a Bevy scene. Equal recipe/LOD pairs share mesh and
//! material handles. The cache bounds unused assets without evicting live trees.
pub mod age;
pub mod bench;
pub mod forest;
pub mod gpu;
pub mod impostor;
pub mod metrics;
pub mod timing;
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    platform::time::Instant,
    prelude::*,
};
pub use metrics::{PartCost, PlantCost};
use serde_json::Value;
use std::{collections::VecDeque, mem::size_of_val};
use treegen_core::{Surface, generate, num};
mod bark;

#[derive(Component)]
#[require(Transform, Visibility)]
pub struct Plant {
    pub recipe: Value,
    pub lod: u8,
}
impl Plant {
    pub fn new(recipe: Value, lod: u8) -> Self {
        Self {
            recipe,
            lod: lod.min(2),
        }
    }
}

#[derive(Component)]
struct Generated(&'static str);
/// Commands that affect the current frame's meshes should run before this set.
#[derive(SystemSet, Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct PlantRenderSet;
pub struct TreePlugin;
impl Plugin for TreePlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "wind.wgsl");
        app.add_plugins((
            MaterialPlugin::<PlantMaterial>::default(),
            age::GrowthPlugin,
        ))
        .init_resource::<PlantCache>()
        .init_resource::<Wind>()
        .add_systems(Update, (rebuild, breeze).chain().in_set(PlantRenderSet));
    }
}

/// Move the four vertex buffers and index buffer into a Bevy mesh.
pub fn into_mesh(s: Surface) -> Mesh {
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, s.positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, s.normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, s.colors)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, s.uv)
    .with_inserted_indices(Indices::U32(s.indices))
}
pub trait SurfaceMesh {
    fn mesh(&self) -> Mesh;
}
impl SurfaceMesh for Surface {
    fn mesh(&self) -> Mesh {
        into_mesh(self.clone())
    }
}

#[derive(Clone)]
struct Part {
    name: &'static str,
    mesh: Handle<Mesh>,
    material: Handle<PlantMaterial>,
}
struct Cached {
    recipe: Value,
    lod: u8,
    bytes: usize,
    parts: Vec<Part>,
    cost: PlantCost,
}

/// Least recently used entries are released first. The budget counts CPU
/// geometry bytes. Bevy also holds references for any plants in the scene.
#[derive(Resource)]
pub struct PlantCache {
    entries: VecDeque<Cached>,
    tiles: bark::Tiles,
    bytes: usize,
    pub budget: usize,
    pub hits: u64,
    pub misses: u64,
}
impl Default for PlantCache {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            tiles: default(),
            bytes: 0,
            budget: if cfg!(target_arch = "wasm32") {
                24 << 20
            } else {
                96 << 20
            },
            hits: 0,
            misses: 0,
        }
    }
}
impl PlantCache {
    pub fn clear(&mut self) {
        self.entries.clear();
        self.tiles.clear();
        self.bytes = 0;
    }
    pub fn resident_bytes(&self) -> usize {
        self.bytes
    }
    fn get_or_build(
        &mut self,
        plant: &Plant,
        meshes: &mut Assets<Mesh>,
        mats: &mut Assets<PlantMaterial>,
        images: &mut Assets<Image>,
        wind: f32,
    ) -> (Vec<Part>, PlantCost) {
        let request = Instant::now();
        let lod = plant.lod.min(2);
        if let Some(i) = self
            .entries
            .iter()
            .position(|c| c.lod == lod && c.recipe == plant.recipe)
        {
            let found = self.entries.remove(i).unwrap();
            let parts = found.parts.clone();
            let mut cost = found.cost.clone();
            self.entries.push_front(found);
            self.hits += 1;
            cost.cached = true;
            cost.lookup_ms = request.elapsed().as_secs_f64() * 1000.;
            return (parts, cost);
        }
        self.misses += 1;
        let p = &plant.recipe;
        let start = Instant::now();
        let m = generate(p, lod);
        let mut cost = PlantCost {
            generation_ms: start.elapsed().as_secs_f64() * 1000.,
            parts: Vec::with_capacity(2),
            ..default()
        };
        let mut parts = Vec::with_capacity(2);
        let mut bytes = 0;
        for (name, s) in [("Bark", m.wood), ("Leaves", m.foliage)] {
            if s.indices.is_empty() {
                continue;
            }
            let leaf = name == "Leaves";
            let vertices = s.positions.len();
            let triangles = s.indices.len() / 3;
            let mesh_bytes = size_of_val(s.positions.as_slice())
                + size_of_val(s.normals.as_slice())
                + size_of_val(s.colors.as_slice())
                + size_of_val(s.uv.as_slice())
                + size_of_val(s.indices.as_slice());
            bytes += mesh_bytes;
            let base_color_texture = self.tiles.handle(p, leaf, images);
            let texture = base_color_texture.as_ref().map(Handle::id);
            let texture_bytes = texture
                .and_then(|id| images.get(id))
                .and_then(|image| image.data.as_ref())
                .map_or(0, Vec::len);
            let cutout = leaf && base_color_texture.is_some();
            let base = StandardMaterial {
                base_color_texture,
                // Backlighting is strongest on thin broadleaves. It does
                // not require the screen-space refraction pass.
                diffuse_transmission: if cutout {
                    num(p, "transmission", 1.).clamp(0., 2.) * 0.23
                } else {
                    0.
                },
                reflectance: if cutout { 0.29 } else { 0.43 },
                unlit: s.material.unlit,
                alpha_mode: if s.material.blend {
                    AlphaMode::Blend
                } else if cutout {
                    AlphaMode::Mask(treegen_core::leaf::CUTOFF)
                } else {
                    AlphaMode::Opaque
                },
                metallic: s.material.metallic.unwrap_or(0.),
                perceptual_roughness: s.material.roughness.unwrap_or_else(|| {
                    num(p, if leaf { "leafRoughness" } else { "roughness" }, 0.7).clamp(0.09, 1.)
                }),
                cull_mode: None,
                double_sided: true,
                ..default()
            };
            let extension = WindShader {
                parameters: Vec4::new(
                    num(p, "height", 10.).clamp(0.005, 150.),
                    wind,
                    if leaf { 1. } else { 0. },
                    0.,
                ),
            };
            let mesh = meshes.add(into_mesh(s));
            cost.parts.push(PartCost {
                mesh: mesh.id(),
                texture,
                vertices,
                triangles,
                mesh_bytes,
                texture_bytes,
            });
            parts.push(Part {
                name,
                mesh,
                material: mats.add(ExtendedMaterial { base, extension }),
            });
        }
        cost.prepare_ms = start.elapsed().as_secs_f64() * 1000.;
        if bytes <= self.budget && self.budget > 0 {
            while self.entries.len() >= 32 || self.bytes + bytes > self.budget {
                self.bytes -= self.entries.pop_back().unwrap().bytes;
            }
            self.bytes += bytes;
            self.entries.push_front(Cached {
                recipe: p.clone(),
                lod,
                bytes,
                parts: parts.clone(),
                cost: cost.clone(),
            });
        }
        cost.lookup_ms = request.elapsed().as_secs_f64() * 1000.;
        (parts, cost)
    }
}
fn rebuild(
    mut cmds: Commands,
    plants: Query<(Entity, &Plant, Option<&Children>), (Changed<Plant>, Without<gpu::GpuManaged>)>,
    other: Query<(Entity, &Plant, Option<&Children>), Without<gpu::GpuManaged>>,
    managed: Query<(Entity, Option<&Children>), Added<gpu::GpuManaged>>,
    mut restored: RemovedComponents<gpu::GpuManaged>,
    generated: Query<&Generated>,
    mut removed: RemovedComponents<Plant>,
    former: Query<Option<&Children>, Without<Plant>>,
    mut meshes: ResMut<Assets<Mesh>>,
    wind: Res<Wind>,
    mut mats: ResMut<Assets<PlantMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut cache: ResMut<PlantCache>,
) {
    // Losing Plant must not leave a ghost render, or affect other children.
    for root in removed.read() {
        let Ok(children) = former.get(root) else {
            continue;
        };
        cmds.entity(root).remove::<PlantCost>();
        if let Some(children) = children {
            for child in children.iter().filter(|id| generated.contains(*id)) {
                cmds.entity(child).despawn();
            }
        }
    }
    for (id, children) in &managed {
        cmds.entity(id).remove::<PlantCost>();
        for child in children
            .into_iter()
            .flat_map(|c| c.iter())
            .filter(|id| generated.contains(*id))
        {
            cmds.entity(child).despawn();
        }
    }
    // Changed<Plant> already includes new roots. A GPU marker removal
    // can also restore a mesh without any change to the recipe.
    let restored = restored
        .read()
        .filter(|&id| !plants.contains(id))
        .filter_map(|id| other.get(id).ok());
    for (id, plant, children) in plants.iter().chain(restored) {
        let (mut next, cost) =
            cache.get_or_build(plant, &mut meshes, &mut mats, &mut images, wind.0);
        cmds.entity(id).insert(cost);
        // Keep material/mesh entities stable during playback, LOD and recipe
        // changes. Bounds must be recomputed for a different mesh.
        for child in children.into_iter().flat_map(|c| c.iter()) {
            let Ok(kind) = generated.get(child) else {
                continue;
            };
            if let Some(i) = next.iter().position(|part| part.name == kind.0) {
                let part = next.swap_remove(i);
                cmds.entity(child)
                    .remove::<bevy::camera::primitives::Aabb>()
                    .insert((Mesh3d(part.mesh), MeshMaterial3d(part.material)));
            } else {
                cmds.entity(child).despawn();
            }
        }
        for part in next {
            cmds.entity(id).with_child((
                Generated(part.name),
                Name::new(part.name),
                Mesh3d(part.mesh),
                MeshMaterial3d(part.material),
            ));
        }
    }
}
use bevy::{
    pbr::{ExtendedMaterial, MaterialExtension},
    render::render_resource::AsBindGroup,
    shader::ShaderRef,
};
#[derive(Asset, AsBindGroup, Reflect, Clone, Debug)]
struct WindShader {
    #[uniform(100)]
    parameters: Vec4,
}
impl MaterialExtension for WindShader {
    fn vertex_shader() -> ShaderRef {
        "embedded://treegen_render/wind.wgsl".into()
    }
}
type PlantMaterial = ExtendedMaterial<StandardMaterial, WindShader>;
#[derive(Resource, Default)]
pub struct Wind(pub f32);
fn breeze(wind: Res<Wind>, mut materials: ResMut<Assets<PlantMaterial>>) {
    if wind.is_changed() {
        for (_, mat) in materials.iter_mut() {
            mat.extension.parameters.y = wind.0;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuilding_keeps_mesh_entities_and_removal_keeps_user_children() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<PlantMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Wind>()
            .init_resource::<PlantCache>()
            .add_systems(Update, rebuild);
        let plant = app
            .world_mut()
            .spawn(Plant::new(treegen_core::catalog()[0].recipe.clone(), 2))
            .id();
        let custom = app.world_mut().spawn(ChildOf(plant)).id();
        app.update();
        let children = |app: &App| {
            app.world()
                .get::<Children>(plant)
                .unwrap()
                .iter()
                .collect::<Vec<_>>()
        };
        let initial = children(&app);
        assert_eq!(initial.len(), 3);
        app.world_mut().get_mut::<Plant>(plant).unwrap().recipe["seed"] = 17.into();
        app.update();
        assert_eq!(children(&app), initial);
        app.world_mut().entity_mut(plant).remove::<Plant>();
        app.update();
        assert_eq!(children(&app), [custom]);
    }

    #[test]
    fn material_outputs_reach_the_cached_bevy_assets() {
        let mut recipe = treegen_core::catalog()[0].recipe.clone();
        recipe["shader"] = serde_json::json!({
            "version": 1, "output": {"unlit": true}, "leaf": [
                {"id":"amount","type":"value","params":{"value":0.25}},
                {"id":"out","type":"surface","inputs":{
                    "metallic":"amount","roughness":"amount","opacity":"amount"
                }}
            ]
        });
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<PlantMaterial>::default();
        let mut images = Assets::<Image>::default();
        let (parts, _) = PlantCache::default().get_or_build(
            &Plant::new(recipe, 2),
            &mut meshes,
            &mut materials,
            &mut images,
            0.,
        );
        let bark = &materials.get(&parts[0].material).unwrap().base;
        let leaf = &materials.get(&parts[1].material).unwrap().base;
        assert!(bark.unlit && leaf.unlit);
        let texture = images
            .get(bark.base_color_texture.as_ref().unwrap())
            .unwrap();
        assert_eq!(texture.texture_descriptor.mip_level_count, 9);
        assert!(leaf.base_color_texture.is_some());
        assert_eq!(bark.alpha_mode, AlphaMode::Opaque);
        assert_eq!(bark.metallic, 0.);
        assert_eq!(leaf.alpha_mode, AlphaMode::Blend);
        assert_eq!(leaf.perceptual_roughness, 0.25);
        assert_eq!(leaf.metallic, 0.25);
    }

    #[test]
    fn cache_reuses_assets_and_respects_bounds() {
        let mut cache = PlantCache::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<PlantMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut plant = Plant::new(treegen_core::catalog()[0].recipe.clone(), 2);
        let (a, _) = cache.get_or_build(&plant, &mut meshes, &mut materials, &mut images, 0.);
        let (b, _) = cache.get_or_build(&plant, &mut meshes, &mut materials, &mut images, 0.);
        assert_eq!((cache.hits, cache.misses), (1, 1));
        assert_eq!(a[0].mesh, b[0].mesh);
        let crown = &materials.get(&a[1].material).unwrap().base;
        assert_eq!(
            crown.alpha_mode,
            AlphaMode::Mask(treegen_core::leaf::CUTOFF)
        );
        assert!(crown.diffuse_transmission > 0.);
        assert_eq!(
            images
                .get(crown.base_color_texture.as_ref().unwrap())
                .unwrap()
                .texture_descriptor
                .mip_level_count,
            9
        );
        cache.budget = cache.bytes;
        plant.recipe["seed"] = 123.into();
        let (c, _) = cache.get_or_build(&plant, &mut meshes, &mut materials, &mut images, 0.);
        assert_ne!(a[0].mesh, c[0].mesh);
        assert_eq!(
            images.len(),
            2,
            "seed changes should reuse the same bark and leaf tiles"
        );
        assert_eq!(
            materials
                .get(&a[0].material)
                .unwrap()
                .base
                .base_color_texture,
            materials
                .get(&c[0].material)
                .unwrap()
                .base
                .base_color_texture
        );
        assert!(cache.bytes <= cache.budget);
        cache.clear();
        assert_eq!(cache.bytes, 0);
    }

    /// CPU asset preparation only. Excludes ECS spawning, GPU upload and drawing.
    /// cargo test --release -p treegen_render --lib cache_benchmark -- --ignored --nocapture
    #[test]
    #[ignore = "manual renderer cache timing"]
    fn cache_benchmark() {
        use std::{hint::black_box, time::Instant};

        const SAMPLES: usize = 31;
        const HITS: usize = 256;
        let oak = treegen_core::catalog()
            .iter()
            .find(|s| s.name == "English Oak")
            .unwrap();
        let mut plant = Plant::new(oak.recipe.clone(), 1);
        plant.recipe["seed"] = 42.into();
        let mut hits = Vec::with_capacity(SAMPLES);
        let mut misses = Vec::with_capacity(SAMPLES);
        for trial in 0..=SAMPLES {
            // Each trial starts empty, and drops its CPU assets outside the timer.
            let mut cache = PlantCache::default();
            let mut meshes = Assets::<Mesh>::default();
            let mut materials = Assets::<PlantMaterial>::default();
            let mut images = Assets::<Image>::default();
            let start = Instant::now();
            let (cold, _) =
                cache.get_or_build(&plant, &mut meshes, &mut materials, &mut images, 0.32);
            let miss = start.elapsed().as_secs_f64();

            let start = Instant::now();
            for _ in 0..HITS {
                black_box(cache.get_or_build(
                    black_box(&plant),
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    0.32,
                ));
            }
            let hit = start.elapsed().as_secs_f64() / HITS as f64;

            let (warm, _) =
                cache.get_or_build(&plant, &mut meshes, &mut materials, &mut images, 0.32);
            assert_eq!((cache.hits, cache.misses), (HITS as u64 + 1, 1));
            assert_eq!((cold.len(), warm.len()), (2, 2));
            assert_eq!((meshes.len(), materials.len()), (2, 2));
            for (a, b) in cold.iter().zip(&warm) {
                assert_eq!(a.name, b.name);
                assert_eq!(a.mesh, b.mesh);
                assert_eq!(a.material, b.material);
            }
            if trial != 0 {
                misses.push(miss);
                hits.push(hit);
            }
        }
        misses.sort_by(f64::total_cmp);
        hits.sort_by(f64::total_cmp);
        let miss = misses[SAMPLES / 2];
        let hit = hits[SAMPLES / 2];
        println!(
            "English Oak seed 42 LOD 1, {SAMPLES} samples, {HITS} hits per batch: \
             median miss {:.3} ms, median hit {:.3} us, ratio {:.1}x",
            miss * 1e3,
            hit * 1e6,
            miss / hit,
        );
    }
}
