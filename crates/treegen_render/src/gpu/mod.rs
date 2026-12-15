//! GPU driven vegetation for Bevy. Recipes are walked once to construct
//! compact ring, shoot and blade records. A render-world compute pass expands the
//! records into persistent indexed meshes. Per-view compute writes instance
//! streams and indirect arguments, with no readback in the frame loop.
use bevy::{
    prelude::*,
    render::{
        RenderApp,
        extract_resource::{ExtractResource, ExtractResourcePlugin},
        renderer::{RenderAdapter, RenderDevice},
    },
};
use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use treegen_core::plan::{self, Plan};
const VERTEX_BYTES: usize = 24;
mod fields;
mod graph;
mod maps;
mod renderer;

/// A plant represented by a GPU group instead of individual Mesh3d children.
#[derive(Component)]
pub struct GpuManaged;

/// World coordinates, uniform scale and yaw, pre-rotated once at placement.
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Placement {
    pose: [f32; 4],
    axis: [f32; 4],
}
impl Placement {
    pub fn new(position: Vec3, yaw: f32, scale: f32) -> Self {
        let (s, c) = yaw.sin_cos();
        Self {
            pose: position.extend(scale).to_array(),
            axis: [c, s, 1., 0.],
        }
    }
}

/// One immutable prototype with either a single mesh or three meshes and a
/// GPU-baked impostor. Cloning the Arc shares the recipe and compact upload.
pub struct Group {
    prototype: Arc<Prototype>,
    placements: Vec<Placement>,
}

// Keep the identity and build timer of the immutable prototype independent
// of the placement list. A pending timing callback can outlive a layout edit.
struct Prototype {
    recipe: Value,
    plans: Vec<Plan>,
    style: Option<graph::Style>,
    build_ms: AtomicU32,
}
impl Group {
    pub fn fixed(recipe: &Value, lod: u8, placements: Vec<Placement>) -> Option<Arc<Self>> {
        Self::build(recipe, &[lod.min(2)], placements)
    }
    pub fn adaptive(recipe: &Value, placements: Vec<Placement>) -> Option<Arc<Self>> {
        Self::build(recipe, &[0, 1, 2], placements)
    }
    /// Replace this group's placements while sharing its compact plans.
    /// The render world reuses resident meshes, baked maps and impostors when
    /// the replacement is present in the next scene extraction.
    pub fn with_placements(&self, placements: Vec<Placement>) -> Option<Arc<Self>> {
        Self::valid(&placements).then(|| {
            Arc::new(Self {
                prototype: self.prototype.clone(),
                placements,
            })
        })
    }

    fn valid(placements: &[Placement]) -> bool {
        (1..=500_000).contains(&placements.len())
            && placements.iter().all(|p| {
                p.pose[3] > 0. && p.pose.iter().chain(p.axis.iter()).all(|x| x.is_finite())
            })
    }

    fn build(recipe: &Value, levels: &[u8], placements: Vec<Placement>) -> Option<Arc<Self>> {
        if !Self::valid(&placements) {
            return None;
        }
        // The shape plan is shared with the default material. Graph stages
        // run after expansion, across the resident buffer itself.
        let mut base;
        let (geometry, style) = if recipe["shader"].is_null() || recipe["shader"] == false {
            (recipe, None)
        } else {
            let style = graph::Style::new(&recipe["shader"])?;
            base = recipe.clone();
            base["shader"] = Value::Null;
            (&base, Some(style))
        };
        let plans = levels
            .iter()
            .map(|&l| plan::build(geometry, l))
            .collect::<Option<Vec<_>>>()?;
        // Keep all storage bindings within WebGPU's guaranteed 128 MiB limit.
        if plans.iter().any(|p| {
            p.vertices == 0
                || p.workgroups == 0
                || p.workgroups > 65535
                || p.vertices > 4_194_304
                || p.wood_indices + p.leaf_indices > 33_554_432
                || p.data.len() > 8_388_608
        }) {
            return None;
        }
        Some(Arc::new(Self {
            prototype: Arc::new(Prototype {
                recipe: recipe.clone(),
                plans,
                style,
                build_ms: AtomicU32::new(0),
            }),
            placements,
        }))
    }
    pub fn plan(&self) -> &Plan {
        &self.prototype.plans[0]
    }
    pub fn len(&self) -> usize {
        self.placements.len()
    }
    pub fn is_empty(&self) -> bool {
        self.placements.is_empty()
    }
    pub fn upload_bytes(&self) -> usize {
        self.prototype
            .plans
            .iter()
            .map(|p| p.data.len() * 16)
            .sum::<usize>()
            + std::mem::size_of_val(self.placements.as_slice())
    }
    pub fn mesh_bytes(&self) -> usize {
        self.prototype
            .plans
            .iter()
            .map(|p| {
                p.vertices as usize * VERTEX_BYTES + (p.wood_indices + p.leaf_indices) as usize * 4
            })
            .sum()
    }
}

#[derive(Resource, Clone, ExtractResource)]
pub struct GpuScene {
    pub supported: bool,
    pub enabled: bool,
    pub groups: Vec<Arc<Group>>,
    /// World direction from a surface toward the sun.
    pub sun: Vec3,
    pub wind: f32,
    pub track: bool,
    /// Earlier adaptive LOD transitions and world-anchored trackside shadows.
    pub racing: bool,
    /// Optional radius of the analytic demo circuit. Leave unset in a game.
    pub demo_circuit: Option<f32>,
}
impl Default for GpuScene {
    fn default() -> Self {
        Self {
            supported: false,
            enabled: true,
            groups: vec![],
            sun: Vec3::new(-5., 6., 4.).normalize(),
            wind: 0.18,
            track: false,
            racing: false,
            demo_circuit: None,
        }
    }
}

impl GpuScene {
    /// Sum of each resident group's most recent GPU expansion and bake time.
    /// Results arrive asynchronously on devices that allow encoder timestamps.
    pub fn gpu_build_ms(&self) -> Option<f64> {
        if !self.enabled || !self.supported || self.groups.is_empty() {
            return None;
        }
        self.groups.iter().try_fold(0.0, |sum, g| {
            let ms = f32::from_bits(g.prototype.build_ms.load(Ordering::Relaxed));
            (ms > 0.).then_some(sum + f64::from(ms))
        })
    }
}

pub struct GpuVegetationPlugin;
impl Plugin for GpuVegetationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GpuScene>()
            .add_plugins(ExtractResourcePlugin::<GpuScene>::default());
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            renderer::install(render);
        }
    }
    fn finish(&self, app: &mut App) {
        let world = app.world_mut();
        let (Some(device), Some(adapter)) = (
            world.get_resource::<RenderDevice>(),
            world.get_resource::<RenderAdapter>(),
        ) else {
            return;
        };
        let d = device.limits();
        let required =
            wgpu::DownlevelFlags::COMPUTE_SHADERS | wgpu::DownlevelFlags::INDIRECT_EXECUTION;
        let supported = d.max_storage_buffers_per_shader_stage >= 3
            && d.max_storage_buffer_binding_size >= 128 * 1024 * 1024
            && d.max_compute_invocations_per_workgroup >= 128
            && adapter
                .get_downlevel_capabilities()
                .flags
                .contains(required);
        #[cfg(not(target_arch = "wasm32"))]
        let supported = supported && std::env::var("TREEGEN_BACKEND").as_deref() != Ok("legacy");
        world.resource_mut::<GpuScene>().supported = supported;
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod validation;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod placement_tests {
    use super::*;

    #[test]
    fn replant_retains_the_plan_and_pending_timings() {
        let oak = &treegen_core::preset_by_name("English Oak").unwrap().recipe;
        let place = Placement::new(Vec3::ZERO, 0., 1.);
        let single = Group::fixed(oak, 2, vec![place]).unwrap();
        let pending = Arc::downgrade(&single.prototype);
        let pair = single.with_placements(vec![place; 2]).unwrap();
        assert!(std::ptr::eq(single.plan(), pair.plan()));
        assert_eq!(
            pair.upload_bytes(),
            single.upload_bytes() + size_of::<Placement>()
        );
        assert_eq!(single.len(), 1);
        assert!(pair.with_placements(vec![]).is_none());
        assert!(
            pair.with_placements(vec![Placement::new(Vec3::ZERO, 0., -1.)])
                .is_none()
        );
        assert!(
            pair.with_placements(vec![Placement::new(Vec3::NAN, 0., 1.)])
                .is_none()
        );
        drop(single);
        let scene = GpuScene {
            supported: true,
            groups: vec![pair],
            ..default()
        };
        assert_eq!(scene.gpu_build_ms(), None);
        pending
            .upgrade()
            .unwrap()
            .build_ms
            .store(1.25f32.to_bits(), Ordering::Relaxed);
        assert_eq!(scene.gpu_build_ms(), Some(1.25));
    }

    #[test]
    #[ignore = "manual CPU comparison of a placement-only edit with a full group rebuild"]
    fn placement_benchmark() {
        use std::{hint::black_box, time::Instant};
        let recipe = treegen_core::resolve(serde_json::json!({
            "species":"English Oak","branches":13,"forks":5,"density":0.9
        }))
        .unwrap();
        let row = |step: usize| {
            (0..224)
                .map(|i| {
                    let x = (i + step) as f32;
                    Placement::new(Vec3::new(x, 0., 0.), x * 0.13, 1.)
                })
                .collect()
        };
        fn median(mut samples: Vec<f64>) -> f64 {
            samples.sort_unstable_by(f64::total_cmp);
            samples[samples.len() / 2]
        }
        for adaptive in [false, true] {
            let build = |poses| {
                if adaptive {
                    Group::adaptive(&recipe, poses)
                } else {
                    Group::fixed(&recipe, 2, poses)
                }
            };
            let group = build(row(0)).unwrap();
            let mut rebuild = vec![];
            let mut replant = vec![];
            for step in 1..=21 {
                let start = Instant::now();
                let fresh = black_box(build(row(step)).unwrap());
                rebuild.push(start.elapsed().as_secs_f64() * 1e6);
                let start = Instant::now();
                let moved = black_box(group.with_placements(row(step)).unwrap());
                replant.push(start.elapsed().as_secs_f64() * 1e6);
                assert_eq!(fresh.upload_bytes(), moved.upload_bytes());
                assert_eq!(fresh.mesh_bytes(), moved.mesh_bytes());
                assert!(std::ptr::eq(group.plan(), moved.plan()));
            }
            let mode = if adaptive { "adaptive" } else { "fixed LOD 2" };
            let a = median(rebuild);
            let b = median(replant);
            println!(
                "English Oak {mode}, 224 placements, 21 CPU samples. Median full plan {a:.3} us, placement update {b:.3} us, {:.1}x. Excludes GPU processing and frame time.",
                a / b
            );
        }
    }
}
