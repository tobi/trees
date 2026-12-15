//! Resolve graph wires once, before visiting the mesh.
use super::*;
use serde::Deserialize;
use std::collections::{BTreeMap as Map, BTreeSet as Set};
use std::sync::LazyLock;
pub(super) static SCHEMA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../schema.json")).unwrap());
const STAGES: [&str; 3] = ["leaf", "bark", "vertex"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    inputs: Map<String, String>,
    #[serde(default)]
    params: Map<String, Value>,
    label: Option<String>,
    x: Option<f32>,
    y: Option<f32>,
}
fn title(v: &str) -> bool {
    !v.trim().is_empty() && v.chars().count() <= 54 && !v.chars().any(char::is_control)
}
fn validate(node: &mut Node, stage: &str) -> Result<(), String> {
    let id = &node.id;
    if !id.starts_with(|c: char| c.is_ascii_alphabetic())
        || id.len() > 32
        || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || matches!(id.as_str(), "constructor" | "prototype")
    {
        return Err(format!("Invalid node ID {id}"));
    }
    if node.label.as_ref().is_some_and(|s| !title(s))
        || [node.x, node.y]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || v.abs() > 20000.)
    {
        return Err(format!("Invalid layout metadata at {id}"));
    }
    let spec = &SCHEMA[&node.kind];
    let scope = &spec["scope"];
    if !(scope == "any"
        || scope == stage
        || (stage == "vertex" && scope == "profile")
        || (stage != "vertex" && scope == "surface"))
    {
        return Err(format!("Invalid {stage} node {id} ({})", node.kind));
    }
    for port in node.inputs.keys() {
        if spec["inputs"][port].is_null() || stage == "bark" && port == "opacity" {
            return Err(format!("Unknown socket {id}.{port}"));
        }
    }
    for key in node.params.keys() {
        if spec["params"][key].is_null() {
            return Err(format!("Unknown parameter {id}.{key}"));
        }
    }
    for (key, setting) in spec["params"].as_object().unwrap() {
        let v = node
            .params
            .entry(key.clone())
            .or_insert_with(|| setting["value"].clone());
        let valid = if setting["value"].is_string() {
            v.as_str().is_some_and(|s| {
                s.starts_with('#')
                    && s.len() == 7
                    && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
            })
        } else {
            v.as_f64().is_some_and(|x| {
                x >= setting["min"].as_f64().unwrap()
                    && x <= setting["max"].as_f64().unwrap()
                    && (setting["step"] != 1 || x.fract() == 0.)
            })
        };
        if !valid {
            return Err(format!("Invalid parameter {id}.{key}"));
        }
    }
    Ok(())
}
fn qualify(stage: &str, id: &str) -> String {
    if id.contains(':') {
        id.into()
    } else {
        format!("{stage}:{id}")
    }
}
#[derive(Default)]
struct Network {
    nodes: Map<String, Node>,
    outputs: Map<String, String>,
}

impl Network {
    fn parse(graph: &Value) -> Result<Self, String> {
        if graph["version"] != 1 {
            return Err("Expected shader graph version 1".into());
        }
        let mut net = Self::default();
        for key in graph.as_object().unwrap().keys() {
            if !matches!(
                key.as_str(),
                "version" | "name" | "leaf" | "bark" | "vertex" | "output"
            ) {
                return Err(format!("Unknown graph field {key}"));
            }
        }
        if let Some(name) = graph.get("name")
            && !name.as_str().is_some_and(title)
        {
            return Err("Invalid graph name".into());
        }
        if let Some(out) = graph.get("output") {
            for (key, v) in out.as_object().ok_or("Invalid output settings")? {
                let ok = match key.as_str() {
                    "leaf" | "bark" | "vertex" | "unlit" => v.is_boolean(),
                    "leafSize" | "barkSize" => {
                        matches!(v.as_u64(), Some(0 | 128 | 256 | 512 | 1024 | 2048 | 4096))
                    }
                    "x" | "y" => v.as_f64().is_some_and(|n| n.abs() <= 20000.),
                    _ => false,
                };
                if !ok {
                    return Err(format!("Invalid output setting {key}"));
                }
            }
        }
        for stage in STAGES {
            let Some(rows) = graph.get(stage) else {
                continue;
            };
            let rows = rows
                .as_array()
                .ok_or_else(|| format!("Expected {stage} nodes"))?;
            if rows.len() > 40 {
                return Err(format!("Over 40 nodes in {stage}"));
            }
            for row in rows {
                let mut node: Node = serde_json::from_value(row.clone())
                    .map_err(|e| format!("{stage} node: {e}"))?;
                validate(&mut node, stage)?;
                for source in node.inputs.values_mut() {
                    *source = qualify(stage, source)
                }
                let id = qualify(stage, &node.id);
                if SCHEMA[&node.kind]["output"].is_null()
                    && net.outputs.insert(stage.into(), id.clone()).is_some()
                {
                    return Err(format!("Multiple {stage} outputs"));
                }
                if net.nodes.insert(id.clone(), node).is_some() {
                    return Err(format!("Duplicate ID {id}"));
                }
            }
            if !net.outputs.contains_key(stage) {
                return Err(format!("Missing {stage} output"));
            }
        }
        // Validate even disconnected branches, including references between stages.
        let mut done = Set::new();
        let mut stack = Set::new();
        for id in net.nodes.keys() {
            net.check(id, &mut stack, &mut done)?
        }
        Ok(net)
    }
    fn check<'a>(
        &'a self,
        id: &'a str,
        stack: &mut Set<&'a str>,
        done: &mut Set<&'a str>,
    ) -> Result<(), String> {
        if done.contains(id) {
            return Ok(());
        }
        if !stack.insert(id) {
            return Err(format!("Cycle through {id}"));
        }
        let n = &self.nodes[id];
        for (port, src) in &n.inputs {
            let source = self
                .nodes
                .get(src)
                .ok_or_else(|| format!("Unknown source {src}"))?;
            let spec = &SCHEMA[&source.kind];
            if SCHEMA[&n.kind]["inputs"][port] != spec["output"] {
                return Err(format!("Incorrect socket type at {id}.{port}"));
            }
            self.check(src, stack, done)?;
        }
        stack.remove(id);
        done.insert(id);
        Ok(())
    }
    fn program(
        &self,
        stage: &str,
        keys: &[&str],
        profile: bool,
        muted: bool,
    ) -> Result<Program, String> {
        let mut program = Program::default();
        let Some(id) = self.outputs.get(stage) else {
            return Ok(program);
        };
        let mut slots = Map::new();
        for (idx, key) in keys.iter().enumerate() {
            if let Some(src) = self.nodes[id].inputs.get(*key) {
                program.output[idx] = self.emit(src, stage, profile, &mut slots, &mut program)?;
            }
        }
        if program.fields.len() > 4 {
            return Err("Over four canopy/sky fields".into());
        }
        Ok(if muted { Program::default() } else { program })
    }
    fn emit<'a>(
        &'a self,
        id: &'a str,
        stage: &str,
        profile: bool,
        slots: &mut Map<&'a str, usize>,
        program: &mut Program,
    ) -> Result<usize, String> {
        if let Some(slot) = slots.get(id) {
            return Ok(*slot);
        }
        let node = &self.nodes[id];
        let spec = &SCHEMA[&node.kind];
        if (stage != id.split_once(':').unwrap().0 && spec["scope"] != "any")
            || (profile && spec["scope"] == "vertex")
        {
            return Err(format!("Invalid data dependency {id} for {stage}"));
        }
        for source in node.inputs.values() {
            self.emit(source, stage, profile, slots, program)?;
        }
        let src = |key: &str| node.inputs.get(key).map_or(0, |id| slots[id.as_str()]);
        let n = |key: &str| node.params[key].as_f64().unwrap() as f32;
        let rgb = |key: &str| {
            let s = node.params[key].as_str().unwrap();
            [1, 3, 5].map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap() as f32 / 255.)
        };
        let dir = || {
            let (x, z) = n("azimuth").to_radians().sin_cos();
            let (y, f) = n("elevation").to_radians().sin_cos();
            [x * f, y, z * f]
        };
        let (x, a, b, c) = (src("x"), src("a"), src("b"), src("color"));
        use Op::*;
        let op = match node.kind.as_str() {
            "texture" => Texture,
            "alpha" => Alpha,
            "grain" => Grain,
            "normalMap" => Rgb([0.5, 0.5, 1.]),
            "metal" => Literal(0.),
            "roughness" => Literal(0.7),
            "occlusion" => Literal(1.),
            "cel" => Cel(n("steps") - 1., n("low"), n("high")),
            "u" => U,
            "v" => V,
            "height" => Height,
            "foliage" => Foliage,
            "tint" => Tint,
            "light" => Light(dir()),
            "sky" | "canopy" => {
                let sky = node.kind == "sky";
                let idx = program.fields.len();
                program.fields.push(Field {
                    sky,
                    dir: if sky { [0., 1., 0.] } else { dir() },
                    radius: n("radius"),
                    strength: n(if sky { "density" } else { "shade" }),
                    grouping: n("grouping"),
                });
                Illumination(idx)
            }
            "normalY" => NormalY,
            "radius" => Radius,
            "value" => Literal(n("value")),
            "color" => Rgb(rgb("color")),
            "add" => Add(a, b),
            "multiply" => Multiply(a, b),
            "subtract" => Subtract(a, b),
            "min" => Min(a, b),
            "max" => Max(a, b),
            "invert" => Invert(x),
            "scale" => Scale(x, n("scale"), n("bias")),
            "range" => Range(x, n("low"), n("high")),
            "power" => Power(x, n("power")),
            "bands" => Bands(x, n("steps") - 1.),
            "wave" => Wave(x, n("cycles"), n("phase")),
            "noise" => Noise(n("frequency"), n("phase")),
            "lines" => Lines(n("across"), n("along"), n("width")),
            "edge" => Edge(n("pixels") / 512.),
            "linear" => Linear(c),
            "srgb" => Srgb(c),
            "red" => Channel(c, 0),
            "green" => Channel(c, 1),
            "blue" => Channel(c, 2),
            "rgb" => Combine(src("red"), src("green"), src("blue")),
            "normalXY" => NormalXY(x, src("y"), n("strength")),
            "luma" => Luma(c),
            "ramp" => Ramp(
                x,
                rgb("shadows"),
                rgb("midtones"),
                rgb("lights"),
                n("midpoint"),
            ),
            "mix" => Mix(a, b, src("mask"), n("amount")),
            "grade" => Grade(c, n("saturation"), n("contrast"), n("brightness")),
            "multiplyColor" => Product(a, b),
            other => return Err(format!("Unrecognised node {other}")),
        };
        program.code.push(op);
        let slot = program.code.len();
        slots.insert(id, slot);
        Ok(slot)
    }
}
impl Graph {
    /// Compile an upstream version 1 shader, preset slug, null, or false.
    pub fn compile(input: &Value) -> Result<Self, String> {
        if input.is_null() || input == false {
            return Ok(Self::default());
        }
        let g = match input.as_str() {
            Some(s) => preset(s).ok_or_else(|| format!("Unknown shader preset {s}"))?,
            None => input,
        };
        let net = Network::parse(g)?;
        let muted = |k: &str| g["output"][k] == false;
        let surface = |s: &str| {
            net.program(
                s,
                &["albedo", "opacity", "ao", "roughness", "metallic"],
                false,
                muted(s),
            )
        };
        Ok(Self {
            unlit: g["output"]["unlit"] == true,
            leaf: surface("leaf")?,
            bark: surface("bark")?,
            tone: net.program("vertex", &["tint"], false, muted("vertex"))?,
            profile: net.program(
                "vertex",
                &["bend", "sweep", "twist", "spread", "blade"],
                true,
                muted("vertex"),
            )?,
        })
    }
}
