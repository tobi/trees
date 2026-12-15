//! Lower validated instructions into straight-line WGSL. Socket names, IDs,
//! labels and other user-provided strings never enter the shader source.
use super::{Graph, Op, Program, Slot, V3};
use std::fmt::Write;

const HELPERS: &str = r#"
fn graph_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}
fn graph_linear(c: vec3<f32>) -> vec3<f32> {
    let t = max((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(0.));
    return select(pow(t, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}
fn graph_srgb(c: vec3<f32>) -> vec3<f32> {
    let t = pow(max(c, vec3<f32>(0.)), vec3<f32>(1. / 2.4));
    return select(1.055 * t - vec3<f32>(0.055), c * 12.92, c <= vec3<f32>(0.0031308));
}
fn graph_range(x: f32, lo: f32, hi: f32) -> f32 {
    let delta = hi - lo;
    if (delta == 0.) { return step(lo, x); }
    let t = saturate((x - lo) / delta);
    return t * t * (3. - 2. * t);
}
fn graph_bands(x: f32, k: f32) -> f32 {
    return floor(saturate(x) * k + 0.5) / k;
}
fn graph_noise(uv: vec2<f32>, k: f32, phase: f32) -> f32 {
    let q = (uv * k + vec2<f32>(phase)) * 6.283185307179586;
    return 0.5 + 0.32 * sin(q.x + 1.7 * sin(q.y)) * cos(q.y + sin(q.x))
               + 0.18 * sin(2. * q.x + 3. * q.y);
}
fn graph_ramp(x: f32, lo: vec3<f32>, mid: vec3<f32>, hi: vec3<f32>, split: f32) -> vec3<f32> {
    let t = saturate(x);
    if (t < split) { return mix(lo, mid, t / split); }
    return mix(mid, hi, (t - split) / (1. - split));
}
fn graph_grade(c: vec3<f32>, amount: f32, contrast: f32, bias: f32) -> vec3<f32> {
    let y = vec3<f32>(graph_luma(c));
    return saturate((y + (c - y) * amount - vec3<f32>(0.5)) * contrast + vec3<f32>(0.5 + bias));
}
"#;

// The schema bounds all numerical parameters. Use round-tripping decimal
// literals with an f32 suffix so integer-looking values also have a type.
fn f(v: f32) -> String {
    debug_assert!(v.is_finite());
    format!("{v:?}f")
}

fn rgb([r, g, b]: V3) -> String {
    format!("vec3<f32>({}, {}, {})", f(r), f(g), f(b))
}

// An unwired socket reads zero in the type expected by its consumer.
fn x(slot: Slot) -> String {
    if slot == 0 {
        "0.0f".into()
    } else {
        format!("g{slot}")
    }
}
fn c(slot: Slot) -> String {
    if slot == 0 {
        "vec3<f32>(0.)".into()
    } else {
        x(slot)
    }
}

impl Program {
    fn lower(&self, out: &mut String, outputs: &[Slot]) {
        use Op::*;
        // Inputs always precede their users. Walk backwards to omit unrelated
        // work such as blade sizing in the per-vertex section transform.
        let mut live = [false; 121];
        for &slot in outputs {
            live[slot] = true;
        }
        let mut texture = false;
        for (i, &op) in self.code.iter().enumerate().rev() {
            if !live[i + 1] {
                continue;
            }
            let sources = match op {
                Combine(a, b, m) | Mix(a, b, m, _) => [a, b, m],
                Add(a, b)
                | Multiply(a, b)
                | Subtract(a, b)
                | Min(a, b)
                | Max(a, b)
                | NormalXY(a, b, _)
                | Product(a, b) => [a, b, 0],
                Invert(a)
                | Scale(a, ..)
                | Range(a, ..)
                | Power(a, _)
                | Bands(a, _)
                | Wave(a, ..)
                | Linear(a)
                | Srgb(a)
                | Channel(a, _)
                | Luma(a)
                | Ramp(a, ..)
                | Grade(a, ..) => [a, 0, 0],
                Texture | Grain | Cel(..) => {
                    texture = true;
                    continue;
                }
                Alpha | U | V | Height | Foliage | Tint | Light(_) | Illumination(_) | NormalY
                | Radius | Literal(_) | Rgb(_) | Noise(..) | Lines(..) | Edge(_) => continue,
            };
            for src in sources {
                live[src] = true;
            }
        }
        if texture {
            out.push_str("    let graph_tex = graph_srgb(base);\n");
        }
        for (i, &op) in self.code.iter().enumerate() {
            if !live[i + 1] {
                continue;
            }
            // Only scalar operations which could exceed the register range
            // need a clamp. All RGB operators keep their own colour semantics.
            let expr = match op {
                Texture => "graph_tex".into(),
                Alpha => "1.0f".into(),
                Grain => "graph_luma(graph_tex)".into(),
                Cel(k, lo, hi) => format!(
                    "graph_bands(graph_range(graph_luma(graph_tex), {}, {}), {})",
                    f(lo),
                    f(hi),
                    f(k)
                ),
                U => "clamp(uv.x, -64., 64.)".into(),
                V => "clamp(uv.y, -64., 64.)".into(),
                Height => "h".into(),
                Foliage => "select(0.0f, 1.0f, leaf)".into(),
                Tint => "base".into(),
                Light(dir) => format!("max(dot(n, {}), 0.)", rgb(dir)),
                Illumination(j) => format!(
                    "select(saturate(0.25 + 0.5 * h + 0.25 * dot(n, {})), illum[{j}u], leaf)",
                    rgb(self.fields[j].dir)
                ),
                NormalY => "n.y * 0.5 + 0.5".into(),
                Radius => "clamp(radius, -64., 64.)".into(),
                Literal(v) => f(v),
                Rgb(v) => rgb(v),
                Add(a, b) => format!("clamp({} + {}, -64., 64.)", x(a), x(b)),
                Multiply(a, b) => format!("clamp({} * {}, -64., 64.)", x(a), x(b)),
                Subtract(a, b) => format!("clamp({} - {}, -64., 64.)", x(a), x(b)),
                Min(a, b) => format!("min({}, {})", x(a), x(b)),
                Max(a, b) => format!("max({}, {})", x(a), x(b)),
                Invert(a) => format!("min(1. - {}, 64.)", x(a)),
                Scale(a, k, b) => format!("clamp({} * {} + {}, -64., 64.)", x(a), f(k), f(b)),
                Range(a, lo, hi) => format!("graph_range({}, {}, {})", x(a), f(lo), f(hi)),
                Power(a, k) => format!("pow(saturate({}), {})", x(a), f(k)),
                Bands(a, k) => format!("graph_bands({}, {})", x(a), f(k)),
                Wave(a, k, phase) => format!(
                    "0.5 + 0.5 * sin(6.283185307179586 * ({} * {} + {}))",
                    x(a),
                    f(k),
                    f(phase)
                ),
                Noise(k, phase) => format!("graph_noise(uv, {}, {})", f(k), f(phase)),
                Lines(dx, dy, width) => format!(
                    "select(0.0f, 1.0f, fract(uv.x * {} + uv.y * {}) < {})",
                    f(dx),
                    f(dy),
                    f(width)
                ),
                Edge(t) => format!(
                    "select(0.0f, 1.0f, min(min(uv.x, uv.y), min(1. - uv.x, 1. - uv.y)) < {})",
                    f(t)
                ),
                Linear(a) => format!("graph_linear({})", c(a)),
                Srgb(a) => format!("graph_srgb({})", c(a)),
                Channel(a, j) => format!("{}[{j}u]", c(a)),
                Combine(a, b, d) => format!("saturate(vec3<f32>({}, {}, {}))", x(a), x(b), x(d)),
                NormalXY(a, b, k) => format!(
                    "normalize(vec3<f32>({} * {}, {} * {}, 1.)) * 0.5 + vec3<f32>(0.5)",
                    x(a),
                    f(k),
                    x(b),
                    f(k)
                ),
                Luma(a) => format!("graph_luma({})", c(a)),
                Ramp(a, lo, mid, hi, split) => format!(
                    "graph_ramp({}, {}, {}, {}, {})",
                    x(a),
                    rgb(lo),
                    rgb(mid),
                    rgb(hi),
                    f(split)
                ),
                Mix(a, b, m, k) => {
                    let t = if m == 0 {
                        f(k)
                    } else {
                        format!("{} * saturate({})", f(k), x(m))
                    };
                    format!("mix({}, {}, {t})", c(a), c(b))
                }
                Grade(a, amount, contrast, bias) => format!(
                    "graph_grade({}, {}, {}, {})",
                    c(a),
                    f(amount),
                    f(contrast),
                    f(bias)
                ),
                Product(a, b) => format!("{} * {}", c(a), c(b)),
            };
            writeln!(out, "    let g{} = {expr};", i + 1).unwrap();
        }
    }

    fn blade(&self, out: &mut String) {
        out.push_str("fn graph_blade(h: f32) -> f32 {\n");
        let blade = self.output[4];
        if blade == 0 {
            out.push_str("    return 1.;\n");
        } else {
            self.lower(out, &[blade]);
            writeln!(out, "    return clamp({}, 0.1, 4.);", x(blade)).unwrap();
        }
        out.push_str("}\n");
    }

    fn emit_section(&self, out: &mut String) {
        out.push_str("fn graph_section(p: vec3<f32>, span: f32) -> vec4<f32> {\n");
        if self.output[..4].iter().all(|&slot| slot == 0) {
            out.push_str("    return vec4<f32>(p.xz, 1., 0.);\n}\n");
            return;
        }
        out.push_str("    let extent = max(span, 0.001);\n    let h = saturate(p.y / extent);\n");
        self.lower(out, &self.output[..4]);
        let [dx, dz, twist, spread, _] = self.output.map(x);
        writeln!(
            out,
            "    let angle = 6.283185307179586 * h * clamp({twist}, -1., 1.);
    let scale = 1. + h * clamp({spread}, -0.85, 2.);
    let a = cos(angle) * scale;
    let b = sin(angle) * scale;
    let offset = h * extent * clamp(vec2<f32>({dx}, {dz}), vec2<f32>(-0.6), vec2<f32>(0.6));
    let pos = vec2<f32>(a * p.x - b * p.z, b * p.x + a * p.z);
    return vec4<f32>(pos + offset, a, b);
}}"
        )
        .unwrap();
    }

    fn surface(&self, out: &mut String, tinted: bool) {
        let [albedo, _, ao, roughness, metal] = self.output;
        self.lower(out, &[albedo, ao, roughness, metal]);
        if albedo != 0 {
            let product = if tinted { "result * " } else { "" };
            writeln!(out, "    result = {product}graph_linear({});", c(albedo)).unwrap();
        }
        if ao != 0 {
            writeln!(out, "    result = result * saturate({});", x(ao)).unwrap();
        }
        let rough = if roughness == 0 {
            "-1.".into()
        } else {
            format!("saturate({})", x(roughness))
        };
        let metal = x(metal);
        writeln!(
            out,
            "    return GraphPaint(result, {rough}, saturate({metal}));"
        )
        .unwrap();
    }
}

impl Graph {
    /// Canopy and sky fields in the order expected by graph_paint's illum
    /// vector. Each entry contains sky mode, direction, radius, strength and
    /// grouping. Only leaf samples need a spatial field.
    pub fn gpu_fields(&self) -> impl Iterator<Item = (bool, [f32; 3], f32, f32, f32)> + '_ {
        self.tone
            .fields
            .iter()
            .map(|v| (v.sky, v.dir, v.radius, v.strength, v.grouping))
    }

    /// Emit the blade, section and paint functions for the GPU renderer.
    /// Supply normalized heights and normals, and linear RGB from opaque vertices.
    /// Paint returns colour, roughness (-1 uses the recipe default) and metallic.
    /// A connected opacity socket requires the renderer with alpha blending.
    pub fn wgsl(&self) -> Option<String> {
        if self.leaf.output[1] != 0 || self.bark.output[1] != 0 {
            return None;
        }
        let mut out = HELPERS.to_owned();
        self.profile.blade(&mut out);
        self.profile.emit_section(&mut out);
        out.push_str("struct GraphPaint {rgb:vec3<f32>, rough:f32, metal:f32}\nfn graph_paint(base: vec3<f32>, leaf: bool, h: f32, radius: f32, uv: vec2<f32>, n: vec3<f32>, illum: vec4<f32>) -> GraphPaint {\n    var result = base;\n");
        let tint = self.tone.output[0];
        if tint != 0 {
            out.push_str("    {\n");
            self.tone.lower(&mut out, &[tint]);
            writeln!(out, "    result = {};\n    }}", c(tint)).unwrap();
        }
        out.push_str("    if (leaf) {\n");
        self.leaf.surface(&mut out, tint != 0);
        out.push_str("    } else {\n");
        self.bark.surface(&mut out, tint != 0);
        out.push_str("    }\n}\n");
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PRESETS, schema};
    use serde_json::json;

    #[test]
    fn all_presets_expose_the_shader_contract() {
        for &(slug, _) in PRESETS {
            let graph = Graph::compile(&json!(slug)).unwrap();
            let source = graph.wgsl().unwrap();
            for name in ["graph_blade", "graph_section", "graph_paint"] {
                assert_eq!(source.matches(&format!("fn {name}(")).count(), 1, "{slug}");
            }
            assert!(!source.contains("NaN") && !source.contains("inf"));
            assert!(graph.gpu_fields().count() <= 4);
        }
    }

    #[test]
    fn every_node_can_lower_with_unwired_inputs() {
        for (kind, spec) in schema().as_object().unwrap() {
            if spec["output"].is_null() {
                continue;
            }
            let vertex = matches!(spec["scope"].as_str(), Some("vertex" | "profile"));
            let stage = if vertex { "vertex" } else { "leaf" };
            let mut rows = vec![json!({"id":"user_node", "type":kind})];
            let inputs = match (vertex, spec["output"] == "color") {
                (false, false) => json!({"roughness":"user_node"}),
                (false, true) => json!({"albedo":"user_node"}),
                (true, true) => json!({"tint":"user_node"}),
                (true, false) => {
                    rows.push(json!({"id":"color", "type":"rgb", "inputs":{"red":"user_node"}}));
                    json!({"tint":"color"})
                }
            };
            let output = if vertex { "vertex" } else { "surface" };
            rows.push(json!({"id":"out", "type":output, "inputs":inputs}));
            let graph = Graph::compile(&json!({"version":1, (stage):rows})).unwrap();
            let source = graph.wgsl().unwrap();
            assert!(source.contains("let g1 = "), "{kind}");
            assert!(!source.contains("user_node") && !source.contains("g0"));
        }
    }

    #[test]
    fn opacity_falls_back_unless_the_paint_stage_is_muted() {
        let mut recipe = json!({"version":1, "leaf":[
            {"id":"a","type":"alpha"},
            {"id":"out","type":"surface","inputs":{"opacity":"a"}}
        ]});
        assert!(Graph::compile(&recipe).unwrap().wgsl().is_none());
        recipe["output"] = json!({"leaf":false});
        assert_eq!(
            Graph::compile(&recipe).unwrap().wgsl(),
            Graph::default().wgsl()
        );
    }

    #[test]
    fn sky_and_canopy_order_matches_the_illumination_lanes() {
        let graph = Graph::compile(&json!({"version":1, "vertex":[
            {"id":"sun","type":"canopy","params":{"azimuth":0,"elevation":0,"shade":2,"radius":0.1,"grouping":0.2}},
            {"id":"sky","type":"sky","params":{"density":1,"radius":0.08,"grouping":0.8}},
            {"id":"lit","type":"add","inputs":{"a":"sky","b":"sun"}},
            {"id":"t","type":"rgb","inputs":{"red":"lit"}},
            {"id":"out","type":"vertex","inputs":{"tint":"t"}}
        ]})).unwrap();
        assert_eq!(
            graph.gpu_fields().collect::<Vec<_>>(),
            [
                (true, [0., 1., 0.], 0.08, 1., 0.8),
                (false, [0., 0., 1.], 0.1, 2., 0.2)
            ]
        );
        let source = graph.wgsl().unwrap();
        assert!(source.contains("illum[0u]") && source.contains("illum[1u]"));
    }

    #[test]
    fn metallic_is_evaluated_per_vertex_and_equal_ranges_are_guarded() {
        let graph = Graph::compile(&json!({"version":1, "leaf":[
            {"id":"coordinate","type":"u"},
            {"id":"threshold","type":"range","params":{"low":0.5,"high":0.5}},
            {"id":"out","type":"surface","inputs":{"metallic":"coordinate","roughness":"threshold"}}
        ]}))
        .unwrap();
        let source = graph.wgsl().unwrap();
        assert!(source.contains("graph_range(0.0f, 0.5f, 0.5f)"));
        assert!(source.contains("if (delta == 0.)"));
        assert!(source.contains("clamp(uv.x"));
    }
}
