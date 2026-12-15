//! Transactional edits for version 1 graphs. Indices are local to a stage.
//! Wires use stable node IDs, so deleting a node never retargets another wire.
//! An unsuccessful edit leaves the caller's graph unchanged.
use crate::{Graph, schema};
use serde_json::{Value, json};

const STAGES: [&str; 3] = ["leaf", "bark", "vertex"];

/// Editable pass-through. The two surface grades default to neutral settings.
/// Leaving vertex tint disconnected avoids multiplying the original colour twice.
pub fn starter() -> Value {
    let surface = json!([
        {"id":"base", "type":"texture", "inputs":{}, "params":{}},
        {"id":"grade", "type":"grade", "inputs":{"color":"base"},
         "params":{"saturation":1, "brightness":0, "contrast":1}},
        {"id":"out", "type":"surface", "inputs":{"albedo":"grade"}, "params":{}}
    ]);
    json!({
        "version": 1, "name": "Custom",
        "leaf":surface, "bark":surface,
        "vertex":[{"id":"out","type":"vertex","inputs":{},"params":{}}]
    })
}

/// Whether the node type may be added to a stage. Outputs are managed automatically.
pub fn available(stage: &str, kind: &str) -> bool {
    if !STAGES.contains(&stage) {
        return false;
    }
    let spec = &schema()[kind];
    if spec["output"].is_null() {
        return false;
    }
    let scope = &spec["scope"];
    scope == "any"
        || scope == stage
        || (scope == "surface" && stage != "vertex")
        || (scope == "profile" && stage == "vertex")
}

fn unique(rows: &[Value], kind: &str) -> String {
    // No more than rows.len() consecutive candidates can be taken.
    (0..=rows.len())
        .map(|i| {
            if i == 0 {
                kind.to_owned()
            } else {
                format!("{kind}{i}")
            }
        })
        .find(|name| !rows.iter().any(|r| r["id"] == *name))
        .unwrap()
}

fn edit<T>(
    g: &mut Value,
    stage: &str,
    f: impl FnOnce(&mut Value) -> Result<T, String>,
) -> Result<T, String> {
    if !STAGES.contains(&stage) {
        return Err(format!("Unknown shader stage {stage}"));
    }
    let mut draft = g.clone();
    let fields = draft.as_object_mut().ok_or("Expected a graph object")?;
    fields.entry("version").or_insert(json!(1));
    let rows = fields
        .entry(stage)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| format!("Expected {stage} nodes"))?;
    if rows.len() > 40 {
        return Err(format!("Over 40 nodes in {stage}"));
    }
    let output = if stage == "vertex" {
        "vertex"
    } else {
        "surface"
    };
    if !rows.iter().any(|row| row["type"] == output) {
        let id = unique(rows, "out");
        rows.push(json!({"id":id,"type":output,"inputs":{},"params":{}}));
    }
    let result = f(&mut draft)?;
    Graph::compile(&draft)?;
    *g = draft;
    Ok(result)
}

fn append(
    draft: &mut Value,
    stage: &str,
    mut node: Value,
    x: f32,
    y: f32,
) -> Result<usize, String> {
    let kind = node["type"].as_str().ok_or("Missing node type")?;
    if !available(stage, kind) {
        return Err(format!("Cannot add {kind} in {stage}"));
    }
    if !x.is_finite() || !y.is_finite() {
        return Err("Invalid node position".into());
    }
    let rows = draft[stage].as_array_mut().unwrap();
    let id = unique(rows, kind);
    node["id"] = json!(id);
    node["x"] = json!(x);
    node["y"] = json!(y);
    let index = rows.len();
    rows.push(node);
    Ok(index)
}

/// Append a disconnected node with defaults copied from the upstream schema.
pub fn add(g: &mut Value, stage: &str, kind: &str, x: f32, y: f32) -> Result<usize, String> {
    if !available(stage, kind) {
        return Err(format!("Cannot add {kind} in {stage}"));
    }
    let mut params = json!({});
    if let Some(settings) = schema()[kind]["params"].as_object() {
        for (key, setting) in settings {
            params[key] = setting["value"].clone()
        }
    }
    let node = json!({"type":kind,"inputs":{},"params":params});
    edit(g, stage, |draft| append(draft, stage, node, x, y))
}

/// Copy one node with its original incoming wires, retaining the existing consumers.
pub fn duplicate(
    g: &mut Value,
    stage: &str,
    index: usize,
    x: f32,
    y: f32,
) -> Result<usize, String> {
    edit(g, stage, |draft| {
        let node = draft[stage].get(index).ok_or("Missing node")?.clone();
        append(draft, stage, node, x, y)
    })
}

/// Remove the node and disconnect all of its local and cross-stage consumers.
pub fn remove(g: &mut Value, stage: &str, index: usize) -> Result<(), String> {
    edit(g, stage, |draft| {
        let rows = draft[stage].as_array_mut().unwrap();
        let node = rows.get(index).ok_or("Missing node")?;
        if matches!(node["type"].as_str(), Some("surface" | "vertex")) {
            return Err("Cannot remove the output".into());
        }
        let removed = rows.remove(index);
        let id = removed["id"].as_str().ok_or("Missing node ID")?;
        let qualified = format!("{stage}:{id}");
        for name in STAGES {
            if let Some(consumers) = draft.get_mut(name).and_then(Value::as_array_mut) {
                for consumer in consumers {
                    if let Some(inputs) = consumer.get_mut("inputs").and_then(Value::as_object_mut)
                    {
                        inputs.retain(|_, source| {
                            *source != qualified && !(name == stage && *source == id)
                        });
                    }
                }
            }
        }
        Ok(())
    })
}

/// Replace a local connection or disconnect it with None. The compiler checks
/// types, profile dependencies and cycles, including cycles on unused branches.
pub fn wire(
    g: &mut Value,
    stage: &str,
    src: Option<usize>,
    target: usize,
    port: &str,
) -> Result<(), String> {
    edit(g, stage, |draft| {
        let rows = draft[stage].as_array_mut().unwrap();
        let source = src
            .map(|i| {
                rows.get(i)
                    .and_then(|n| n["id"].as_str())
                    .map(str::to_owned)
                    .ok_or("Missing source node")
            })
            .transpose()?;
        let node = rows.get_mut(target).ok_or("Missing target node")?;
        let kind = node["type"].as_str().ok_or("Missing node type")?;
        if schema()[kind]["inputs"][port].is_null() || (stage == "bark" && port == "opacity") {
            return Err(format!("Invalid {stage} socket {kind}.{port}"));
        }
        let inputs = node
            .as_object_mut()
            .unwrap()
            .entry("inputs")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or("Expected an input map")?;
        if let Some(id) = source {
            inputs.insert(port.into(), Value::String(id));
        } else {
            inputs.remove(port);
        }
        Ok(())
    })
}

/// Mute the pass without losing its nodes or connections.
pub fn set_muted(g: &mut Value, stage: &str, muted: bool) -> Result<(), String> {
    edit(g, stage, |draft| {
        let output = draft
            .as_object_mut()
            .unwrap()
            .entry("output")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or("Invalid output settings")?;
        output.insert(stage.into(), Value::Bool(!muted));
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_passes_both_materials_through() {
        let graph = Graph::compile(&starter()).unwrap();
        for leaf in [true, false] {
            let original = [0.45, 0.221, 0.004, 0.91];
            let mut out = [original];
            graph.apply(
                leaf,
                1.,
                &mut [[0.; 3]],
                &mut [[0., 1., 0.]],
                &mut out,
                &[[0.; 2]],
            );
            for (a, b) in out[0].iter().zip(original) {
                assert!((a - b).abs() < 1e-6)
            }
        }
    }

    #[test]
    fn source_ids_survive_removal_and_duplication() {
        let mut g = starter();
        let i = duplicate(&mut g, "leaf", 1, 12., 15.).unwrap();
        assert_ne!(g["leaf"][i]["id"], g["leaf"][1]["id"]);
        assert_eq!(g["leaf"][i]["inputs"]["color"], "base");
        assert_eq!(g["leaf"][i]["x"].as_f64(), Some(12.));
        wire(&mut g, "leaf", Some(i), 2, "albedo").unwrap();
        let id = g["leaf"][i]["id"].clone();
        remove(&mut g, "leaf", 1).unwrap();
        assert_eq!(g["leaf"][1]["inputs"]["albedo"], id);
        wire(&mut g, "leaf", None, 1, "albedo").unwrap();
        assert_eq!(g["leaf"][1]["inputs"], json!({}));
        remove(&mut g, "leaf", 0).unwrap();
        assert_eq!(g["leaf"][1]["inputs"], json!({}));
    }

    #[test]
    fn shared_constants_disconnect_only_their_own_references() {
        let mut g = json!({"version":1,"leaf":[{"id":"k","type":"value"},{"id":"out","type":"surface","inputs":{"ao":"leaf:k"}}],
            "bark":[{"id":"k","type":"value"},{"id":"out","type":"surface","inputs":{"ao":"leaf:k","roughness":"k"}}]});
        remove(&mut g, "leaf", 0).unwrap();
        assert_eq!(g["leaf"][0]["inputs"], json!({}));
        assert_eq!(g["bark"][1]["inputs"], json!({"roughness":"k"}));
    }

    #[test]
    fn every_addable_type_and_missing_stages() {
        for stage in STAGES {
            for kind in schema().as_object().unwrap().keys() {
                let mut g = json!({"version":1});
                assert_eq!(
                    add(&mut g, stage, kind, 0., 0.).is_ok(),
                    available(stage, kind),
                    "{stage}.{kind}"
                );
            }
        }
        assert!(
            !available("bark", "alpha")
                && !available("leaf", "vertex")
                && !available("bad", "value")
        );
        assert!(available("vertex", "height"));
        let mut g =
            json!({"version":1,"bark":[{"id":"out","type":"value"}],"output":{"unlit":true}});
        set_muted(&mut g, "bark", true).unwrap();
        assert_eq!(g["bark"][1]["type"], "surface");
        assert_ne!(g["bark"][1]["id"], "out");
        assert_eq!(g["output"], json!({"unlit":true,"bark":false}));
        set_muted(&mut g, "bark", false).unwrap();
        assert_eq!(g["output"]["bark"], true);
    }

    #[test]
    fn failed_edits_are_atomic() {
        let mut g = starter();
        let v = add(&mut g, "leaf", "value", 0., 0.).unwrap();
        let other = duplicate(&mut g, "leaf", 1, 0., 0.).unwrap();
        wire(&mut g, "leaf", Some(other), 1, "color").unwrap();
        let before = g.clone();
        assert!(wire(&mut g, "leaf", Some(v), 1, "color").is_err());
        assert!(wire(&mut g, "leaf", Some(1), other, "color").is_err());
        assert!(wire(&mut g, "leaf", Some(120), 2, "albedo").is_err());
        assert!(wire(&mut g, "leaf", None, 1, "bad").is_err());
        assert!(remove(&mut g, "leaf", 2).is_err());
        assert!(duplicate(&mut g, "leaf", 2, 0., 0.).is_err());
        assert!(add(&mut g, "vertex", "value", f32::NAN, 0.).is_err());
        assert!(set_muted(&mut g, "bad", true).is_err());
        assert_eq!(g, before);
    }
}
