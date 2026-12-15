//! Seeded Y-up botanical meshes in metres. No window or GPU required.
use bevy_color::{Color, Srgba};
use bevy_math::{Quat, Vec3};
use serde_json::Value;
use std::sync::OnceLock;
pub mod bark;
mod conditions;
mod grow;
pub mod growth;
pub mod leaf;
pub mod plan;
pub mod preview;
pub use conditions::HABITS;
pub use treegen_nodes as nodes;

#[derive(serde::Deserialize)]
pub struct Preset {
    pub name: String,
    pub latin: String,
    pub kind: String,
    pub group: String,
    pub search: String,
    pub recipe: Value,
}
pub fn catalog() -> &'static [Preset] {
    static TABLE: OnceLock<Vec<Preset>> = OnceLock::new();
    TABLE.get_or_init(|| serde_json::from_str(include_str!("../catalog.json")).unwrap())
}
/// Constant-time lookup for a canonical species name.
pub fn preset_by_name(name: &str) -> Option<&'static Preset> {
    static INDEX: OnceLock<std::collections::HashMap<&'static str, &'static Preset>> =
        OnceLock::new();
    INDEX
        .get_or_init(|| catalog().iter().map(|p| (p.name.as_str(), p)).collect())
        .get(name)
        .copied()
}

pub fn resolve(mut v: Value) -> Result<Value, String> {
    let s = v["species"].as_str().ok_or("Expected a species name")?;
    let item = preset_by_name(s)
        .or_else(|| catalog().iter().find(|p| p.name.eq_ignore_ascii_case(s)))
        .ok_or_else(|| format!("Unknown species {s}"))?;
    let mut result = item.recipe.clone();
    result
        .as_object_mut()
        .unwrap()
        .append(v.as_object_mut().unwrap());
    result["species"] = item.name.clone().into();
    if !result["shader"].is_null() && result["shader"] != false {
        nodes::Graph::compile(&result["shader"])?;
    }
    Ok(result)
}
pub fn num(p: &Value, k: &str, d: f32) -> f32 {
    p[k].as_f64()
        .map(|x| x as f32)
        .filter(|x| x.is_finite())
        .unwrap_or(d)
        .clamp(-1000., 1000.)
}
pub fn rgb(p: &Value, k: &str) -> [u8; 3] {
    let c = p[k]
        .as_str()
        .and_then(|s| Srgba::hex(s).ok())
        .unwrap_or(Srgba::rgb(0.35, 0.52, 0.18));
    [c.red, c.green, c.blue].map(|v| (v * 255.).round() as u8)
}
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Surface {
    pub material: nodes::MaterialOverrides,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub uv: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Model {
    pub wood: Surface,
    pub foliage: Surface,
}
impl Model {
    pub fn parts(&self) -> [(&'static str, &Surface); 2] {
        [("Bark", &self.wood), ("Leaves", &self.foliage)]
    }
    pub fn triangles(&self) -> usize {
        (self.wood.indices.len() + self.foliage.indices.len()) / 3
    }
    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.wood
            .positions
            .iter()
            .chain(&self.foliage.positions)
            .fold((Vec3::ZERO, Vec3::ZERO), |(a, b), &p| {
                (a.min(p.into()), b.max(p.into()))
            })
    }
}

/// Generate with the shader graph baked into vertex data. Call resolve first for
/// recipes from outside the app. Unknown styles fall back to natural materials.
pub fn generate(recipe: &Value, lod: u8) -> Model {
    let grown;
    let recipe = if growth::age(recipe) > 0 {
        grown = growth::apply(recipe);
        &grown
    } else {
        recipe
    };
    let mut m = grow::generate(recipe, lod);
    let shader = &recipe["shader"];
    if !shader.is_null()
        && shader != false
        && let Ok(graph) = nodes::Graph::compile(shader)
    {
        let span = m.bounds().1.y.max(0.001);
        for (leaf, s) in [(false, &mut m.wood), (true, &mut m.foliage)] {
            s.material = graph.apply(
                leaf,
                span,
                &mut s.positions,
                &mut s.normals,
                &mut s.colors,
                &s.uv,
            );
        }
    }
    m
}
