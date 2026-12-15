//! Single-specimen CPU benchmark. No window, render device or Bevy app required.
//! The allocation sizes below count payloads, excluding Vec capacity, allocator
//! metadata, caches, staging buffers and copies a graphics driver may retain.
use bevy::platform::time::Instant;
use serde_json::{Value, json};
use std::{hint::black_box, mem::size_of_val};
use treegen_core::{
    Model,
    bark::Bark,
    generate,
    leaf::Leaf,
    preview::{BarkTexture, LeafTexture, rgba_with_textures},
};

/// Square output dimensions in the order of [`Report::render_ms`].
pub const SIZES: [usize; 4] = [128, 256, 512, 1024];
pub const MAX_SAMPLES: usize = 15;
const YAW: f32 = 0.45;
const PITCH: f32 = 0.16;

#[derive(Clone, Debug)]
pub struct Report {
    pub lod: u8,
    pub generation_ms: f64,
    pub texture_ms: f64,
    pub mesh_bytes: usize,
    pub texture_bytes: usize,
    pub triangles: usize,
    pub vertices: usize,
    pub parts: usize,
    pub render_ms: [f64; 4],
}

impl Report {
    /// One LOD, with dimensions included for unambiguous standalone exports.
    pub fn json(&self) -> Value {
        json!({
            "lod": self.lod,
            "generation_ms": self.generation_ms,
            "texture_ms": self.texture_ms,
            "mesh_bytes": self.mesh_bytes,
            "texture_bytes": self.texture_bytes,
            "triangles": self.triangles,
            "vertices": self.vertices,
            "parts": self.parts,
            "preview_sizes_px": SIZES,
            "render_ms": self.render_ms
        })
    }
}

fn median(times: &mut [f64]) -> f64 {
    times.sort_unstable_by(f64::total_cmp);
    let mid = times.len() / 2;
    (times[mid] + times[(times.len() - 1) / 2]) * 0.5
}

// One counter and timing buffer are shared by all phases. Zero is the
// discarded warmup. Timers never span a yield to the application.
struct Trials {
    samples: usize,
    next: usize,
    times: [f64; MAX_SAMPLES],
}

impl Trials {
    fn new(samples: usize) -> Self {
        Self {
            samples: samples.clamp(1, MAX_SAMPLES),
            next: 0,
            times: [0.; MAX_SAMPLES],
        }
    }

    // Execute exactly one operation. Only the final output must survive the
    // call, keeping peak memory independent of the number of samples.
    fn run<T>(&mut self, run: impl FnOnce() -> T) -> Option<(f64, T)> {
        if self.next == 0 {
            drop(black_box(run()));
            self.next = 1;
            return None;
        }
        let start = Instant::now();
        let output = black_box(run());
        self.times[self.next - 1] = start.elapsed().as_secs_f64() * 1000.;
        if self.next < self.samples {
            self.next += 1;
            return None;
        }
        self.next = 0;
        Some((median(&mut self.times[..self.samples]), output))
    }
}

#[derive(Clone, Copy)]
enum Phase {
    Generate,
    Textures(Option<Bark>, Option<Leaf>),
    Preview(usize),
    Done,
}

/// A CPU benchmark that can yield between operations. Owns the input recipe
/// and the last generated mesh and maps. Dropping the job cancels it. No
/// output image or timer is retained between calls.
pub struct Incremental {
    recipe: Value,
    phase: Phase,
    trials: Trials,
    report: Report,
    model: Model,
    bark: Option<BarkTexture>,
    leaf: Option<LeafTexture>,
}

impl Incremental {
    /// Prepare a job for one resolved recipe without generating anything yet.
    pub fn new(recipe: Value, lod: u8, samples: usize) -> Self {
        Self {
            recipe,
            phase: Phase::Generate,
            trials: Trials::new(samples),
            report: Report {
                lod: lod.min(2),
                generation_ms: 0.,
                texture_ms: 0.,
                mesh_bytes: 0,
                texture_bytes: 0,
                triangles: 0,
                vertices: 0,
                parts: 0,
                render_ms: [0.; 4],
            },
            model: Model::default(),
            bark: None,
            leaf: None,
        }
    }

    /// Run one warmup or timed sample. Returns the report once on the final
    /// sample, then stays idle. All large inputs are released on completion.
    pub fn step(&mut self) -> Option<Report> {
        let report = &mut self.report;
        match self.phase {
            Phase::Generate => {
                let (ms, model) = self
                    .trials
                    .run(|| generate(black_box(&self.recipe), report.lod))?;
                report.generation_ms = ms;
                report.triangles = model.triangles();
                for (_, part) in model.parts() {
                    if part.indices.is_empty() {
                        continue;
                    }
                    report.parts += 1;
                    report.vertices += part.positions.len();
                    report.mesh_bytes += size_of_val(part.positions.as_slice())
                        + size_of_val(part.normals.as_slice())
                        + size_of_val(part.uv.as_slice())
                        + size_of_val(part.colors.as_slice())
                        + size_of_val(part.indices.as_slice());
                }
                // Only nonempty textured draws need a bake, matching PlantCache.
                let recipe = self.recipe.take();
                let wood = Bark::from_recipe(&recipe).filter(|_| !model.wood.indices.is_empty());
                let leaves =
                    Leaf::from_recipe(&recipe).filter(|_| !model.foliage.indices.is_empty());
                self.phase = if wood.is_some() || leaves.is_some() {
                    Phase::Textures(wood, leaves)
                } else {
                    Phase::Preview(0)
                };
                self.model = model;
            }
            Phase::Textures(wood, leaves) => {
                let (ms, (bark, leaf)) = self.trials.run(|| {
                    (
                        black_box(wood).map(BarkTexture::new),
                        black_box(leaves).map(LeafTexture::new),
                    )
                })?;
                report.texture_ms = ms;
                report.texture_bytes = bark.as_ref().map_or(0, BarkTexture::byte_len)
                    + leaf.as_ref().map_or(0, LeafTexture::byte_len);
                self.bark = bark;
                self.leaf = leaf;
                self.phase = Phase::Preview(0);
            }
            Phase::Preview(i) => {
                let (ms, _) = self.trials.run(|| {
                    rgba_with_textures(
                        black_box(&self.model),
                        SIZES[i],
                        YAW,
                        PITCH,
                        self.bark.as_ref(),
                        self.leaf.as_ref(),
                    )
                })?;
                report.render_ms[i] = ms;
                if i + 1 == SIZES.len() {
                    self.phase = Phase::Done;
                    self.model = Model::default();
                    self.bark = None;
                    self.leaf = None;
                    return Some(report.clone());
                }
                self.phase = Phase::Preview(i + 1);
            }
            Phase::Done => {}
        }
        None
    }
}

/// Measure one resolved recipe. All durations are per call, in milliseconds.
/// Samples are clamped to 1–15. Each phase discards one full warmup, including
/// the first catalog access. A reused static mesh has no per-frame bake cost.
pub fn measure(p: &Value, lod: u8, samples: usize) -> Report {
    let mut job = Incremental::new(p.clone(), lod, samples);
    loop {
        if let Some(report) = job.step() {
            return report;
        }
    }
}

/// Export the recipe and capture settings needed to repeat a CPU comparison.
/// Supply the same resolved recipe and sample count used in [`measure`].
pub fn summary(p: &Value, reports: &[Report], samples: usize) -> Value {
    json!({
        "schema":"treegen-cpu-benchmark-v1",
        "species":p["species"],
        "seed":p["seed"],
        "recipe":p,
        "platform":{
            "arch":std::env::consts::ARCH,
            "os":std::env::consts::OS,
            "debug_assertions":cfg!(debug_assertions),
            "crate_version":env!("CARGO_PKG_VERSION"),
        },
        "method":{
            "scope":"One plant on the CPU. Excludes GPU upload, GPU rendering, presentation, UI and simulation.",
            "clock":"bevy::platform::time::Instant",
            "statistic":"median elapsed milliseconds per call, including output allocation and excluding final output destruction",
            "samples":samples.clamp(1,MAX_SAMPLES),
            "warmups_per_operation":1,
            "generation_ms":"Fresh procedural mesh and shader graph evaluation, with the catalog already loaded",
            "texture_ms":"Fresh bark and foliage RGBA8 mip chains for nonempty textured parts, excluding key selection",
            "render_ms":"CPU rasterization to straight-alpha sRGB RGBA8, reusing generated geometry and maps, in preview_sizes_px order",
            "preview_sizes_px":SIZES,
            "samples_per_pixel":1,
            "projection":"orthographic, auto fit, square",
            "yaw_radians":YAW, "pitch_radians":PITCH, "zoom":1,
            "mesh_bytes":"Logical position, normal, colour, UV and index buffer lengths in bytes",
            "texture_bytes":"Logical RGBA8 texture lengths including mips, counted once per material for this LOD. Shared maps can be reused across LODs.",
            "parts":"Nonempty indexed surfaces"
        },
        "reports":reports.iter().map(Report::json).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_and_warmup_exclude_the_first_run() {
        assert_eq!(median(&mut [2., 9., 1.]), 2.);
        assert_eq!(median(&mut [2., 5., 7., 1.]), 3.5);
        let mut trials = Trials::new(3);
        let mut calls = 0;
        let mut next = || {
            calls += 1;
            calls
        };
        for _ in 0..3 {
            assert!(trials.run(&mut next).is_none());
        }
        let (elapsed, last) = trials.run(next).unwrap();
        assert_eq!(last, 4);
        assert_eq!(trials.next, 0);
        assert!(elapsed.is_finite() && elapsed >= 0.);
    }

    #[test]
    fn incremental_matches_blocking_counts_and_releases_buffers() {
        fn require_send_sync<T: Send + Sync>() {}
        require_send_sync::<Incremental>();
        let p = treegen_core::preset_by_name("Blue Blossom")
            .unwrap()
            .recipe
            .clone();
        let direct = measure(&p, 2, 1);
        let mut job = Incremental::new(p, 2, 1);
        // A warmup and one timed trial for the mesh, texture pair, then each size.
        for _ in 1..2 * (2 + SIZES.len()) {
            assert!(job.step().is_none());
        }
        let stepped = job.step().expect("the last sample must deliver the report");
        assert!(job.step().is_none());
        assert_eq!(job.model.triangles(), 0);
        assert!(job.recipe.is_null() && job.bark.is_none() && job.leaf.is_none());
        assert_eq!(stepped.parts, direct.parts);
        assert_eq!(stepped.triangles, direct.triangles);
        assert_eq!(stepped.vertices, direct.vertices);
        assert_eq!(stepped.mesh_bytes, direct.mesh_bytes);
        assert_eq!(stepped.texture_bytes, direct.texture_bytes);
        assert_eq!(stepped.lod, direct.lod);
    }

    #[test]
    fn headless_costs_exclude_empty_parts_and_count_mips() {
        let mut p = treegen_core::preset_by_name("English Oak")
            .unwrap()
            .recipe
            .clone();
        p["density"] = json!(0);
        let report = measure(&p, 2, 0);
        assert_eq!(report.parts, 1);
        assert_eq!(
            report.mesh_bytes,
            report.vertices * 48 + report.triangles * 12
        );
        let side = treegen_core::bark::SIZE;
        assert_eq!(report.texture_bytes, (4 * side * side - 1) / 3 * 4);
        assert!(report.render_ms.iter().all(|v| v.is_finite() && *v >= 0.));
        let doc = summary(&p, std::slice::from_ref(&report), 0);
        assert_eq!(doc["method"]["samples"], 1);
        assert_eq!(doc["recipe"], p);
        assert_eq!(
            doc["reports"][0]["preview_sizes_px"],
            json!([128, 256, 512, 1024])
        );
        assert_eq!(doc["reports"][0]["triangles"], report.triangles);
    }
}
