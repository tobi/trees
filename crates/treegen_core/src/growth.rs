//! Four-season visual growth model, ported from TreeGen's growth.js.
//! Input dimensions describe the adult specimen. Keep those for editing and
//! saving. Only the mesh generator should receive the evaluated snapshot.
use crate::{Preset, preset_by_name};
use serde_json::Value;

/// The first four settings reproduce the examples in TreeGen's growth guide.
pub const SITES: &[(&str, &str)] = &[
    ("default", "Default"),
    ("ridge", "Exposed ridge"),
    ("loam", "Open loam"),
    ("valley", "Sheltered valley"),
    ("slope", "Sandy slope"),
    ("peat", "Peat bog"),
];

fn tree(p: &Value) -> Option<&'static Preset> {
    preset_by_name(p["species"].as_str()?).filter(|s| s.kind == "tree")
}

/// Zero for catalog assets that do not participate in age simulation.
pub fn max_age(p: &Value) -> u32 {
    if tree(p).is_some() { 500 } else { 0 }
}

/// A flat age overrides imported growth settings, including an explicit zero.
/// An upstream growth object without an age uses its default of 35 years.
pub fn age(p: &Value) -> u32 {
    let years = if let Some(a) = p.get("age") {
        a.as_f64().unwrap_or(0.)
    } else if p["growth"].is_object() {
        p["growth"]["age"].as_f64().unwrap_or(35.)
    } else {
        return 0;
    };
    if years <= 0. {
        0
    } else {
        (years.round() as u32).min(max_age(p))
    }
}

struct Site<'a> {
    soil: &'a str,
    terrain: &'a str,
    water: f64,
    sunlight: f64,
    sun_angle: f64,
    fertility: f64,
    wind: f64,
}
impl<'a> Site<'a> {
    fn read(p: &'a Value) -> Self {
        let base = Self {
            soil: "loam",
            terrain: "level",
            water: 24.,
            sunlight: 85.,
            sun_angle: 30.,
            fertility: 80.,
            wind: 15.,
        };
        match p["site"].as_str() {
            Some("default") => base,
            Some("ridge") => Self {
                soil: "rocky",
                terrain: "ridge",
                water: 7.,
                wind: 64.,
                ..base
            },
            Some("loam") => Self { water: 28., ..base },
            Some("valley") => Self {
                terrain: "valley",
                sunlight: 23.,
                sun_angle: 160.,
                ..base
            },
            Some("slope") => Self {
                soil: "sand",
                terrain: "slope",
                wind: 48.,
                sun_angle: 190.,
                ..base
            },
            Some("peat") => Self {
                soil: "peat",
                terrain: "valley",
                water: 46.,
                ..base
            },
            _ => {
                let g = &p["growth"];
                let n = |k: &str, d: f64, hi: f64| g[k].as_f64().unwrap_or(d).round().clamp(0., hi);
                Self {
                    soil: g["soil"].as_str().unwrap_or(base.soil),
                    terrain: g["terrain"].as_str().unwrap_or(base.terrain),
                    water: n("water", base.water, 80.),
                    sunlight: n("sunlight", base.sunlight, 100.),
                    sun_angle: n("sunAngle", base.sun_angle, 360.),
                    fertility: n("fertility", base.fertility, 100.),
                    wind: n("wind", base.wind, 100.),
                }
            }
        }
    }
}

struct Response {
    maturity: f64,
    demand: f64,
    saturation: f64,
    shade: f64,
}
fn response(item: &Preset) -> Response {
    // The search index stores name, Latin name, then space-delimited tags.
    // Ignore names so e.g. Alpine Ash isn't automatically an alpine species.
    let skip = item.name.split_whitespace().count() + item.latin.split_whitespace().count();
    let tags = item.search.split_whitespace().skip(skip);
    let has = |list: &[&str]| tags.clone().any(|s| list.contains(&s));
    let named = |list: &[&str]| list.iter().any(|s| item.name.contains(*s));
    let dry = has(&["desert", "dry", "savanna", "mediterranean"]);
    let wet = has(&["wetland", "riparian", "rainforest"]);
    let slow =
        has(&["alpine", "boreal"]) || named(&["Oak", "Sequoia", "Bristlecone", "Baobab", "Olive"]);
    let fast = named(&[
        "Willow",
        "Birch",
        "Aspen",
        "Poplar",
        "Eucalyptus",
        "Gum",
        "Wattle",
    ]);
    let height = item.recipe["height"].as_f64().unwrap_or(10.);
    Response {
        maturity: (17. + 1.35 * height)
            * if slow {
                1.62
            } else if fast {
                0.64
            } else {
                1.
            },
        demand: if dry {
            13.
        } else if wet {
            26.
        } else {
            20.
        },
        saturation: if wet {
            0.99
        } else if dry {
            0.65
        } else {
            0.8
        },
        shade: if has(&["woodland", "rainforest"]) {
            0.58
        } else {
            0.8
        },
    }
}

fn clamp(x: f64) -> f64 {
    x.clamp(0., 1.)
}
fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

// Use the full Mulberry32 output precision to reproduce annual rainfall.
fn climate(seed: u32) -> impl FnMut() -> f64 {
    let mut state = seed ^ 0x394fd1;
    move || {
        state = state.wrapping_add(0x6d2b79f5);
        let mut t = state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4294967296.
    }
}

struct Report {
    stage: &'static str,
    height: f64,
    radius: f64,
    mature: f64,
    old: f64,
    stress: f64,
    moisture: f64,
    drought: f64,
    vigour: f64,
    wind: f64,
    shade: f64,
    lean_x: f64,
    lean_z: f64,
}
fn integrate(p: &Value, item: &Preset, years: u32) -> Report {
    let g = Site::read(p);
    let (storage, drainage, fertility) = match g.soil {
        "sand" => (52., 0.75, 0.6),
        "clay" => (170., 0.1, 0.83),
        "peat" => (205., 0.06, 0.69),
        "rocky" => (36., 0.81, 0.45),
        _ => (135., 0.32, 1.),
    };
    let (capture, exposure, shelter) = match g.terrain {
        "slope" => (0.76, 1.2, 0.055),
        "ridge" => (0.58, 1.65, 0.095),
        "valley" => (1.32, 0.47, -0.025),
        _ => (1., 1., 0.),
    };
    let species = response(item);
    let seed = p["seed"]
        .as_u64()
        .or_else(|| item.recipe["seed"].as_u64())
        .unwrap_or(334);
    let mut random = climate(seed as u32);
    let wind = clamp(g.wind / 100. * exposure);
    let sun = g.sunlight / 100.;
    let light = sun.powf(species.shade);
    let nutrients = (g.fertility / 100. * fertility).sqrt();
    let (mut moisture, mut roots, mut reserves) = (0.5, 0.14, 0.42);
    let (mut mass, mut leader, mut damage, mut drought, mut saturation, mut vigour) =
        (0., 0., 0., 0., 0., 0.);

    // A year consists of four thirteen-week periods, each with a relative
    // rainfall, demand, and growth activity. Carry reserves and moisture over.
    for _ in 0..years {
        let rain = g.water * capture * (0.76 + random() * 0.48);
        let capacity = storage * (0.34 + 0.66 * roots);
        let (mut production, mut dry, mut wet) = (0., 0., 0.);
        for (rainfall, need, activity) in [
            (1.15, 0.88, 0.36),
            (0.72, 1.32, 0.42),
            (0.98, 0.94, 0.18),
            (1.15, 0.48, 0.04),
        ] {
            let supply = rain * rainfall * 13.;
            let demand = 13. * species.demand * need * (0.58 + 0.5 * sun + 0.18 * wind);
            let available = moisture * capacity + supply * (1. - 0.28 * drainage);
            let shortage = clamp(1. - available / demand);
            moisture = clamp((available - demand) / capacity) * (1. - drainage);
            let flood = clamp((moisture - species.saturation) / 0.2);
            dry += shortage * activity;
            wet += flood * activity;
            production += activity
                * light
                * (0.25 + 0.75 * nutrients)
                * (1. - shortage)
                * (1. - 0.85 * flood)
                * (1. - 0.18 * wind);
        }
        drought = mix(drought, dry, 0.36);
        saturation = mix(saturation, wet, 0.36);
        roots += (1. - roots) * (0.035 + 0.33 * production);
        damage = clamp(damage * 0.94 + 0.06 * (dry + wet + wind * wind * 0.48));
        reserves = mix(reserves, production, 0.34);
        vigour = (0.33 * production + 0.67 * reserves) * (1. - 0.45 * damage);
        let gain = 1.02 * vigour / species.maturity;
        leader += gain * (1. - 0.36 * wind) * (1. + 0.19 * (1. - sun));
        mass += gain * (0.54 + 0.46 * roots) * (0.8 + 0.2 * sun);
    }
    let mature = 1. - (-2.3 * mass).exp();
    let old = clamp((f64::from(years) / species.maturity - 1.6) / 3.5);
    let stress =
        clamp(0.44 * damage + 0.48 * drought + 0.53 * saturation + 0.36 * (1. - nutrients));
    let angle = g.sun_angle.to_radians();
    let reach = (0.015 + 0.16 * (1. - sun)) * (0.3 + 0.7 * mature);
    let base = |k: &str, d: f64| {
        p[k].as_f64()
            .or_else(|| item.recipe[k].as_f64())
            .unwrap_or(d)
    };
    Report {
        height: base("height", 10.) * (0.035 + 1.065 * (1. - (-2.7 * leader).exp())),
        radius: base("radius", 0.36) * (0.024 + 1.12 * mature.powf(1.18) + 0.17 * mass.ln_1p()),
        stage: if vigour < 0.01 {
            "Dormant"
        } else if mature < 0.28 {
            "Sapling"
        } else if mature < 0.76 {
            "Young"
        } else if old < 0.35 {
            "Mature"
        } else {
            "Veteran"
        },
        mature,
        old,
        stress,
        moisture,
        drought,
        vigour,
        wind,
        shade: 1. - sun,
        lean_x: angle.cos() * reach + shelter + 0.14 * wind,
        lean_z: angle.sin() * reach,
    }
}

fn tint(source: [u8; 3], target: [u8; 3], amount: f64) -> [u8; 3] {
    std::array::from_fn(|i| mix(f64::from(source[i]), f64::from(target[i]), amount).round() as u8)
}
fn hex([r, g, b]: [u8; 3]) -> Value {
    Value::String(format!("#{r:02x}{g:02x}{b:02x}"))
}

/// Compact growth-stage and simulated leader height without constructing a mesh.
pub fn summary(p: &Value) -> String {
    let years = age(p);
    if years == 0 {
        return "Growth off".into();
    }
    let r = integrate(p, tree(p).unwrap(), years);
    format!("{} · {:.1} m", r.stage, r.height)
}

/// Evaluate a resolved adult recipe without mutating it. Growth controls are
/// consumed on the copy, preventing a second pass through the simulation.
pub fn apply(recipe: &Value) -> Value {
    let mut out = recipe.clone();
    let years = age(recipe);
    if years == 0 {
        return out;
    }
    let item = tree(recipe).unwrap();
    let r = integrate(recipe, item, years);
    let Report {
        mature,
        old,
        stress,
        moisture,
        drought,
        vigour,
        wind,
        shade,
        ..
    } = r;
    let bark_age = clamp(0.72 * mature + 0.4 * old + 0.18 * stress);
    let n = |k: &str| {
        recipe[k]
            .as_f64()
            .or_else(|| item.recipe[k].as_f64())
            .unwrap_or(0.)
    };
    let color = |k: &str| {
        crate::rgb(
            if recipe[k].is_string() {
                recipe
            } else {
                &item.recipe
            },
            k,
        )
    };
    let fields = out.as_object_mut().unwrap();
    for key in ["growth", "age", "site"] {
        fields.remove(key);
    }
    for (key, value) in [
        ("height", r.height),
        ("radius", r.radius),
        ("lean", n("lean") + r.lean_x),
        ("leanZ", r.lean_z),
        ("development", mature),
        ("barkDevelopment", clamp(mature * 1.55 + stress * 0.12)),
        ("dieback", clamp(0.32 * old + 0.54 * stress - 0.18) * mature),
        ("exposure", wind),
        (
            "start",
            (n("start") * (0.67 + 0.33 * mature) + shade * 0.15 + old * 0.08).clamp(0.04, 0.75),
        ),
        (
            "spread",
            n("spread") * (0.62 + 0.43 * mature) * (1. - 0.29 * shade - 0.23 * stress),
        ),
        (
            "lift",
            clamp(n("lift") + 0.19 * (1. - mature) + 0.09 * shade - 0.12 * old),
        ),
        ("twist", n("twist") * (0.63 + 0.37 * mature + 0.2 * wind)),
        ("bend", n("bend") * (0.51 + 0.49 * mature + 0.21 * old)),
        (
            "flare",
            n("flare") * (0.4 + 0.6 * mature + 0.42 * wind + 0.32 * old),
        ),
        (
            "density",
            if vigour < 0.01 {
                0.
            } else {
                n("density")
                    * (0.35 + 0.65 * vigour.sqrt())
                    * (0.68 + 0.32 * mature)
                    * (1. - 0.4 * old - 0.45 * stress)
            },
        ),
        (
            "leafSize",
            n("leafSize") * (1.34 - 0.34 * mature + 0.18 * shade - 0.23 * drought),
        ),
        ("droop", clamp(n("droop") + 0.24 * drought + 0.09 * old)),
        (
            "spots",
            clamp(n("spots") * (0.56 + mature * 0.44) + 0.34 * stress + 0.13 * old),
        ),
        ("variation", clamp(n("variation") + 0.2 * stress)),
        ("ridges", n("ridges") * (0.21 + 1.02 * bark_age)),
        (
            "roughness",
            clamp(n("roughness") * (0.81 + 0.23 * bark_age)),
        ),
        (
            "weathering",
            clamp(n("weathering") * (0.15 + 1.34 * bark_age)),
        ),
        (
            "scars",
            clamp(n("scars") * (0.12 + 1.05 * bark_age) + 0.15 * wind),
        ),
        (
            "lichen",
            clamp(n("lichen") * mature * (0.36 + 1.2 * moisture + 0.53 * shade + old)),
        ),
    ] {
        out[key] = value.into();
    }
    out["leaf"] = hex(tint(
        tint(color("leaf"), [32, 68, 40], shade * 0.38),
        [176, 138, 67],
        stress * 0.78,
    ));
    out["tips"] = hex(tint(color("tips"), [185, 137, 67], stress * 0.59));
    out["bark"] = hex(tint(
        color("bark"),
        [172, 162, 123],
        0.25 * (1. - mature) + 0.15 * drought,
    ));

    // The native generator distributes a fixed number of branches and forks.
    // Count the buds which the upstream emergence thresholds would open.
    for (key, limit, step, threshold) in [
        ("branches", 120., 0.754877666, 0.22 + 1.6 * mature),
        ("forks", 18., 0.618034, 0.18 + 1.55 * mature),
    ] {
        let count = n(key).clamp(0., limit) as u32;
        let open = (0..count)
            .filter(|&i| (f64::from(i) * step).fract() <= threshold)
            .count();
        out[key] = open.into();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn recipe(name: &str) -> Value {
        preset_by_name(name).unwrap().recipe.clone()
    }
    fn close(p: &Value, key: &str, expected: f64) {
        let actual = p[key].as_f64().unwrap();
        assert!(
            (actual - expected).abs() < 1e-9,
            "{key} was {actual}, expected {expected}"
        );
    }
    #[test]
    fn reproduces_studio_growth_examples() {
        // Reference values from TreeGen Studio simulateGrowth at the preset seed.
        let mut p = recipe("English Oak");
        for (year, site, height, radius, leaf, description) in [
            (
                2,
                "default",
                0.9983178808469015,
                0.020000492240894684,
                "#53742f",
                "Sapling · 1.0 m",
            ),
            (
                35,
                "default",
                8.218343426091609,
                0.30776175340737666,
                "#54742f",
                "Young · 8.2 m",
            ),
            (
                35,
                "ridge",
                1.0741567435665955,
                0.029354717126330306,
                "#9a853e",
                "Sapling · 1.1 m",
            ),
            (
                35,
                "valley",
                6.43401668917396,
                0.17180847099256102,
                "#44682d",
                "Young · 6.4 m",
            ),
            (
                180,
                "default",
                10.990392904077439,
                0.5292447270629544,
                "#53742f",
                "Veteran · 11.0 m",
            ),
        ] {
            p["age"] = year.into();
            p["site"] = site.into();
            let evaluated = apply(&p);
            close(&evaluated, "height", height);
            close(&evaluated, "radius", radius);
            assert_eq!(evaluated["leaf"], leaf);
            assert_eq!(summary(&p), description);
            assert_eq!(apply(&evaluated), evaluated);
            assert_eq!(apply(&p), evaluated);
        }
    }
    #[test]
    fn supports_nested_sites_and_flat_overrides() {
        let mut p = recipe("Blue Spruce");
        p["growth"] = json!({"age":47,"soil":"sand","wind":48,"sunAngle":190,"terrain":"slope"});
        let expected = apply(&p);
        close(&expected, "height", 9.504424189823304);
        close(&expected, "leanZ", -0.0048318599623268215);
        p["site"] = "slope".into();
        assert_eq!(apply(&p), expected);
        p["age"] = 0.into();
        assert_eq!(apply(&p), p);
        p["age"] = 700.into();
        assert_eq!(age(&p), 500);
    }
    #[test]
    fn starvation_and_juvenile_buds() {
        let mut p = recipe("English Oak");
        p["growth"] = json!({"age":100,"water":0,"sunlight":0});
        let m = apply(&p);
        assert_eq!(summary(&p), "Dormant · 0.7 m");
        close(&m, "density", 0.);
        assert!(m["branches"].as_u64() < p["branches"].as_u64());
        assert!(m["forks"].as_u64() < p["forks"].as_u64());
    }
    #[test]
    fn disabled_recipes_are_unmodified() {
        let mut rock = recipe("Granite Boulder");
        rock["age"] = 12.into();
        assert_eq!(max_age(&rock), 0);
        assert_eq!(apply(&rock), rock);
        let oak = recipe("English Oak");
        assert_eq!(apply(&oak), oak);
    }
}
