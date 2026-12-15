//! Optional native trackside capture. Set TREEGEN_BENCH to the output JSON
//! path, TREEGEN_WARMUP to the number of discarded frames (default 12)
//! and TREEGEN_FRAMES to the number of measured intervals (default 60).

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
    use bevy::{app::AppExit, render::renderer::RenderAdapterInfo, transform::TransformSystems};
    use serde_json::json;
    use std::{env, fs, path::PathBuf};
    use treegen_render::{gpu::GpuScene, timing::Timing};

    const EYE: Vec3 = Vec3::new(0., 1.32, 240.);
    fn target() -> Vec3 {
        let (sin, cos) = (18_f32 / 240.).sin_cos();
        Vec3::new(240. * sin, EYE.y, 240. * cos)
    }

    #[derive(Resource)]
    struct Capture {
        path: PathBuf,
        warmup: usize,
        frames: usize,
        ticks: usize,
        intervals: Vec<f64>,
        camera: GpuMean,
        vegetation: GpuMean,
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
        app.insert_resource(Capture {
            path: path.into(),
            warmup: count("TREEGEN_WARMUP", 12),
            frames,
            ticks: 0,
            intervals: Vec::new(),
            camera: default(),
            vegetation: default(),
        })
        .add_systems(Update, prepare)
        .add_systems(PostUpdate, fix_camera.before(TransformSystems::Propagate))
        .add_systems(Last, record);
    }

    fn fix_camera(mut camera: Single<&mut Transform, With<Camera3d>>) {
        camera.set_if_neq(Transform::from_translation(EYE).looking_at(target(), Vec3::Y));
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
            return;
        }
        let gpu_scene = scene.supported && !scene.groups.is_empty();
        if !gpu_scene || !scene.enabled {
            run.vegetation = default();
        }
        let ms = clock.delta_secs_f64() * 1000.;
        if ms <= 0. || !ms.is_finite() {
            return;
        }
        run.intervals.push(ms);
        let n = run.intervals.len();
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
        let report = json!({
            "schema": "treegen-trackside-v1",
            "backend": backend,
            "renderer": {
                "name": adapter.name, "device_type": format!("{:?}",adapter.device_type),
                "backend": format!("{:?}",adapter.backend), "driver": adapter.driver,
                "driver_info": adapter.driver_info, "os": env::consts::OS,
                "arch": env::consts::ARCH, "debug_assertions": cfg!(debug_assertions)
            },
            "width": window.physical_width(), "height": window.physical_height(),
            "present_mode": format!("{:?}",window.present_mode),
            "camera": {"eye": EYE.to_array(), "target": target().to_array()},
            "requested_warmup_frames": run.warmup, "warmup_frames": run.ticks - n - 1,
            "frames": n, "frame_intervals_ms": run.intervals,
            "mean_frame_ms": mean, "p95_ms": p95, "fps": fps,
            "gpu_camera_graph_ms": run.camera.mean(), "gpu_samples": run.camera.samples,
            "gpu_build_ms":scene.gpu_build_ms(),
            "gpu_vegetation_ms": run.vegetation.mean(),
            "gpu_vegetation_samples": (run.vegetation.samples > 0).then_some(run.vegetation.samples),
            "scope": "Real frame intervals include the scene, HUD and display waits. P95 uses nearest rank. Camera GPU time includes shadows, vegetation and HUD. Vegetation GPU time is the nested span for culling, LOD selection, canopy shadows and indirect draws. It excludes initial mesh generation and legacy mesh passes. GPU means use fresh timestamp pairs. Unavailable means and the corresponding vegetation count are null."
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
