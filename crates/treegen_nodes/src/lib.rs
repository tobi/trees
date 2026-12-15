//! TreeGen graph compiler and CPU mesh painter. No dependency on Bevy or a GPU.
use serde_json::Value;
use std::{f32::consts::TAU, sync::LazyLock};
mod compile;
pub mod edit;
mod light;
mod wgsl;

pub const PRESETS: &[(&str, &str)] = &[
    ("anime", "Anime canopy"),
    ("realism", "Woodland daylight"),
    ("sakura", "Cherry blossom"),
    ("woodcut", "Two-tone woodcut"),
    ("aurora", "Polar night"),
    ("ember", "Ember crown"),
    ("copper", "Patinated copper"),
    ("porcelain", "Cobalt porcelain"),
    ("gale", "Wind-carved silhouette"),
];
pub fn schema() -> &'static Value {
    &compile::SCHEMA
}
pub fn preset(slug: &str) -> Option<&'static Value> {
    static GRAPHS: LazyLock<Value> =
        LazyLock::new(|| serde_json::from_str(include_str!("../presets.json")).unwrap());
    GRAPHS.get(slug)
}
type V3 = [f32; 3];
type Slot = usize;
// Scalar and RGB operands share a register file. The compiler rejects
// mismatches and reduces every socket name to an earlier register.
#[derive(Clone, Copy)]
enum Op {
    Texture,
    Alpha,
    Grain,
    Cel(f32, f32, f32),
    U,
    V,
    Height,
    Foliage,
    Tint,
    Light(V3),
    Illumination(usize),
    NormalY,
    Radius,
    Literal(f32),
    Rgb(V3),
    Add(Slot, Slot),
    Multiply(Slot, Slot),
    Subtract(Slot, Slot),
    Min(Slot, Slot),
    Max(Slot, Slot),
    Invert(Slot),
    Scale(Slot, f32, f32),
    Range(Slot, f32, f32),
    Power(Slot, f32),
    Bands(Slot, f32),
    Wave(Slot, f32, f32),
    Noise(f32, f32),
    Lines(f32, f32, f32),
    Edge(f32),
    Linear(Slot),
    Srgb(Slot),
    Channel(Slot, usize),
    Combine(Slot, Slot, Slot),
    NormalXY(Slot, Slot, f32),
    Luma(Slot),
    Ramp(Slot, V3, V3, V3, f32),
    Mix(Slot, Slot, Slot, f32),
    Grade(Slot, f32, f32, f32),
    Product(Slot, Slot),
}
struct Field {
    sky: bool,
    dir: V3,
    radius: f32,
    strength: f32,
    grouping: f32,
}
#[derive(Default)]
struct Program {
    code: Vec<Op>,
    output: [Slot; 5],
    fields: Vec<Field>,
}
#[derive(Default)]
pub struct Graph {
    leaf: Program,
    bark: Program,
    tone: Program,
    profile: Program,
    pub unlit: bool,
}

/// A surface uses its own recipe defaults for disconnected sockets.
/// Colour and opacity stay on vertices. PBR factors are surface averages.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialOverrides {
    pub roughness: Option<f32>,
    pub metallic: Option<f32>,
    pub blend: bool,
    pub unlit: bool,
}

#[derive(Default)]
struct Sample {
    tex: V3,
    alpha: f32,
    tint: V3,
    leaf: f32,
    h: f32,
    radius: f32,
    uv: [f32; 2],
    normal: V3,
    illum: [f32; 4],
}
fn sat(v: f32) -> f32 {
    v.clamp(0., 1.)
}
fn normalize(v: V3) -> V3 {
    let len = dot(v, v).sqrt().max(1e-10);
    v.map(|c| c / len)
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn mix(a: V3, b: V3, t: f32) -> V3 {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}
fn luma(c: V3) -> f32 {
    dot(c, [0.2126, 0.7152, 0.0722])
}
fn linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb(v: f32) -> f32 {
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1. / 2.4) - 0.055
    }
}
fn smooth(x: f32, lo: f32, hi: f32) -> f32 {
    if hi == lo {
        return f32::from(x >= lo);
    }
    let t = sat((x - lo) / (hi - lo));
    t * t * (3. - 2. * t)
}
// At most 40 nodes per stage, with up to three stages linked.
// Slot zero supplies defaults for unconnected wires.
type Registers = [V3; 121];
impl Program {
    fn run(&self, s: &Sample, r: &mut Registers) {
        use Op::*;
        let [u, v] = s.uv;
        for (i, &op) in self.code.iter().enumerate() {
            let x = |j: usize| r[j][0];
            let number = |n: f32| [n.clamp(-64., 64.), 0., 0.];
            let out = match op {
                Texture => s.tex,
                Alpha => number(s.alpha),
                Grain => number(luma(s.tex)),
                Cel(k, lo, hi) => number((smooth(luma(s.tex), lo, hi) * k).round() / k),
                U => number(u),
                V => number(v),
                Height => number(s.h),
                Foliage => number(s.leaf),
                Tint => s.tint,
                Light(dir) => number(dot(s.normal, dir).max(0.)),
                Illumination(j) => number(s.illum[j]),
                NormalY => number(s.normal[1] * 0.5 + 0.5),
                Radius => number(s.radius),
                Literal(v) => number(v),
                Rgb(c) => c,
                Add(a, b) => number(x(a) + x(b)),
                Multiply(a, b) => number(x(a) * x(b)),
                Subtract(a, b) => number(x(a) - x(b)),
                Min(a, b) => number(x(a).min(x(b))),
                Max(a, b) => number(x(a).max(x(b))),
                Invert(a) => number(1. - x(a)),
                Scale(a, k, b) => number(x(a) * k + b),
                Range(a, lo, hi) => number(smooth(x(a), lo, hi)),
                Power(a, k) => number(sat(x(a)).powf(k)),
                Bands(a, k) => number((sat(x(a)) * k).round() / k),
                Wave(a, k, p) => number(0.5 + 0.5 * (TAU * (x(a) * k + p)).sin()),
                Noise(k, p) => {
                    let u = (u * k + p) * TAU;
                    let v = (v * k + p) * TAU;
                    number(
                        0.5 + 0.32 * (u + 1.7 * v.sin()).sin() * (v + u.sin()).cos()
                            + 0.18 * (2. * u + 3. * v).sin(),
                    )
                }
                Lines(dx, dy, width) => number(f32::from((u * dx + v * dy).rem_euclid(1.) < width)),
                Edge(t) => number(f32::from(u.min(v).min(1. - u).min(1. - v) < t)),
                Linear(a) => r[a].map(linear),
                Srgb(a) => r[a].map(srgb),
                Channel(a, i) => number(r[a][i]),
                Combine(a, b, c) => [x(a), x(b), x(c)].map(sat),
                NormalXY(a, b, k) => normalize([x(a) * k, x(b) * k, 1.]).map(|v| v * 0.5 + 0.5),
                Luma(a) => number(luma(r[a])),
                Ramp(a, low, mid, high, split) => {
                    let t = sat(x(a));
                    if t < split {
                        mix(low, mid, t / split)
                    } else {
                        mix(mid, high, (t - split) / (1. - split))
                    }
                }
                Mix(a, b, m, k) => mix(r[a], r[b], if m == 0 { k } else { k * sat(x(m)) }),
                Grade(a, sat_k, contrast, bias) => {
                    let y = luma(r[a]);
                    r[a].map(|c| sat((y + (c - y) * sat_k - 0.5) * contrast + 0.5 + bias))
                }
                Product(a, b) => [0, 1, 2].map(|j| r[a][j] * r[b][j]),
            };
            r[i + 1] = out;
        }
    }
    // A profile is a height-dependent similarity transform in the XZ plane.
    fn section(&self, p: V3, span: f32, r: &mut Registers) -> [f32; 4] {
        let h = sat(p[1] / span);
        self.run(
            &Sample {
                h,
                ..Default::default()
            },
            r,
        );
        let [dx, dz, twist, spread, _] = self.output;
        let (sin, cos) = (TAU * h * r[twist][0].clamp(-1., 1.)).sin_cos();
        let scale = 1. + h * r[spread][0].clamp(-0.85, 2.);
        let a = cos * scale;
        let b = sin * scale;
        [
            a * p[0] - b * p[2] + h * span * r[dx][0].clamp(-0.6, 0.6),
            b * p[0] + a * p[2] + h * span * r[dz][0].clamp(-0.6, 0.6),
            a,
            b,
        ]
    }
}
impl Graph {
    /// Pass linear RGBA colours, positions in metres, unit normals and UVs.
    /// Use the same maximum Y coordinate for wood and foliage. Every array
    /// must have the same length. The method does not allocate per vertex.
    pub fn apply(
        &self,
        leaf: bool,
        span: f32,
        positions: &mut [V3],
        normals: &mut [V3],
        colors: &mut [[f32; 4]],
        uv: &[[f32; 2]],
    ) -> MaterialOverrides {
        let mut material = MaterialOverrides {
            unlit: self.unlit,
            ..Default::default()
        };
        let paint = if leaf { &self.leaf } else { &self.bark };
        if positions.is_empty()
            || (paint.code.is_empty() && self.tone.code.is_empty() && self.profile.code.is_empty())
        {
            return material;
        }
        assert_eq!(positions.len(), normals.len());
        assert_eq!(positions.len(), colors.len());
        assert_eq!(positions.len(), uv.len());
        let span = span.max(0.001);
        let mut regs = [[0.; 3]; 121];
        let blade = self.profile.output[4];
        // Detect blade boundaries once before deformation. The scale and all
        // canopy lighting passes then operate on the same leaves.
        let stride = if leaf && (blade != 0 || self.tone.fields.iter().any(|f| f.grouping > 0.)) {
            light::blade_stride(positions, uv)
        } else {
            None
        };
        if blade != 0
            && let Some(stride) = stride
        {
            for row in positions.chunks_exact_mut(stride) {
                let base = row[1];
                self.profile.run(
                    &Sample {
                        h: sat(base[1] / span),
                        ..Default::default()
                    },
                    &mut regs,
                );
                let scale = regs[blade][0].clamp(0.1, 4.);
                for p in row {
                    *p = mix(base, *p, scale);
                }
            }
        }
        let fields: Vec<_> = if leaf {
            self.tone
                .fields
                .iter()
                .map(|f| light::field(positions, f, stride))
                .collect()
        } else {
            vec![]
        };
        let warp = self.profile.output[..4].iter().any(|&id| id != 0);
        let [albedo, alpha, ao, roughness, metallic] = paint.output;
        // A large crown may have millions of vertices. Accumulate at double
        // precision so the material remains stable as mesh resolution changes.
        let (mut rough_sum, mut metal_sum) = (0.0_f64, 0.0_f64);
        let tint = self.tone.output[0];
        for (i, p) in positions.iter_mut().enumerate() {
            let n = &mut normals[i];
            let c = &mut colors[i];
            let base = [c[0], c[1], c[2]];
            let mut sample = Sample {
                h: sat(p[1] / span),
                leaf: f32::from(leaf),
                normal: *n,
                radius: (p[0] * p[0] + p[2] * p[2]).sqrt() / span,
                uv: uv[i],
                alpha: c[3],
                tint: base,
                ..Default::default()
            };
            let mut result = base;
            if tint != 0 {
                for (j, f) in self.tone.fields.iter().enumerate() {
                    sample.illum[j] = if leaf {
                        fields[j][i]
                    } else {
                        sat(0.25 + 0.5 * sample.h + 0.25 * dot(*n, f.dir))
                    };
                }
                self.tone.run(&sample, &mut regs);
                result = regs[tint];
            }
            if !paint.code.is_empty() {
                sample.tex = base.map(srgb);
                paint.run(&sample, &mut regs);
                if albedo != 0 {
                    let rgb = regs[albedo].map(linear);
                    result = if tint == 0 {
                        rgb
                    } else {
                        [0, 1, 2].map(|j| result[j] * rgb[j])
                    };
                }
                if ao != 0 {
                    result = result.map(|v| v * sat(regs[ao][0]));
                }
                if alpha != 0 {
                    c[3] *= sat(regs[alpha][0]);
                    material.blend |= c[3] < 1.;
                }
                if roughness != 0 {
                    rough_sum += f64::from(sat(regs[roughness][0]));
                }
                if metallic != 0 {
                    metal_sum += f64::from(sat(regs[metallic][0]));
                }
            }
            c[..3].copy_from_slice(&result);
            if warp {
                let eps = 0.0002 * span;
                let [x1, z1, ..] = self
                    .profile
                    .section([p[0], p[1] + eps, p[2]], span, &mut regs);
                let [x, z, a, b] = self.profile.section(*p, span, &mut regs);
                p[0] = x;
                p[2] = z;
                let det = a * a + b * b;
                let nx = (a * n[0] - b * n[2]) / det;
                let nz = (b * n[0] + a * n[2]) / det;
                *n = normalize([nx, n[1] - nx * (x1 - x) / eps - nz * (z1 - z) / eps, nz]);
            }
        }
        let count = positions.len() as f64;
        material.roughness = (roughness != 0).then_some((rough_sum / count) as f32);
        material.metallic = (metallic != 0).then_some((metal_sum / count) as f32);
        material
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn leaf_cards(rows: usize) -> (Vec<V3>, Vec<[f32; 2]>) {
        let mut points = Vec::new();
        let mut uv = Vec::new();
        for base in [[1., 0., 2.], [-1., 0.5, 1.]] {
            for i in 0..rows {
                let t = i as f32 / (rows - 1) as f32;
                for u in [0., 0.5, 1.] {
                    points.push([base[0] + u - 0.5, base[1] + t, base[2]]);
                    uv.push([u, t]);
                }
            }
        }
        (points, uv)
    }

    #[test]
    fn cutouts_scale_around_each_petiole_and_leave_other_geometry_alone() {
        let graph = Graph::compile(&json!({"version":1, "vertex":[
            {"id":"factor","type":"value","params":{"value":2}},
            {"id":"out","type":"vertex","inputs":{"blade":"factor"}}
        ]}))
        .unwrap();
        for rows in [3, 5, 9] {
            let (original, mut uv) = leaf_cards(rows);
            let mut n = vec![[0., 0., 1.]; original.len()];
            let mut c = vec![[1.; 4]; original.len()];
            let mut p = original.clone();
            graph.apply(true, 2., &mut p, &mut n, &mut c, &uv);
            for (i, &v) in original.iter().enumerate() {
                let start = i / (3 * rows) * (3 * rows);
                let base = original[start + 1];
                assert_eq!(p[i], mix(base, v, 2.));
            }
            p.clone_from(&original);
            graph.apply(false, 2., &mut p, &mut n, &mut c, &uv);
            assert_eq!(p, original);
            // A valid first leaf followed by unrelated triangles is not a
            // uniform collection of cards.
            uv.last_mut().unwrap()[0] = 0.75;
            graph.apply(true, 2., &mut p, &mut n, &mut c, &uv);
            assert_eq!(p, original);
        }
    }

    #[test]
    fn geometric_blades_still_group_without_a_uv_grid() {
        let (mut p, mut uv) = leaf_cards(5);
        uv.fill([0.; 2]);
        assert_eq!(light::blade_stride(&p, &uv), None);
        for leaf in p.chunks_exact_mut(15) {
            for i in [0, 12] {
                leaf[i] = leaf[i + 1];
                leaf[i + 2] = leaf[i + 1];
            }
        }
        assert_eq!(light::blade_stride(&p, &uv), Some(15));
    }

    #[test]
    fn canopy_grouping_uses_card_boundaries_without_blade_scaling() {
        let (mut p, uv) = leaf_cards(9);
        let mut n = vec![[0., 0., 1.]; p.len()];
        for kind in ["canopy", "sky"] {
            let mut paint = |grouping| {
                let graph = Graph::compile(&json!({"version":1, "vertex":[
                    {"id":"light","type":kind,"params":{"grouping":grouping,"radius":0.16}},
                    {"id":"color","type":"rgb","inputs":{"red":"light"}},
                    {"id":"out","type":"vertex","inputs":{"tint":"color"}}
                ]}))
                .unwrap();
                let mut c = vec![[1.; 4]; p.len()];
                graph.apply(true, 2., &mut p, &mut n, &mut c, &uv);
                c
            };
            let original = paint(0.);
            let grouped = paint(1.);
            assert_ne!(original, grouped);
            for (before, after) in original.chunks_exact(27).zip(grouped.chunks_exact(27)) {
                let mean = before.iter().map(|v| v[0]).sum::<f32>() / 27.;
                assert!(after.iter().all(|v| (v[0] - mean).abs() < 1e-5));
            }
        }
    }

    #[test]
    fn scalar_outputs_average_clamped_samples_and_keep_vertex_alpha() {
        let graph = Graph::compile(&json!({
            "version": 1, "leaf": [
                {"id":"u","type":"u"}, {"id":"v","type":"v"},
                {"id":"out","type":"surface","inputs":{"metallic":"u","roughness":"v","opacity":"u"}}
            ]
        })).unwrap();
        let mut p = [[0.; 3]; 3];
        let mut n = [[0., 1., 0.]; 3];
        let mut c = [[1.; 4]; 3];
        let uv = [[-1., 0.25], [0.5, 2.], [1., 0.625]];
        let mat = graph.apply(true, 1., &mut p, &mut n, &mut c, &uv);
        assert_eq!(mat.roughness, Some(0.625));
        assert_eq!(mat.metallic, Some(0.5));
        assert_eq!(c.map(|v| v[3]), [0., 0.5, 1.]);
        assert!(mat.blend && !mat.unlit);
        let bark = graph.apply(false, 1., &mut p, &mut n, &mut [[1.; 4]; 3], &uv);
        assert_eq!(bark, MaterialOverrides::default());
    }

    #[test]
    fn presets_compile_and_paint() {
        for &(slug, name) in PRESETS {
            let example = preset(slug).unwrap();
            assert_eq!(example["name"], name);
            let graph = Graph::compile(&json!(slug)).unwrap_or_else(|err| panic!("{slug}: {err}"));
            assert_eq!(graph.unlit, example["output"]["unlit"] == true);
            for leaf in [false, true] {
                let mut p = [[0., 0., 0.], [0.2, 1., 0.], [-0.5, 0.33, 0.4]];
                let mut n = [[0., 1., 0.], [1., 0., 0.], [0., 0., 1.]];
                let mut c = [[0.2, 0.5, 0.3, 1.]; 3];
                graph.apply(leaf, 1., &mut p, &mut n, &mut c, &[[0.5, 0.33]; 3]);
                assert!(c.iter().flatten().all(|v| (0.0..=1.0).contains(v)));
                assert!(p.iter().flatten().all(|v| v.is_finite()));
                assert!(n.iter().all(|v| (dot(*v, *v) - 1.).abs() < 1e-5));
                assert_eq!(p[0], [0., 0., 0.]);
                assert_ne!(c, [[0.2, 0.5, 0.3, 1.]; 3]);
            }
        }
    }
    #[test]
    fn profile_uses_shared_constants_and_transports_normals() {
        let graph = Graph::compile(&json!({"version":1,"leaf":[
 {"id":"amount","type":"value","params":{"value":0.2}},
 {"id":"out","type":"surface"}],
 "vertex":[{"id":"out","type":"vertex","inputs":{"bend":"leaf:amount"}}]}))
        .unwrap();
        let mut pos = [[0., 0.5, 0.]];
        let mut nor = [[1., 0., 0.]];
        graph.apply(false, 1., &mut pos, &mut nor, &mut [[1.; 4]], &[[0.; 2]]);
        assert_eq!(pos[0], [0.1, 0.5, 0.]);
        assert!(dot(nor[0], [0.2, 1., 0.]).abs() < 0.001);
    }
    #[test]
    fn cycles_bad_types_and_unknowns_fail_closed() {
        for nodes in [
            json!([{"id":"n","type":"add","inputs":{"a":"n"}},{"id":"out","type":"vertex"}]),
            json!([{"id":"out","type":"vertex","inputs":{"tint":"no_such_node"}}]),
            json!([{"id":"n","type":"value"},{"id":"out","type":"vertex","inputs":{"tint":"n"}}]),
            json!([{"id":"n","type":"value","params":{"value":99}},{"id":"out","type":"vertex"}]),
            json!([{"id":"n","type":"texel"},{"id":"out","type":"vertex"}]),
            json!([{"id":"n","type":"normalY"},{"id":"out","type":"vertex","inputs":{"bend":"n"}}]),
            json!([{"id":"n","type":"value"},{"id":"n","type":"vertex"}]),
        ] {
            assert!(
                Graph::compile(&json!({"version":1,"vertex":nodes})).is_err(),
                "{nodes}"
            );
        }
    }
    #[test]
    fn disconnected_or_muted_graph_leaves_input_unchanged() {
        for graph in [
            json!(false),
            Value::Null,
            json!({"version":1,"output":{"vertex":false},"vertex":[
 {"id":"pink","type":"color","params":{"color":"#ffaabb"}},
 {"id":"out","type":"vertex","inputs":{"tint":"pink"}}]}),
        ] {
            let mut c = [[0.5; 4]];
            Graph::compile(&graph).unwrap().apply(
                true,
                1.,
                &mut [[0.; 3]],
                &mut [[0., 1., 0.]],
                &mut c,
                &[[0.; 2]],
            );
            assert_eq!(c, [[0.5; 4]]);
        }
    }
}
