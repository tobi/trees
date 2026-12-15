//! Optional native trackside capture. Set TREEGEN_BENCH to the output JSON
//! path, TREEGEN_WARMUP to the number of discarded frames (default 12)
//! and TREEGEN_FRAMES to the number of measured intervals (default 60).
//! TREEGEN_STEP_METRES optionally advances the camera along the bend by
//! a fixed distance per recorded frame. Zero (default) holds the camera.
//! For example, 0.5 samples a 40 m/s lap at 80 views per second regardless
//! of the host frame rate. GPU pass means include a count of fresh samples.

use bevy::prelude::*;

/// Install alongside TracksidePlugin. Inactive without TREEGEN_BENCH.
pub struct TrackBenchPlugin;

impl Plugin for TrackBenchPlugin {
    fn build(&self, _app: &mut App) {
        #[cfg(not(target_arch = "wasm32"))]
        native::install(_app);
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use bevy::{
        app::AppExit,
        diagnostic::{DiagnosticPath, DiagnosticsStore},
        platform::time::Instant,
        render::renderer::RenderAdapterInfo,
        transform::TransformSystems,
    };
    use serde_json::json;
    use std::{env, fs, path::PathBuf};
    use treegen_render::{gpu::GpuScene, timing::Timing};

    const RADIUS: f32 = 240.;
    const LOOK_AHEAD: f32 = 18.;
    fn view(index: usize, step_metres: f32) -> (Vec3, Vec3) {
        // Evaluate from the sample index so there is no accumulated drift.
        let angle = (index as f64 * f64::from(step_metres) / f64::from(RADIUS))
            .rem_euclid(std::f64::consts::TAU) as f32;
        let eye = |a: f32| {
            let (s, c) = a.sin_cos();
            Vec3::new(RADIUS * s, 1.32, RADIUS * c)
        };
        (eye(angle), eye(angle + LOOK_AHEAD / RADIUS))
    }

    #[derive(Resource)]
    struct Capture {
        path: PathBuf,
        warmup: usize,
        frames: usize,
        step_metres: f32,
        ticks: usize,
        intervals: Vec<f64>,
        camera: GpuMean,
        vegetation: GpuMean,
        passes: Passes,
    }

    const CAMERA: DiagnosticPath = DiagnosticPath::const_new("render/treegen_frame/elapsed_gpu");
    const VEGETATION: DiagnosticPath =
        DiagnosticPath::const_new("render/treegen_frame/vegetation/elapsed_gpu");
    const CULLING: DiagnosticPath =
        DiagnosticPath::const_new("render/treegen_frame/vegetation/culling/elapsed_gpu");
    const SHADOWS: DiagnosticPath =
        DiagnosticPath::const_new("render/treegen_frame/vegetation/shadows/elapsed_gpu");
    const DRAWING: DiagnosticPath =
        DiagnosticPath::const_new("render/treegen_frame/vegetation/drawing/elapsed_gpu");

    #[derive(Default)]
    struct Passes {
        last: Option<Instant>,
        culling: GpuMean,
        shadows: GpuMean,
        drawing: GpuMean,
    }

    impl Passes {
        fn record(&mut self, store: &DiagnosticsStore, interval: usize) {
            let Some(camera) = store.get_measurement(&CAMERA) else {
                return;
            };
            // Match Timing's three-frame readback warm-up. The reset tick
            // discards the crossing interval and counts as the first frame.
            if self.last.replace(camera.time) == Some(camera.time)
                || interval < 3
                || !camera.value.is_finite()
                || camera.value <= 0.
            {
                return;
            }
            // Bevy assigns one Instant to a complete diagnostic batch. A
            // disabled pass leaves its old value in the diagnostics store.
            let matched = |path: &DiagnosticPath| {
                store
                    .get_measurement(path)
                    .filter(|m| m.time == camera.time && m.value.is_finite() && m.value >= 0.)
                    .map(|m| m.value)
            };
            if matched(&VEGETATION).is_some() {
                self.culling.add(matched(&CULLING), 1);
                self.shadows.add(matched(&SHADOWS), 1);
                self.drawing.add(matched(&DRAWING), 1);
            }
        }
    }

    #[derive(Default)]
    struct GpuMean {
        total: f64,
        samples: usize,
    }
    impl GpuMean {
        fn add(&mut self, mean: Option<f64>, samples: usize) {
            if let Some(mean) = mean {
                self.total += mean * samples as f64;
                self.samples += samples;
            }
        }
        fn mean(&self) -> Option<f64> {
            (self.samples > 0).then(|| self.total / self.samples as f64)
        }
    }

    fn count(key: &str, default: usize) -> usize {
        match env::var(key) {
            Ok(value) => value
                .parse()
                .unwrap_or_else(|_| panic!("{key} must be a nonnegative integer")),
            Err(_) => default,
        }
    }

    pub(super) fn install(app: &mut App) {
        let Some(path) = env::var_os("TREEGEN_BENCH").filter(|p| !p.is_empty()) else {
            return;
        };
        let frames = count("TREEGEN_FRAMES", 60);
        assert!(frames > 0, "TREEGEN_FRAMES must be positive");
        let step_metres = env::var("TREEGEN_STEP_METRES").map_or(0., |s| {
            s.parse::<f32>()
                .ok()
                .filter(|x| x.is_finite() && *x >= 0.)
                .expect("TREEGEN_STEP_METRES must be a finite nonnegative distance")
        });
        app.insert_resource(Capture {
            path: path.into(),
            warmup: count("TREEGEN_WARMUP", 12),
            frames,
            step_metres,
            ticks: 0,
            intervals: Vec::new(),
            camera: default(),
            vegetation: default(),
            passes: default(),
        })
        .add_systems(Update, prepare)
        .add_systems(PostUpdate, fix_camera.before(TransformSystems::Propagate))
        .add_systems(Last, record);
    }

    fn fix_camera(run: Res<Capture>, mut camera: Single<&mut Transform, With<Camera3d>>) {
        let (eye, target) = view(run.intervals.len(), run.step_metres);
        camera.set_if_neq(Transform::from_translation(eye).looking_at(target, Vec3::Y));
    }

    fn prepare(mut run: ResMut<Capture>, mut timing: ResMut<Timing>) {
        // PostUpdate measures the interval ending on this tick. Reset before
        // it records the final warmup interval, so it is skipped exactly once.
        if run.ticks == run.warmup {
            timing.reset();
        }
        run.ticks += 1;
    }

    fn record(
        mut run: ResMut<Capture>,
        mut timing: ResMut<Timing>,
        clock: Res<Time<Real>>,
        adapter: Res<RenderAdapterInfo>,
        scene: Res<GpuScene>,
        diagnostics: Option<Res<DiagnosticsStore>>,
        window: Single<&Window>,
        mut exit: MessageWriter<AppExit>,
    ) {
        if run.ticks <= run.warmup {
            return;
        }
        // The trackside HUD also resets the timing window during startup
        // and on visibility changes. Never mix intervals across a reset.
        if timing.intervals() == 0 {
            run.intervals.clear();
            run.camera = default();
            run.vegetation = default();
            run.passes = default();
            return;
        }
        let gpu_scene = scene.supported && !scene.groups.is_empty();
        if !gpu_scene || !scene.enabled {
            run.vegetation = default();
            run.passes = default();
        }
        let ms = clock.delta_secs_f64() * 1000.;
        if ms <= 0. || !ms.is_finite() {
            return;
        }
        run.intervals.push(ms);
        let n = run.intervals.len();
        if gpu_scene
            && scene.enabled
            && let Some(store) = diagnostics
        {
            run.passes.record(&store, n);
        }
        let left = run.frames - n;
        // Timing covers the last 120 frames. For longer tests, publish a
        // short first block then full, disjoint blocks without dropping any
        // frame intervals. Weight GPU means by fresh readbacks, not frames.
        if !left.is_multiple_of(120) {
            return;
        }
        timing.publish();
        run.camera.add(timing.gpu_ms, timing.gpu_samples);
        if gpu_scene && scene.enabled {
            run.vegetation
                .add(timing.vegetation_ms, timing.vegetation_samples);
        }
        if left != 0 {
            return;
        }
        let (mean, p95, fps) = if n == timing.samples {
            (timing.frame_ms, timing.p95_ms, timing.fps)
        } else {
            let mean = run.intervals.iter().sum::<f64>() / n as f64;
            let mut sorted = run.intervals.clone();
            sorted.sort_unstable_by(f64::total_cmp);
            (mean, sorted[(95 * n).div_ceil(100) - 1], 1000. / mean)
        };
        let backend = if gpu_scene { "gpu" } else { "legacy" };
        let (eye, target) = view(0, run.step_metres);
        let (end_eye, end_target) = view(n - 1, run.step_metres);
        let report = json!({
            "schema": "treegen-trackside-v1",
            "backend": backend,
            "trees_enabled":scene.enabled,
            "gpu_group_placements":scene.groups.iter().map(|g|g.len()).sum::<usize>(),
            "gpu_group_upload_bytes":scene.groups.iter().map(|g|g.upload_bytes()).sum::<usize>(),
            "gpu_group_mesh_bytes":scene.groups.iter().map(|g|g.mesh_bytes()).sum::<usize>(),
            "mode": if scene.racing { "racing" } else { "full" },
            "msaa_samples": if scene.racing { 1 } else { 4 },
            "analytic_road":scene.demo_circuit.is_some(),
            "renderer": {
                "name": adapter.name, "device_type": format!("{:?}",adapter.device_type),
                "backend": format!("{:?}",adapter.backend), "driver": adapter.driver,
                "driver_info": adapter.driver_info, "os": env::consts::OS,
                "arch": env::consts::ARCH, "debug_assertions": cfg!(debug_assertions)
            },
            "width": window.physical_width(), "height": window.physical_height(),
            "present_mode": format!("{:?}",window.present_mode),
            "camera": {
                "eye": eye.to_array(), "target": target.to_array(),
                "path": if run.step_metres == 0. { "fixed" } else { "arc" },
                "radius_metres": RADIUS, "look_ahead_metres": LOOK_AHEAD,
                "step_metres": run.step_metres, "distance_metres": (n - 1) as f64 * f64::from(run.step_metres),
                "end_eye": end_eye.to_array(), "end_target": end_target.to_array()
            },
            "requested_warmup_frames": run.warmup, "warmup_frames": run.ticks - n - 1,
            "frames": n, "frame_intervals_ms": run.intervals,
            "mean_frame_ms": mean, "p95_ms": p95, "fps": fps,
            "gpu_camera_graph_ms": run.camera.mean(), "gpu_samples": run.camera.samples,
            "gpu_build_ms": scene.gpu_build_ms(),
            "gpu_vegetation_ms": run.vegetation.mean(),
            "gpu_vegetation_samples": (run.vegetation.samples > 0).then_some(run.vegetation.samples),
            "gpu_culling_ms": run.passes.culling.mean(), "gpu_culling_samples": run.passes.culling.samples,
            "gpu_shadow_ms": run.passes.shadows.mean(), "gpu_shadow_samples": run.passes.shadows.samples,
            "gpu_drawing_ms": run.passes.drawing.mean(), "gpu_drawing_samples": run.passes.drawing.samples,
            "scope": "Real frame intervals include the scene, HUD and display waits. P95 uses nearest rank. Camera GPU time includes shadows, vegetation and HUD. Vegetation GPU time includes culling and LOD selection, canopy shadows and indirect draws. The drawing pass also includes the analytic ground when enabled. It excludes initial mesh generation and legacy mesh passes. Each subpass mean includes only fresh timestamps from the same camera and vegetation batch. Missing means are null. Camera motion follows the sample index independently of wall time."
        });
        let bytes = serde_json::to_vec_pretty(&report).expect("serialize trackside timings");
        match fs::write(&run.path, bytes) {
            Ok(()) => {
                println!(
                    "{} trackside, {n} frames, mean {mean:.3} ms, P95 {p95:.3} ms, {fps:.2} FPS, saved {}",
                    backend,
                    run.path.display()
                );
                exit.write(AppExit::Success);
            }
            Err(error) => {
                eprintln!("Could not save {} ({error})", run.path.display());
                exit.write(AppExit::error());
            }
        }
    }

    #[test]
    fn bench_route_starts_at_fixed_eye_and_advances_by_arc_length() {
        let start = (
            Vec3::new(0., 1.32, 240.),
            Vec3::new(240. * 0.075_f32.sin(), 1.32, 240. * 0.075_f32.cos()),
        );
        assert_eq!(view(0, 0.5), view(123, 0.));
        assert_eq!(view(0, 0.5).0, start.0);
        assert!(view(0, 0.5).1.abs_diff_eq(start.1, 2e-5));
        let (eye, target) = view(36, 0.5);
        assert!(eye.abs_diff_eq(start.1, 1e-5));
        assert!(target.abs_diff_eq(view(72, 0.5).0, 1e-5));
    }

    #[test]
    fn bench_rejects_stale_incomplete_and_repeated_batches() {
        use bevy::diagnostic::{Diagnostic, DiagnosticMeasurement};
        use std::time::Duration;
        let mut passes = Passes::default();
        let mut store = DiagnosticsStore::default();
        let mut time = Instant::now();
        for (path, value) in [
            (CAMERA, 9.),
            (VEGETATION, 8.),
            (CULLING, 1.),
            (SHADOWS, 3.),
            (DRAWING, 4.),
        ] {
            let mut diagnostic = Diagnostic::new(path);
            diagnostic.add_measurement(DiagnosticMeasurement { time, value });
            store.add(diagnostic);
        }
        passes.record(&store, 3);
        passes.record(&store, 4);
        assert_eq!(passes.culling.samples, 1);
        time += Duration::from_millis(1);
        for (path, value) in [(CAMERA, 8.), (DRAWING, 2.)] {
            store
                .get_mut(&path)
                .unwrap()
                .add_measurement(DiagnosticMeasurement { time, value });
        }
        passes.record(&store, 5);
        assert_eq!(passes.drawing.samples, 1);
        time += Duration::from_millis(1);
        for (path, value) in [(CAMERA, 7.), (VEGETATION, 6.), (SHADOWS, 0.), (DRAWING, 5.)] {
            store
                .get_mut(&path)
                .unwrap()
                .add_measurement(DiagnosticMeasurement { time, value });
        }
        passes.record(&store, 6);
        assert_eq!(passes.culling.samples, 1);
        assert_eq!(passes.shadows.mean(), Some(1.5));
        assert_eq!(passes.drawing.mean(), Some(4.5));
    }

    #[test]
    fn gpu_mean_weights_disjoint_blocks_by_valid_readback_count() {
        let mut mean = GpuMean::default();
        mean.add(None, 0);
        assert_eq!(mean.mean(), None);
        mean.add(Some(2.), 10);
        mean.add(None, 0);
        mean.add(Some(5.), 20);
        assert_eq!(mean.mean(), Some(4.));
        assert_eq!(mean.samples, 30);
    }
}
