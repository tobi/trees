//! GPU driven vegetation for Bevy. Recipes are walked once to construct
//! compact ring and blade records. A render-world compute pass expands the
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
    recipe: Value,
    placements: Vec<Placement>,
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
    fn build(recipe: &Value, levels: &[u8], placements: Vec<Placement>) -> Option<Arc<Self>> {
        if placements.is_empty()
            || placements.len() > 500_000
            || placements.iter().any(|p| {
                p.pose[3] <= 0. || p.pose.iter().chain(p.axis.iter()).any(|x| !x.is_finite())
            })
        {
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
            recipe: recipe.clone(),
            placements,
            plans,
            style,
            build_ms: AtomicU32::new(0),
        }))
    }
    pub fn plan(&self) -> &Plan {
        &self.plans[0]
    }
    pub fn len(&self) -> usize {
        self.placements.len()
    }
    pub fn is_empty(&self) -> bool {
        self.placements.is_empty()
    }
    pub fn upload_bytes(&self) -> usize {
        self.plans.iter().map(|p| p.data.len() * 16).sum::<usize>() + self.len() * 32
    }
    pub fn mesh_bytes(&self) -> usize {
        self.plans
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
            let ms = f32::from_bits(g.build_ms.load(Ordering::Relaxed));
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
