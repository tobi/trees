//! Timings for generating a fresh mesh, excluding the first catalog load.
use std::{hint::black_box, time::Instant};
use treegen_core::{catalog, generate};
fn main() {
    for (name, lod) in [
        ("English Oak", 0),
        ("English Oak", 1),
        ("Blue Spruce", 1),
        ("Japanese Maple", 2),
    ] {
        let recipe = &catalog().iter().find(|p| p.name == name).unwrap().recipe;
        let triangles = generate(recipe, lod).triangles();
        let mut times = vec![];
        for _ in 0..21 {
            let start = Instant::now();
            let m = black_box(generate(black_box(recipe), lod));
            times.push(start.elapsed().as_micros());
            drop(m);
        }
        times.sort_unstable();
        println!(
            "{name} LOD {lod}, {triangles} triangles, median {} us",
            times[10]
        );
    }
}
