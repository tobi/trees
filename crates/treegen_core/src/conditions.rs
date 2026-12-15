//! Evaluate condition parameters on a copy so changing habit is reversible.
use super::*;
pub const HABITS: [&str; 14] = [
    "natural",
    "sapling",
    "old",
    "windswept",
    "winter",
    "dead",
    "charred",
    "lightning",
    "storm",
    "snow",
    "moss",
    "pollarded",
    "pruned",
    "uprooted",
];
pub fn evaluate(source: &Value) -> Value {
    let mut p = source.clone();
    let n = |key: &str| num(source, key, 0.);
    let mut scale = |pairs: &[(&str, f32)]| {
        for &(k, v) in pairs {
            p[k] = (n(k) * v).into();
        }
    };
    match source["habit"].as_str().unwrap_or_default() {
        "sapling" => {
            scale(&[
                ("height", 0.63),
                ("radius", 0.38),
                ("bend", 0.48),
                ("spread", 0.68),
                ("flare", 0.4),
                ("leafSize", 1.15),
            ]);
            p["lift"] = (n("lift") + 0.16).min(1.).into();
            p["branches"] = (n("branches") * 0.58).round().max(5.).into();
            p["forks"] = (n("forks") - 2.).max(3.).into();
        }
        "old" => scale(&[
            ("radius", 1.43),
            ("spread", 1.14),
            ("bend", 1.36),
            ("twist", 1.22),
            ("flare", 1.35),
            ("density", 0.78),
        ]),
        "windswept" => {
            scale(&[("lift", 0.68)]);
            p["lean"] = (n("lean") + 0.23).into();
        }
        "winter" => p["density"] = 0.into(),
        "dead" => {
            scale(&[("density", 0.), ("bend", 1.29), ("twist", 1.33)]);
            p["forks"] = (n("forks") - 3.).max(3.).into();
            p["bark"] = "#897b66".into();
        }
        "charred" => {
            scale(&[("density", 0.), ("radius", 0.91)]);
            p["forks"] = 3.into();
            p["bark"] = "#342e2b".into();
            p["ridges"] = 1.88.into();
        }
        "lightning" => {
            scale(&[("density", 0.55)]);
            p["lean"] = (n("lean") - 0.065).into();
        }
        "storm" => {
            scale(&[("density", 0.62)]);
            p["lean"] = (n("lean") + 0.19).into();
            p["droop"] = (n("droop") + 0.21).into();
        }
        "snow" => p["droop"] = (n("droop") + 0.13).into(),
        "moss" => scale(&[("flare", 1.17)]),
        "pollarded" => {
            p["start"] = 0.58.into();
            p["branches"] = (n("branches") * 0.48).round().max(5.).into();
        }
        "pruned" => {
            scale(&[("spread", 0.8), ("twist", 0.75), ("density", 1.21)]);
            p["start"] = n("start").max(0.43).into();
        }
        "uprooted" => scale(&[("density", 0.59), ("flare", 1.4)]),
        _ => {}
    }
    p
}
pub fn finish(m: &mut Model, habit: &str, h: f32) {
    if !matches!(habit, "snow" | "moss" | "uprooted") {
        return;
    }
    for (s, leaf) in [(&mut m.wood, false), (&mut m.foliage, true)] {
        if leaf && habit == "moss" {
            continue;
        }
        for ((v, n), col) in s
            .positions
            .iter_mut()
            .zip(&mut s.normals)
            .zip(&mut s.colors)
        {
            if habit == "uprooted" {
                let rot = Quat::from_rotation_z(-1.32);
                *v = (rot * Vec3::from(*v)).to_array();
                v[1] = v[1].max(0.001 * h);
                *n = (rot * Vec3::from(*n)).to_array();
                continue;
            }
            let [x, y, z] = v.map(|v| v / h);
            let grain = (67. * x + 19. * z + (47. * y).sin()).sin() * (36. * z + 8. * y).cos()
                + 0.38 * (145. * z + 39. * x).sin();
            let frost = habit == "snow";
            let mask = if frost {
                (n[1] + if leaf { 0.09 } else { -0.24 } + 0.26 * grain) * 2.6
            } else {
                0.68 - y * 1.23 + 0.57 * n[1] + 0.72 * grain + 0.24 * n[2]
            }
            .clamp(0., 1.);
            let thickness = mask * if frost { 0.0031 } else { 0.0018 } * h;
            if y > 0.002 {
                v[0] += thickness * n[0];
                v[1] += thickness * n[1].max(0.);
                v[2] += thickness * n[2];
            }
            let light = (0.84 + grain * 0.13 + 0.22 * y).clamp(0., 1.);
            let tint = if frost {
                Vec3::new(1., 1., 1.07) * light * if leaf { 0.94 } else { 1.31 }
            } else {
                Vec3::new(0.22, light * 0.48, 0.09)
            };
            let c = Vec3::new(col[0], col[1], col[2])
                .lerp(tint, mask)
                .min(Vec3::ONE);
            *col = c.extend(1.).to_array();
        }
    }
}
