//! Real offscreen Bevy camera targets for repeatable frame comparisons.
//! The CPU-only preview benchmark is deliberately separate.
use super::timing::Timing;
use super::vegetation::PlanCosts;
use super::*;
#[cfg(not(target_arch = "wasm32"))]
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use bevy::{camera::RenderTarget, render::render_resource::TextureFormat};
use std::collections::HashSet;
use treegen_render::{
    bench::{self, Report},
    forest::GroveMember,
};
const WARMUP: usize = 8;
const FRAMES: usize = 48;
const SAMPLES: usize = 3;
const SIZES: [(u32, u32); 3] = [(1280, 720), (1920, 1080), (2560, 1440)];

pub(super) struct ProfilerPlugin;
impl Plugin for ProfilerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Profiler>()
            .add_message::<Cmd>()
            .add_systems(Startup, identify_renderer)
            .add_systems(
                Update,
                (
                    controls.after(apply).before(modes::sync_scene),
                    targets.after(modes::sync_scene).before(animate),
                    measure_assets.after(PlantRenderSet).after(apply),
                ),
            )
            .add_systems(PostUpdate, cpu_test);
    }
}

#[derive(Message, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Cmd {
    Scene(bool),
    Resolution(usize),
    Sweep,
    Cpu,
    Budget(u32),
    Save,
}

#[derive(Default, Clone, Copy, Debug)]
pub(super) struct Frame {
    pub frame_ms: f64,
    pub p95_ms: f64,
    pub fps: f64,
    pub gpu_ms: Option<f64>,
    pub gpu_samples: usize,
    pub vegetation_ms: Option<f64>,
    pub vegetation_samples: usize,
}
impl From<&Timing> for Frame {
    fn from(t: &Timing) -> Self {
        Self {
            frame_ms: t.frame_ms,
            p95_ms: t.p95_ms,
            fps: t.fps,
            gpu_ms: t.gpu_ms,
            gpu_samples: t.gpu_samples,
            vegetation_ms: t.vegetation_ms,
            vegetation_samples: t.vegetation_samples,
        }
    }
}
impl Frame {
    fn json(&self, size: (u32, u32), samples: usize) -> Value {
        json!({"width":size.0,"height":size.1,"frames":samples,"mean_frame_ms":self.frame_ms,
            "p95_ms":self.p95_ms,"fps":self.fps,"gpu_camera_graph_ms":self.gpu_ms,"gpu_samples":self.gpu_samples,
            "vegetation_ms":self.vegetation_ms,"vegetation_samples":self.vegetation_samples})
    }
}

#[derive(Default, Debug)]
pub(super) struct Stats {
    pub triangles: usize,
    pub vertices: usize,
    pub mesh_bytes: usize,
    pub texture_bytes: usize,
    pub instances: usize,
    pub unique_meshes: usize,
    pub parts: usize,
    pub generation_ms: f64,
    pub prepare_ms: f64,
    pub hits: usize,
    lookup_ms: f64,
    pub gpu: PlanCosts,
    pub gpu_build_ms: Option<f64>,
}

impl Stats {
    pub fn backend(&self) -> &'static str {
        if self.gpu.instances == 0 {
            "Bevy meshes"
        } else if self.gpu.instances == self.instances {
            "GPU compute"
        } else {
            "GPU + Bevy meshes"
        }
    }

    // PlantCost exists exclusively on roots handled by the normal mesh
    // renderer. Add the indirect groups once, with placement counts expanded.
    fn add_plans(&mut self, gpu: PlanCosts) {
        self.instances += gpu.instances;
        self.unique_meshes += gpu.groups;
        self.triangles += gpu.triangles;
        self.vertices += gpu.vertices;
        self.mesh_bytes += gpu.mesh_bytes;
        self.texture_bytes += gpu.texture_bytes;
        self.parts += gpu.parts;
        self.gpu = gpu;
    }

    fn from_costs<'a>(items: impl Iterator<Item = &'a PlantCost>) -> Self {
        let mut stats = Stats::default();
        let mut meshes = HashSet::new();
        let mut textures = HashSet::new();
        for cost in items {
            stats.instances += 1;
            stats.hits += cost.cached as usize;
            stats.lookup_ms += cost.lookup_ms;
            stats.parts += cost.parts.len();
            let mut new = false;
            for part in &cost.parts {
                stats.triangles += part.triangles;
                stats.vertices += part.vertices;
                if meshes.insert(part.mesh) {
                    new = true;
                    stats.mesh_bytes += part.mesh_bytes;
                }
                if part.texture.is_some_and(|id| textures.insert(id)) {
                    stats.texture_bytes += part.texture_bytes;
                }
            }
            if new || cost.parts.is_empty() {
                stats.generation_ms += cost.generation_ms;
                stats.prepare_ms += cost.prepare_ms;
            }
        }
        stats.unique_meshes = meshes.len();
        stats
    }
}

#[derive(Resource)]
pub(super) struct Profiler {
    pub target: Option<Handle<Image>>,
    pub resolution: usize,
    pub budget: u32,
    pub sweeping: bool,
    pub progress: usize,
    pub rows: [Option<Frame>; 3],
    pub cpu: bool,
    pub reports: [Option<Report>; 3],
    pub stats: Stats,
    pub adapter_label: String,
    adapter: Value,
    window_px: UVec2,
    active: Option<usize>,
    warm: usize,
    recipe: Value,
    pose: Option<[f32; 7]>,
    forest: bool,
    lod: u8,
    cpu_wait: u8,
    scene_key: Value,
    #[cfg(not(target_arch = "wasm32"))]
    task: Option<Task<Report>>,
    #[cfg(target_arch = "wasm32")]
    task: Option<bench::Incremental>,
}

impl Default for Profiler {
    fn default() -> Self {
        Self {
            target: None,
            resolution: 0,
            budget: 120,
            sweeping: false,
            progress: 0,
            rows: [None; 3],
            cpu: false,
            reports: default(),
            stats: default(),
            adapter_label: default(),
            adapter: Value::Null,
            window_px: UVec2::ZERO,
            active: None,
            warm: 0,
            recipe: Value::Null,
            pose: None,
            forest: false,
            lod: 1,
            cpu_wait: 0,
            scene_key: Value::Null,
            task: None,
        }
    }
}

fn identify_renderer(
    mut p: ResMut<Profiler>,
    info: Res<bevy::render::renderer::RenderAdapterInfo>,
) {
    let kind = format!("{:?}", info.device_type);
    let backend = format!("{:?}", info.backend);
    let name = if info.name.is_empty() {
        "Default adapter"
    } else {
        info.name.as_str()
    };
    p.adapter_label = if kind == "Cpu" {
        format!("Software rendering   ·   {backend}   ·   {name}")
    } else {
        format!("{backend}   ·   {name}")
    };
    p.adapter = json!({
        "name":name, "backend":backend, "device_type":kind, "driver":info.driver,
        "driver_info":info.driver_info, "arch":std::env::consts::ARCH, "os":std::env::consts::OS,
        "debug_assertions": cfg!(debug_assertions), "crate_version":env!("CARGO_PKG_VERSION")
    });
}

impl Profiler {
    fn stop_cpu(&mut self) {
        self.task = None;
        self.cpu = false;
    }
    fn invalidate_frames(&mut self, timing: &mut Timing) {
        self.rows = [None; 3];
        self.sweeping = false;
        self.progress = 0;
        timing.reset();
    }
    fn report(&self, e: &Editor, timing: &Timing, win: &Window) -> Value {
        let list = self.reports.iter().flatten().cloned().collect::<Vec<_>>();
        let s = &self.stats;
        let rows = self
            .rows
            .iter()
            .zip(SIZES)
            .filter_map(|(r, size)| r.map(|x| x.json(size, FRAMES)))
            .collect::<Vec<_>>();
        json!({
            "schema":"treegen-bevy-profile-v1","recipe":e.p,"scene":if self.forest {"forest"}else{"plant"},
            "lod":if self.forest{2}else{e.lod},"target_fps":self.budget,"frame_budget_ms":1000./self.budget as f64,
            "camera":{"yaw":e.yaw,"pitch":e.pitch,"zoom":e.zoom,"pan":e.pan.to_array(),"wind":e.wind,"sun":e.sun},
            "window_px":[win.physical_width(),win.physical_height()],
            "present_mode":format!("{:?}",win.present_mode),
            "renderer":self.adapter,
            "vegetation_renderer":s.backend(),
            "measurements":{"scope":"Frame time includes the 3D scene, shadows, editor UI, CPU work, presentation waits and vsync. GPU time spans all camera passes including UI and is null without native timestamps. Scene payload counts exclude the floor, editor, caches and driver allocations.",
                "warmup_frames":WARMUP,"measured_frames":FRAMES,"p95":"nearest rank","shadows":true,
                "asset_scope":"Geometry includes placements before visibility culling. Bytes count each shared mesh and texture once. Parts count surfaces. Generation, preparation, requests and cache hits measure conventional Bevy mesh assets only. See gpu_groups for indirect vegetation.",
                "vegetation_ms":"Mean GPU time per frame for vegetation culling, shadows and indirect draws. This is included in gpu_camera_graph_ms. Each GPU sample count tracks fresh timestamps. Missing timings are null.",
                "frame_capture":"Bevy camera renders to an 8-bit sRGB target at the listed dimensions. UI stays at window resolution."},
            "sweep":rows,"live":if timing.samples>0 && !self.cpu && self.active==Some(self.resolution) {Some(Frame::from(timing).json(SIZES[self.resolution],timing.samples))}else{None},
            "assets":{"instances":s.instances,"triangles":s.triangles,"vertices":s.vertices,"parts":s.parts,
                "unique_meshes":s.unique_meshes,"unique_mesh_bytes":s.mesh_bytes,"unique_texture_bytes":s.texture_bytes,
                "generation_ms":s.generation_ms,"prepare_ms":s.prepare_ms,"last_requests_ms":s.lookup_ms,"cache_hits":s.hits},
            "gpu_groups":{
                "count":s.gpu.groups, "instances":s.gpu.instances,
                "mesh_instances":s.instances - s.gpu.instances,
                "cpu_plan_ms":s.gpu.plan_ms,
                "gpu_build_ms":s.gpu_build_ms,
                "geometry_upload_bytes":s.gpu.upload_bytes,
                "last_edit":{
                    "rebuilt_groups":s.gpu.edit.rebuilt,
                    "placement_only_groups":s.gpu.edit.repositioned,
                    "geometry_upload_bytes":s.gpu.edit.upload_bytes,
                    "cpu_plan_ms":s.gpu.edit.cpu_ms
                },
                "expanded_mesh_bytes":s.gpu.mesh_bytes,
                "texture_bytes":s.gpu.texture_bytes,
                "triangles":s.gpu.triangles, "vertices":s.gpu.vertices,
                "scope":"CPU plan times cover the original compact geometry and placement preparation for each active prototype. Geometry uploads count all compact records and current placements. Last edit counts CPU group preparation and the geometry payload requested by the last group change. Unchanged groups contribute zero. Placement-only changes need only the new placement list when the prototype is still resident. Expanded geometry counts 24-byte vertices and 4-byte indices. Tile input, scratch space, draw lists and driver overhead are excluded. GPU build sums the original expansion and texture generation times for active groups. It is separate from steady-state sweeps and null when timestamps are unavailable or pending."
            },
            "single_plant_cpu":bench::summary(&self.recipe,&list,SAMPLES)
        })
    }
}

fn measure_assets(
    mut p: ResMut<Profiler>,
    t: Res<Tools>,
    mut previous: Local<Option<bool>>,
    costs: Res<PlanCosts>,
    scene: Res<treegen_render::gpu::GpuScene>,
    plants: Query<(&PlantCost, Has<GroveMember>), Or<(With<Specimen>, With<GroveMember>)>>,
    changed: Query<(), Changed<PlantCost>>,
    mut removed: RemovedComponents<PlantCost>,
) {
    let forest = t.forest();
    let gone = removed.read().count() > 0;
    if *previous != Some(forest) || gone || !changed.is_empty() || costs.is_changed() {
        *previous = Some(forest);
        p.stats = Stats::from_costs(
            plants
                .iter()
                .filter_map(|(cost, member)| (member == forest).then_some(cost)),
        );
        p.stats.add_plans(*costs);
    }
    // Timestamps can arrive several frames after plan creation. Poll just
    // the pending timings, without repeating any mesh or placement queries.
    if t.profiling()
        && p.stats.gpu.groups != 0
        && p.stats.gpu_build_ms.is_none()
        && let Some(ms) = scene.gpu_build_ms()
    {
        p.stats.gpu_build_ms = Some(ms);
    }
}

fn controls(
    mut commands: MessageReader<Cmd>,
    mut p: ResMut<Profiler>,
    mut timing: ResMut<Timing>,
    mut e: ResMut<Editor>,
    mut t: ResMut<Tools>,
    win: Single<&Window>,
) {
    if t.tab != Tab::Profile {
        p.sweeping = false;
        p.stop_cpu();
        return;
    }
    let window_px = win.resolution.physical_size();
    if p.window_px != window_px {
        p.window_px = window_px;
        p.invalidate_frames(&mut timing);
    }
    if p.scene_key != e.p {
        let recipe = modes::render_recipe(&e.p);
        if p.recipe != recipe {
            p.stop_cpu();
            p.reports = default();
            p.recipe = recipe;
        }
        p.scene_key = e.p.clone();
        p.invalidate_frames(&mut timing);
    }
    for cmd in commands.read().copied() {
        match cmd {
            Cmd::Scene(forest) => {
                if t.profile_stand != forest {
                    t.profile_stand = forest;
                    modes::fit(&mut e, if forest { Tab::Forest } else { Tab::Shape });
                }
            }
            Cmd::Budget(fps) => p.budget = fps.max(1),
            Cmd::Resolution(i) => {
                p.sweeping = false;
                p.resolution = i.min(2);
            }
            Cmd::Sweep => {
                if p.sweeping {
                    p.sweeping = false;
                } else if !p.cpu {
                    p.invalidate_frames(&mut timing);
                    p.resolution = 0;
                    p.sweeping = true;
                    p.warm = WARMUP;
                } else {
                    e.status = "Finish or stop the CPU test first".into();
                    t.notice_time = 2.;
                }
            }
            Cmd::Cpu => {
                if p.cpu {
                    p.stop_cpu();
                    timing.reset();
                } else if !p.sweeping {
                    p.cpu = true;
                    p.reports = default();
                    p.cpu_wait = 2;
                } else {
                    e.status = "Finish or stop the frame sweep first".into();
                    t.notice_time = 2.;
                }
            }
            Cmd::Save => {
                let bytes = serde_json::to_vec_pretty(&p.report(&e, &timing, &win)).unwrap();
                let path = format!("{}-profile.json", e.base);
                #[cfg(not(target_arch = "wasm32"))]
                let result = std::fs::write(&path, bytes);
                #[cfg(target_arch = "wasm32")]
                let result = web_io::save_report(&e.base, &bytes);
                e.status = if result.is_ok() {
                    format!("Saved {path}")
                } else {
                    "Could not save profile".into()
                };
                t.notice_time = 4.;
            }
        }
    }
    let pose = [e.yaw, e.pitch, e.zoom, e.pan.x, e.pan.y, e.sun, e.wind];
    if p.pose != Some(pose) || p.forest != t.forest() || p.lod != e.lod {
        p.pose = Some(pose);
        p.forest = t.forest();
        p.lod = e.lod;
        p.invalidate_frames(&mut timing);
    }
    if p.sweeping {
        if p.warm > 0 {
            p.warm -= 1;
            if p.warm == 0 {
                timing.reset();
            }
        } else {
            let n = timing.intervals();
            p.progress = (100 * n / FRAMES).min(100);
            if n >= FRAMES {
                timing.publish();
                let i = p.resolution;
                p.rows[i] = Some(Frame::from(&*timing));
                if i == 2 {
                    p.sweeping = false;
                    e.status = "Completed three render sizes".into();
                    t.notice_time = 3.;
                } else {
                    p.resolution += 1;
                    p.warm = WARMUP;
                    p.progress = 0;
                }
            }
        }
    }
}

fn targets(
    t: Res<Tools>,
    mut p: ResMut<Profiler>,
    mut target: Single<&mut Camera, With<Camera3d>>,
    mut images: ResMut<Assets<Image>>,
    mut timing: ResMut<Timing>,
) {
    let active = (t.tab == Tab::Profile).then_some(p.resolution);
    if p.active == active {
        return;
    }
    p.active = active;
    timing.reset();
    if let Some(i) = active {
        let (w, h) = SIZES[i];
        let image = images.add(Image::new_target_texture(
            w,
            h,
            TextureFormat::bevy_default(),
        ));
        target.target = RenderTarget::Image(image.clone().into());
        p.target = Some(image);
    } else {
        target.target = RenderTarget::default();
        p.target = None;
    }
}

fn cpu_test(mut profiler: ResMut<Profiler>, mut timing: ResMut<Timing>) {
    let p = &mut *profiler;
    if !p.cpu {
        return;
    }
    if p.cpu_wait > 0 {
        p.cpu_wait -= 1;
        return;
    }
    let Some(lod) = (0..3).rev().find(|&i| p.reports[i].is_none()) else {
        p.stop_cpu();
        timing.reset();
        return;
    };
    // One plant at a time. Browser builds yield to Bevy between operations.
    #[cfg(not(target_arch = "wasm32"))]
    let complete = if let Some(task) = &p.task {
        if !task.is_finished() {
            return;
        }
        block_on(p.task.take().unwrap())
    } else {
        let recipe = p.recipe.clone();
        p.task = Some(
            AsyncComputeTaskPool::get()
                .spawn(async move { bench::measure(&recipe, lod as u8, SAMPLES) }),
        );
        return;
    };
    #[cfg(target_arch = "wasm32")]
    let complete = {
        if p.task.is_none() {
            p.task = Some(bench::Incremental::new(
                p.recipe.clone(),
                lod as u8,
                SAMPLES,
            ));
        }
        let Some(done) = p.task.as_mut().unwrap().step() else {
            return;
        };
        p.task = None;
        done
    };
    p.reports[lod] = Some(complete);
    p.cpu_wait = 2;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unique_buffers_are_counted_once_across_instances() {
        let cost = PlantCost {
            generation_ms: 3.,
            prepare_ms: 4.,
            parts: vec![PartCost {
                mesh: AssetId::default(),
                texture: Some(AssetId::default()),
                vertices: 12,
                triangles: 8,
                mesh_bytes: 672,
                texture_bytes: 64,
            }],
            ..default()
        };
        let s = Stats::from_costs([&cost, &cost, &cost].into_iter());
        assert_eq!((s.instances, s.vertices, s.triangles), (3, 36, 24));
        assert_eq!(
            (s.mesh_bytes, s.texture_bytes, s.unique_meshes),
            (672, 64, 1)
        );
        assert_eq!(s.prepare_ms, 4.);
    }

    #[test]
    fn mixed_profile_separates_cpu_assets_from_indirect_gpu_costs() {
        let mut p = Profiler::default();
        p.stats.instances = 1;
        p.stats.mesh_bytes = 1024;
        p.stats.add_plans(PlanCosts {
            groups: 1,
            instances: 3,
            mesh_bytes: 4096,
            upload_bytes: 512,
            plan_ms: 0.25,
            ..default()
        });
        p.stats.gpu.edit.repositioned = 1;
        p.stats.gpu.edit.upload_bytes = 96;
        p.stats.gpu_build_ms = Some(1.75);
        let mut timing = Timing::default();
        timing.vegetation_samples = 24;
        timing.vegetation_ms = Some(0.125);
        p.rows[0] = Some(Frame::from(&timing));
        let e = Editor::new(catalog()[0].recipe.clone(), 1);
        let report = p.report(&e, &timing, &Window::default());
        assert_eq!(report["assets"]["instances"], 4);
        assert_eq!(report["assets"]["unique_mesh_bytes"], 5120);
        assert_eq!(report["gpu_groups"]["instances"], 3);
        assert_eq!(report["gpu_groups"]["mesh_instances"], 1);
        assert_eq!(report["gpu_groups"]["geometry_upload_bytes"], 512);
        assert_eq!(
            report["gpu_groups"]["last_edit"]["geometry_upload_bytes"],
            96
        );
        assert_eq!(
            report["gpu_groups"]["last_edit"]["placement_only_groups"],
            1
        );
        assert_eq!(report["gpu_groups"]["cpu_plan_ms"], 0.25);
        assert_eq!(report["gpu_groups"]["gpu_build_ms"], 1.75);
        assert_eq!(report["sweep"][0]["vegetation_ms"], 0.125);
        assert_eq!(report["sweep"][0]["vegetation_samples"], 24);
    }

    #[test]
    fn sweep_renders_three_distinct_targets_and_discards_stale_data() {
        use std::time::Duration;
        let mut app = App::new();
        let mut real = Time::<Real>::default();
        real.advance_by(Duration::from_millis(10));
        app.init_resource::<Assets<Image>>()
            .init_resource::<Profiler>()
            .insert_resource(real)
            .insert_resource(Editor::new(catalog()[0].recipe.clone(), 1))
            .insert_resource(Tools {
                tab: Tab::Profile,
                ..default()
            })
            .add_plugins(super::super::timing::TimingPlugin)
            .add_message::<Cmd>()
            .add_systems(Update, (controls, targets).chain());
        let window = app.world_mut().spawn(Window::default()).id();
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        app.update();
        app.world_mut().write_message(Cmd::Sweep);
        let mut seen = vec![];
        for _ in 0..3 * (WARMUP + FRAMES + 4) {
            app.update();
            let world = app.world();
            let p = world.resource::<Profiler>();
            let RenderTarget::Image(image) = &world.get::<Camera>(camera).unwrap().target else {
                panic!("3D camera lost its offscreen target");
            };
            let size = world
                .resource::<Assets<Image>>()
                .get(&image.handle)
                .unwrap()
                .size();
            let dimensions = (size.x, size.y);
            assert_eq!(dimensions, SIZES[p.resolution]);
            if seen.last() != Some(&dimensions) {
                seen.push(dimensions);
            }
            if !p.sweeping {
                break;
            }
        }
        assert_eq!(seen, SIZES);
        let world = app.world();
        let p = world.resource::<Profiler>();
        assert!(!p.sweeping);
        let report = p.report(
            world.resource::<Editor>(),
            world.resource::<Timing>(),
            world.get::<Window>(window).unwrap(),
        );
        assert_eq!(report["sweep"].as_array().unwrap().len(), SIZES.len());
        for row in report["sweep"].as_array().unwrap() {
            assert_eq!(row["frames"], FRAMES);
            assert_eq!(row["mean_frame_ms"], 10.);
            assert_eq!(row["p95_ms"], 10.);
            assert_eq!(row["fps"], 100.);
            assert_eq!(row["gpu_samples"], 0);
            assert!(row["gpu_camera_graph_ms"].is_null());
            assert_eq!(row["vegetation_samples"], 0);
            assert!(row["vegetation_ms"].is_null());
        }
        app.world_mut().resource_mut::<Editor>().zoom = 2.;
        app.update();
        assert!(
            app.world()
                .resource::<Profiler>()
                .rows
                .iter()
                .all(Option::is_none)
        );
        app.world_mut().resource_mut::<Tools>().tab = Tab::Shape;
        app.update();
        assert!(matches!(
            app.world().get::<Camera>(camera).unwrap().target,
            RenderTarget::Window(_)
        ));
    }
}
