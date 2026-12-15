//! Addresses for shader controls. Only schema keys (static data) and indices
//! are captured, never references into the editable JSON.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Param {
    pub stage: Key,
    pub index: usize,
    pub name: Key,
}

pub(super) fn graph(p: &Value) -> &Value {
    let shader = &p["shader"];
    if let Some(name) = shader.as_str()
        && let Some(preset) = treegen_nodes::preset(name)
    {
        return preset;
    }
    if shader.is_object() {
        return shader;
    }
    static START: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(treegen_nodes::edit::starter);
    &START
}

fn mutable_graph(p: &mut Value) -> &mut Value {
    if let Some(name) = p["shader"].as_str()
        && let Some(value) = treegen_nodes::preset(name)
    {
        p["shader"] = value.clone();
    }
    if !p["shader"].is_object() {
        p["shader"] = treegen_nodes::edit::starter();
    }
    &mut p["shader"]
}

impl Param {
    pub fn value<'a>(&self, p: &'a Value) -> &'a Value {
        let node = &graph(p)[self.stage][self.index];
        let actual = &node["params"][self.name];
        if !actual.is_null() {
            return actual;
        }
        let kind = node["type"].as_str().unwrap_or_default();
        &treegen_nodes::schema()[kind]["params"][self.name]["value"]
    }
    pub fn write(self, p: &mut Value, value: Value) {
        if let Some(node) = mutable_graph(p)[self.stage].get_mut(self.index) {
            node["params"][self.name] = value;
        }
    }
    pub fn rgb(self, p: &Value) -> [u8; 3] {
        let s = self
            .value(p)
            .as_str()
            .and_then(|h| Srgba::hex(h).ok())
            .unwrap_or(Srgba::WHITE);
        [s.red, s.green, s.blue].map(|x| (x * 255.).round() as u8)
    }
    pub fn set(self, p: &mut Value, key: Key, v: f32, whole: bool) {
        let out = if key != self.name {
            let mut c = self.rgb(p);
            c[channel(key)] = v.round() as u8;
            json!(format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]))
        } else if whole {
            json!(v.round() as i32)
        } else {
            json!((v as f64 * 1e6).round() / 1e6)
        };
        self.write(p, out);
    }
    pub fn rewire(self, p: &mut Value, source: usize) -> Result<(), String> {
        let shader = mutable_graph(p);
        let mut candidate = shader.clone();
        let id = candidate[self.stage][source]["id"].clone();
        candidate[self.stage][self.index]["inputs"][self.name] = id;
        treegen_nodes::Graph::compile(&candidate)?;
        *shader = candidate;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editing_a_slug_expands_a_private_graph_and_keeps_signed_values() {
        let mut p = json!({"shader":"anime"});
        let param = Param {
            stage: "vertex",
            index: 0,
            name: "azimuth",
        };
        let old = param.value(&p).clone();
        param.set(&mut p, "azimuth", -31., true);
        assert_eq!(param.value(&p), -31);
        assert_eq!(param.value(&json!({"shader":"anime"})), &old);
        assert!(treegen_nodes::Graph::compile(&p["shader"]).is_ok());
    }
}
