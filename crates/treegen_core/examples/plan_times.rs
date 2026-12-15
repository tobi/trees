//! Measure cold generation of the CPU records used by adaptive GPU groups.
//! Run with cargo run -p treegen_core --release --example plan_times
use serde_json::json;
use std::{hint::black_box, time::Instant};
use treegen_core::{plan, resolve};

fn main() {
    for (name, recipe) in [
        (
            "Road oak",
            json!({"species":"English Oak","branches":13,"forks":5,"density":0.9}),
        ),
        (
            "Road maple",
            json!({"species":"Red Maple","branches":13,"forks":5,"density":0.9}),
        ),
        ("Studio oak", json!({"species":"English Oak"})),
        ("Blue Spruce", json!({"species":"Blue Spruce"})),
        (
            "Dense oak",
            json!({"species":"English Oak","branches":42,"forks":11,"density":2.8}),
        ),
    ] {
        let mut recipe = resolve(recipe).unwrap();
        let mut samples = Vec::new();
        let mut bytes = 0;
        let mut vertices = 0;
        for i in 0..45 {
            recipe["seed"] = (334 + i).into();
            let start = Instant::now();
            let plans = [0, 1, 2].map(|lod| plan::build(black_box(&recipe), lod).unwrap());
            let dt = start.elapsed().as_secs_f64() * 1e3;
            if i == 0 {
                bytes = plans.iter().map(|p| p.data.len() * 16).sum::<usize>();
                vertices = plans.iter().map(|p| p.vertices).sum::<u32>();
            }
            black_box(&plans);
            if i >= 4 {
                samples.push(dt);
            }
        }
        samples.sort_unstable_by(f64::total_cmp);
        println!(
            "{name}: median {:.3} ms, p95 {:.3} ms, {bytes} bytes for {vertices} vertices across three LODs",
            samples[20], samples[38]
        );
    }
}
