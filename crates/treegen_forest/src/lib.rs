//! Bounded, deterministic forest planning in metres, independent of the renderer.
//! Placement, species selection and understory each have separate random streams.
use serde_json::Value;
use std::f32::consts::{PI, TAU};
use treegen_core::{Preset, catalog, num, preset_by_name};
mod scene;
pub use scene::glb;

#[derive(Clone, Debug, PartialEq)]
pub struct Forest {
    /// Resolved mesh recipes. The selected plant always occupies slot zero.
    pub prototypes: Vec<Value>,
    pub instances: Vec<Instance>,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instance {
    pub prototype: usize,
    pub position: [f32; 3],
    /// Rotation about +Y, radians.
    pub yaw: f32,
    pub scale: f32,
}

struct Stream(u32);
impl Stream {
    // Mulberry32 as used by TreeGen. Keep only the exactly representable
    // leading fraction, so even the largest sample cannot index past a slice.
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6d2b79f5);
        let mut x = self.0;
        x = (x ^ (x >> 15)).wrapping_mul(x | 1);
        x ^= x.wrapping_add((x ^ (x >> 7)).wrapping_mul(x | 61));
        ((x ^ (x >> 14)) >> 8) as f32 / 16777216.
    }
    fn choose(&mut self, n: usize) -> usize {
        (self.next() * n as f32) as usize
    }
    fn disk(&mut self, center: [f32; 3], size: f32) -> [f32; 3] {
        let angle = self.next() * TAU;
        let r = size * self.next().sqrt();
        [center[0] + r * angle.cos(), 0., center[2] + r * angle.sin()]
    }
}
fn dist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)
}

fn lookup(name: &str) -> Option<&'static Preset> {
    preset_by_name(name).or_else(|| catalog().iter().find(|p| p.name.eq_ignore_ascii_case(name)))
}

// Rank by shared tags, similar height and seeded noise. Automatic companions
// have the same role as the anchor, so groundcover can also form a meadow.
fn palette(anchor: &'static Preset, recipe: &Value, mix: usize, seed: u32) -> Vec<&'static Preset> {
    let mut result = vec![anchor];
    if mix == 1 {
        return result;
    }
    if let Some(pool) = recipe["pool"].as_array().filter(|s| !s.is_empty()) {
        for name in pool.iter().filter_map(Value::as_str) {
            if let Some(entry) = lookup(name)
                && !result.iter().any(|v| v.name == entry.name)
            {
                result.push(entry);
                if result.len() == mix {
                    break;
                }
            }
        }
        return result;
    }
    let mut rng = Stream(seed ^ 0xb3479f3a);
    let words: Vec<_> = anchor
        .search
        .split_whitespace()
        .filter(|w| w.len() > 2)
        .collect();
    let h = num(&anchor.recipe, "height", 1.).max(0.01);
    let mut ranked: Vec<_> = catalog()
        .iter()
        .filter(|p| p.kind == anchor.kind && p.name != anchor.name)
        .map(|p| {
            let shared = p
                .search
                .split_whitespace()
                .filter(|w| words.contains(w))
                .count();
            let mismatch = (num(&p.recipe, "height", h).max(0.01) / h).ln().abs();
            (shared as f32 - 3. * mismatch + 3.2 * rng.next(), p)
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    result.extend(ranked.into_iter().map(|(_, p)| p).take(mix - 1));
    result
}

fn prototype(p: &Preset, input: &Value, selected: bool) -> Value {
    let mut v = p.recipe.clone();
    if selected && let Some(fields) = input.as_object() {
        let map = v.as_object_mut().unwrap();
        for (key, val) in fields {
            if !matches!(
                key.as_str(),
                "trees"
                    | "spacing"
                    | "mix"
                    | "grass"
                    | "shrubs"
                    | "pool"
                    | "forest"
                    | "grouping"
                    | "trail"
                    | "species"
                    | "forestMode"
            ) {
                map.insert(key.clone(), val.clone());
            }
        }
    }
    if p.kind == "tree" {
        for key in [
            "age",
            "growth",
            "site",
            "soil",
            "water",
            "sunlight",
            "fertility",
            "terrain",
            "sunAngle",
            "wind",
        ] {
            if let Some(val) = input.get(key) {
                v[key] = val.clone();
            }
        }
    } else if let Some(map) = v.as_object_mut() {
        for key in [
            "age",
            "growth",
            "site",
            "soil",
            "water",
            "sunlight",
            "fertility",
            "terrain",
            "sunAngle",
            "wind",
        ] {
            map.remove(key);
        }
    }
    v
}

/// Phase of the walking trail for a given stand seed.
pub fn trail_phase(seed: u32) -> f32 {
    Stream(seed ^ 0x48c754ae).next() * TAU
}

/// Centre X and half width in metres at a given world-space Z.
pub fn trail_section(phase: f32, radius: f32, spacing: f32, z: f32) -> (f32, f32) {
    let z = z / radius;
    let x = radius * (0.094 * (4. * z + phase).sin() + 0.048 * (8. * z - phase).sin());
    (x, (radius * 0.08).min(spacing * 0.32))
}

struct Site {
    radius: f32,
    spacing: f32,
    phase: f32,
    trail: bool,
}
impl Site {
    fn fits(&self, p: [f32; 3], margin: f32) -> bool {
        if dist2(p, [0.; 3]) > self.radius * self.radius {
            return false;
        }
        if !self.trail {
            return true;
        }
        let (x, half) = trail_section(self.phase, self.radius, self.spacing, p[2]);
        (p[0] - x).abs() > half + margin
    }
}

// Float a candidate near a group centre or scatter it across the site.
// Uncapped spacing for the founders helps the groves reach the outer edges.
fn scatter(site: &Site, recipe: &Value, count: usize, mix: usize, seed: u32) -> Vec<Instance> {
    let mut rng = Stream(seed ^ 0x3a8629dd);
    let mut variants = Stream(seed ^ 0x2137b401);
    let groups = mix.max(((count as f32).sqrt() * 0.91).round() as usize);
    let grouping = num(recipe, "grouping", 0.8).clamp(0., 1.);
    let mut placed: Vec<Instance> = Vec::with_capacity(count);
    for i in 0..count {
        let founder = i < groups;
        let parent = if founder {
            [0.; 3]
        } else {
            placed[rng.choose(groups)].position
        };
        let mut best = None;
        let mut score = f32::NEG_INFINITY;
        for attempt in 0..128 {
            let local = !founder && attempt < 20 && rng.next() < grouping;
            let p = if local {
                rng.disk(parent, site.radius * 1.45 / (groups as f32).sqrt())
            } else {
                rng.disk([0.; 3], site.radius)
            };
            if !site.fits(p, 0.19 * site.spacing) {
                continue;
            }
            let gap = placed
                .iter()
                .map(|s| dist2(p, s.position))
                .fold(f32::INFINITY, f32::min)
                .sqrt()
                / site.spacing;
            let merit = if founder {
                gap
            } else {
                gap.min(1.25) + if local { 0.42 * grouping } else { 0. }
            };
            if merit > score {
                best = Some(p);
                score = merit;
            }
            if attempt >= 16 && score >= 0.78 {
                break;
            }
        }
        let position = best.unwrap_or([site.radius * 0.8, 0., 0.]);
        let prototype = if founder {
            i % mix
        } else if variants.next() < grouping {
            placed[..groups]
                .iter()
                .min_by(|a, b| dist2(a.position, position).total_cmp(&dist2(b.position, position)))
                .unwrap()
                .prototype
        } else {
            variants.choose(mix)
        };
        let mut scale = 0.78 + 0.42 * variants.next();
        if !founder && variants.next() < 0.19 {
            scale *= 0.62;
        }
        placed.push(Instance {
            position,
            prototype,
            scale,
            yaw: TAU * variants.next(),
        });
    }
    placed
}

fn add_cover(f: &mut Forest, site: &Site, n: usize, seed: u32, grass: bool) {
    if n == 0 {
        return;
    }
    let mut rng = Stream(seed);
    let names = if grass {
        [
            "Tufted Hairgrass",
            "Blue Fescue",
            "Mexican Feather Grass",
            "Japanese Forest Grass",
            "Wood Millet",
            "Indian Ricegrass",
            "Basketgrass",
        ]
    } else {
        [
            "Common Heather",
            "Common Box",
            "Japanese Spirea",
            "Dwarf Birch",
            "Satsuki Azalea",
            "Rosemary",
            "Labrador Tea",
        ]
    };
    let start = rng.choose(names.len());
    let mut choices = Vec::new();
    for k in 0..names.len() {
        let name = names[(start + k) % names.len()];
        if f.prototypes.iter().any(|p| p["species"] == name) {
            continue;
        }
        let mut p = lookup(name).unwrap().recipe.clone();
        if !grass {
            // Keep the understorey mesh economical even when drawn many times.
            p["branches"] = 8.into();
            p["forks"] = 3.into();
        }
        choices.push(f.prototypes.len());
        f.prototypes.push(p);
        if choices.len() >= if grass { n.min(2) } else { 1 } {
            break;
        }
    }
    if choices.is_empty() {
        return;
    }
    let first = f.instances.len();
    let margin = if grass { 0.04 } else { 0.10 } * site.spacing;
    let mut patch = [0.; 3];
    for i in 0..n {
        let mut point = None;
        for trial in 0..48 {
            let p = if grass && i % 6 != 0 && trial < 10 {
                rng.disk(patch, site.spacing * 0.37)
            } else {
                rng.disk([0.; 3], site.radius)
            };
            if !site.fits(p, margin) {
                continue;
            }
            let ok = f.instances.iter().enumerate().all(|(j, other)| {
                let gap = if j < first { margin * 1.5 } else { margin };
                dist2(p, other.position) >= gap * gap
            });
            if ok {
                point = Some(p);
                break;
            }
        }
        let Some(position) = point else {
            continue;
        };
        if i % 6 == 0 {
            patch = position;
        }
        let prototype = choices[if i < choices.len() {
            i
        } else {
            rng.choose(choices.len())
        }];
        f.instances.push(Instance {
            position,
            prototype,
            yaw: rng.next() * TAU,
            scale: if grass {
                0.76 + 0.95 * rng.next()
            } else {
                0.74 + 0.47 * rng.next()
            },
        });
    }
}

/// A flat Y-up scene. `trees` sets the number of primary placements, and
/// `mix` limits that palette including the selected species. A nonempty
/// `pool` overrides automatic choice. Grass and shrub controls range 0–1.
pub fn plan(recipe: &Value) -> Forest {
    let anchor = recipe["species"]
        .as_str()
        .and_then(lookup)
        .unwrap_or(&catalog()[0]);
    let seed = recipe["seed"]
        .as_u64()
        .or_else(|| anchor.recipe["seed"].as_u64())
        .unwrap_or(734) as u32;
    let spacing = num(recipe, "spacing", 11.).clamp(0.5, 64.);
    let count = num(recipe, "trees", 24.).round().clamp(5., 100.) as usize;
    let mix = num(recipe, "mix", 3.).round().clamp(1., 5.) as usize;
    let species = palette(anchor, recipe, mix, seed);
    let site = Site {
        radius: spacing * (count as f32 / PI).sqrt() * 1.08,
        spacing,
        phase: trail_phase(seed),
        trail: recipe["trail"].as_bool().unwrap_or(true),
    };
    let mut forest = Forest {
        prototypes: species
            .iter()
            .enumerate()
            .map(|(i, p)| prototype(p, recipe, i == 0))
            .collect(),
        instances: scatter(&site, recipe, count, species.len(), seed),
        radius: site.radius,
    };
    let shrubs =
        (num(recipe, "shrubs", 0.42).clamp(0., 1.) * (count as f32 * 0.65)).round() as usize;
    let grass =
        (num(recipe, "grass", 0.65).clamp(0., 1.) * (count as f32 * 9.).min(325.)).round() as usize;
    add_cover(&mut forest, &site, shrubs, seed ^ 0x7689bbda, false);
    add_cover(&mut forest, &site, grass, seed ^ 0x893eeaf3, true);
    forest
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn deterministic_bounded_placement() {
        let recipe = json!({"trees":101,"seed":81073,"mix":5,"grass":1,"shrubs":1});
        let scene = plan(&recipe);
        assert_eq!(scene, plan(&recipe));
        assert_eq!(scene.prototypes.len(), 8);
        assert!((400..500).contains(&scene.instances.len()));
        for p in &scene.instances {
            assert!(p.prototype < scene.prototypes.len());
            assert!(p.scale > 0. && p.scale.is_finite() && p.yaw.is_finite());
            assert_eq!(p.position[1], 0.);
            assert!(dist2(p.position, [0.; 3]) <= scene.radius.powi(2) + 0.001);
        }
        let mut sparse = recipe.clone();
        sparse["grass"] = 0.into();
        sparse["shrubs"] = 0.into();
        assert_eq!(plan(&sparse).instances, scene.instances[..100]);
        sparse["spacing"] = 4.into();
        assert_eq!(plan(&sparse).prototypes, scene.prototypes[..5]);
        sparse["seed"] = 92813.into();
        assert_ne!(plan(&sparse).instances, scene.instances[..100]);
    }

    #[test]
    fn manual_palette_preserves_selected_recipe_and_tree_only_growth() {
        let scene = plan(
            &json!({"species":"Blue Fescue","height":0.77,"age":18,"pool":["English Oak","English Oak","unknown","Common Box"],"grass":0,"shrubs":0}),
        );
        assert_eq!(scene.prototypes.len(), 3);
        assert_eq!(scene.instances.len(), 24);
        assert_eq!(scene.prototypes[0]["species"], "Blue Fescue");
        assert_eq!(scene.prototypes[0]["height"], 0.77);
        assert_eq!(scene.prototypes[1]["species"], "English Oak");
        assert_eq!(scene.prototypes[1]["age"], 18);
        assert_eq!(scene.prototypes[2]["species"], "Common Box");
        for i in [0, 2] {
            assert!(scene.prototypes[i].get("age").is_none());
        }
        for p in &scene.prototypes {
            assert!(
                p.get("pool").is_none() && p.get("grass").is_none() && p.get("shrubs").is_none()
            );
        }
    }
}
