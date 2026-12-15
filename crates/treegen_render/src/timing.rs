//! Live timing for the editor and resolution comparisons.
//!
//! Frame intervals come from Bevy's real clock. They include CPU work,
//! waits, vsync and any window stalls. Virtual-time scaling has no effect.
//! GPU time is an independent, asynchronously returned timestamp span
//! covering every camera graph, including shadows, scene and UI. It excludes
//! presentation and work submitted outside the camera driver. WebGL and
//! devices without encoder timestamps report no GPU value.

use bevy::prelude::*;
use std::collections::VecDeque;

const WINDOW: usize = 120;
const REFRESH_MS: f64 = 250.;

/// Add after DefaultPlugins. Captures the entire camera graph on supported native devices.
pub struct TimingPlugin;

impl Plugin for TimingPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(not(target_arch = "wasm32"))]
        gpu::install(app);
        app.init_resource::<Timing>()
            .add_systems(PostUpdate, sample);
    }
}

#[derive(Resource, Default)]
/// Read the rolling frame statistics from an Update system. Call reset after a scene change.
pub struct Timing {
    /// Mean frame interval in milliseconds over the most recent 120 frames.
    pub frame_ms: f64,
    /// Nearest-rank 95th percentile of the same intervals.
    pub p95_ms: f64,
    /// Frames divided by total wall time in the rolling window.
    pub fps: f64,
    /// Mean of the fresh camera-graph GPU readbacks in the window.
    pub gpu_ms: Option<f64>,
    pub gpu_samples: usize,
    /// Number of intervals in the latest published snapshot, at most 120.
    pub samples: usize,
    history: VecDeque<(f64, Option<f64>)>,
    since_refresh: f64,
    skip_interval: bool,
    #[cfg(not(target_arch = "wasm32"))]
    gpu: gpu::Readback,
}

impl Timing {
    /// Discard the current window and the interval crossing the reset.
    /// Allow a warm-up after a resolution change because submitted frames
    /// and their timestamp results may still be in flight.
    pub fn reset(&mut self) {
        *self = Self {
            skip_interval: true,
            ..default()
        };
    }

    fn record(&mut self, ms: f64, gpu_ms: Option<f64>) {
        if std::mem::take(&mut self.skip_interval) || ms <= 0. || !ms.is_finite() {
            return;
        }
        if self.history.len() == WINDOW {
            self.history.pop_front();
        }
        self.history.push_back((ms, gpu_ms));
        self.since_refresh += ms;
        if self.since_refresh < REFRESH_MS {
            return;
        }
        self.publish();
    }
    pub fn intervals(&self) -> usize {
        self.history.len()
    }
    pub fn publish(&mut self) {
        if self.history.is_empty() {
            return;
        }
        self.since_refresh = 0.;
        self.samples = self.history.len();
        let mut sorted = [0.; WINDOW];
        let mut total = 0.;
        let mut gpu_total = 0.;
        let mut gpu_count = 0;
        for (i, &(frame, gpu)) in self.history.iter().enumerate() {
            sorted[i] = frame;
            total += frame;
            if let Some(elapsed) = gpu {
                gpu_total += elapsed;
                gpu_count += 1;
            }
        }
        sorted[..self.samples].sort_unstable_by(f64::total_cmp);
        self.frame_ms = total / self.samples as f64;
        self.fps = 1000. / self.frame_ms;
        self.p95_ms = sorted[(self.samples * 95).div_ceil(100) - 1];
        self.gpu_samples = gpu_count;
        self.gpu_ms = (gpu_count > 0).then(|| gpu_total / gpu_count as f64);
    }
}

fn sample(
    time: Res<Time<Real>>,
    mut timing: ResMut<Timing>,
    #[cfg(not(target_arch = "wasm32"))] diagnostics: Option<
        Res<bevy::diagnostic::DiagnosticsStore>,
    >,
) {
    #[cfg(not(target_arch = "wasm32"))]
    let gpu = timing.gpu.take(diagnostics.as_deref());
    #[cfg(target_arch = "wasm32")]
    let gpu = None;
    timing.record(time.delta_secs_f64() * 1000., gpu);
}

#[cfg(not(target_arch = "wasm32"))]
mod gpu {
    use bevy::{
        diagnostic::{DiagnosticPath, DiagnosticsStore},
        platform::time::Instant,
        prelude::{App, World},
        render::{
            RenderApp,
            diagnostic::{RecordDiagnostics, RenderDiagnosticsPlugin},
            graph::CameraDriverLabel,
            render_graph::{Node, NodeRunError, RenderGraph, RenderGraphContext, RenderLabel},
            render_resource::WgpuFeatures,
            renderer::{RenderContext, RenderDevice},
        },
    };

    const GPU: DiagnosticPath = DiagnosticPath::const_new("render/treegen_frame/elapsed_gpu");

    #[derive(Default)]
    pub struct Readback {
        last: Option<Instant>,
        frames: u8,
    }

    impl Readback {
        pub fn take(&mut self, store: Option<&DiagnosticsStore>) -> Option<f64> {
            self.frames = self.frames.saturating_add(1);
            let m = store?.get_measurement(&GPU)?;
            // The diagnostics store retains its last measurement across frames.
            // Count each readback once. Skip the first few frames after reset
            // to let pipelined rendering and asynchronous readback catch up.
            if self.last.replace(m.time) == Some(m.time) || self.frames <= 3 {
                return None;
            }
            (m.value.is_finite() && m.value > 0.).then_some(m.value)
        }
    }

    #[test]
    fn count_each_camera_timestamp_once_and_never_substitute_cpu_times() {
        use bevy::diagnostic::{Diagnostic, DiagnosticMeasurement};
        let mut store = DiagnosticsStore::default();
        let mut readback = Readback::default();
        for path in [
            DiagnosticPath::const_new("render/treegen_frame/elapsed_cpu"),
            DiagnosticPath::const_new("render/treegen_frame/ui/elapsed_gpu"),
        ] {
            let mut diagnostic = Diagnostic::new(path);
            diagnostic.add_measurement(DiagnosticMeasurement {
                time: Instant::now(),
                value: 3.5,
            });
            store.add(diagnostic);
        }
        for _ in 0..4 {
            assert_eq!(readback.take(Some(&store)), None);
        }
        let mut camera = Diagnostic::new(GPU);
        camera.add_measurement(DiagnosticMeasurement {
            time: Instant::now(),
            value: 5.2,
        });
        store.add(camera);
        assert_eq!(readback.take(Some(&store)), Some(5.2));
        assert_eq!(readback.take(Some(&store)), None);
    }

    pub fn install(app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        let mut graph = render.world_mut().resource_mut::<RenderGraph>();
        graph.add_node(Marker::Begin, Marker::Begin);
        graph.add_node(Marker::End, Marker::End);
        graph.add_node_edges((Marker::Begin, CameraDriverLabel, Marker::End));
        if !app.is_plugin_added::<RenderDiagnosticsPlugin>() {
            app.add_plugins(RenderDiagnosticsPlugin);
        }
    }

    // Bevy 0.17 runs all camera subgraphs between the driver and its outgoing
    // edges. A single outer span counts overlapping or nested passes once.
    // The two nodes execute on the same render-graph runner thread.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, RenderLabel)]
    enum Marker {
        Begin,
        End,
    }

    impl Node for Marker {
        fn run(
            &self,
            _: &mut RenderGraphContext,
            context: &mut RenderContext,
            world: &World,
        ) -> Result<(), NodeRunError> {
            if !world.resource::<RenderDevice>().features().contains(
                WgpuFeatures::TIMESTAMP_QUERY | WgpuFeatures::TIMESTAMP_QUERY_INSIDE_ENCODERS,
            ) {
                return Ok(());
            }
            let recorder = context.diagnostic_recorder();
            let encoder = context.command_encoder();
            match self {
                Self::Begin => recorder.begin_time_span(encoder, "treegen_frame".into()),
                Self::End => recorder.end_time_span(encoder),
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_clock_window_ignores_missing_gpu_samples_and_evicts_old_frames() {
        let mut timing = Timing::default();
        timing.record(0., None);
        for _ in 0..19 {
            timing.record(10., None);
        }
        timing.record(60., Some(7.));
        assert_eq!(timing.samples, 20);
        assert_eq!(timing.frame_ms, 12.5);
        assert_eq!(timing.fps, 80.);
        assert_eq!(timing.p95_ms, 10.);
        assert_eq!(timing.gpu_ms, Some(7.));
        assert_eq!(timing.gpu_samples, 1);
        for _ in 0..125 {
            timing.record(10., None);
        }
        assert_eq!(timing.samples, WINDOW);
        assert_eq!(timing.frame_ms, 10.);
        assert_eq!(timing.gpu_ms, None);
        timing.reset();
        timing.record(300., Some(90.));
        assert_eq!(timing.samples, 0);
        timing.record(250., None);
        assert_eq!(timing.samples, 1);
        assert_eq!(timing.p95_ms, 250.);
        assert_eq!(timing.gpu_ms, None);
    }
}
