//! One glTF mesh per prototype. Multiple transformed nodes reference each
//! mesh, preserving core glTF compatibility without requiring an extension.
use super::*;
use serde_json::json;
use std::io::{self, Error};
use treegen_core::generate;

fn metadata(bytes: &[u8]) -> io::Result<(Value, &[u8])> {
    let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    Ok((
        serde_json::from_slice(&bytes[20..20 + length])?,
        &bytes[28 + length..],
    ))
}

/// Export each plant once at forest detail (LOD 2). Material overrides,
/// colours, normals and UVs are identical to single-plant exports.
pub fn glb(forest: &Forest) -> io::Result<Vec<u8>> {
    if forest.instances.is_empty() {
        return Err(Error::other("No forest instances"));
    }
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut meshes = Vec::new();
    let mut materials = Vec::new();
    let mut images = Vec::new();
    let mut samplers = Vec::new();
    let mut textures = Vec::new();
    let mut nodes = Vec::with_capacity(forest.instances.len());
    let mut binary = Vec::new();
    let mut unlit = false;
    for recipe in &forest.prototypes {
        // Rebase indices from the canonical single-plant exporter. Holding one
        // source mesh at a time limits peak memory in a single WASM thread.
        let bytes = treegen_export::glb(&generate(recipe, 2), recipe)?;
        let (mut doc, data) = metadata(&bytes)?;
        let material_base = materials.len();
        let view_base = views.len();
        let accessor_base = accessors.len();
        unlit |= doc.get("extensionsUsed").is_some();
        for mut mat in doc["materials"].as_array_mut().unwrap().drain(..) {
            if let Some(ext) = mat.pointer_mut("/pbrMetallicRoughness/baseColorTexture/index") {
                *ext = (textures.len() + ext.as_u64().unwrap() as usize).into();
            }
            materials.push(mat);
        }
        if let Some(items) = doc["textures"].as_array_mut() {
            for mut tex in items.drain(..) {
                tex["source"] = (images.len() + tex["source"].as_u64().unwrap() as usize).into();
                tex["sampler"] =
                    (samplers.len() + tex["sampler"].as_u64().unwrap() as usize).into();
                textures.push(tex);
            }
            samplers.append(doc["samplers"].as_array_mut().unwrap());
            for mut img in doc["images"].as_array_mut().unwrap().drain(..) {
                img["bufferView"] =
                    (view_base + img["bufferView"].as_u64().unwrap() as usize).into();
                images.push(img);
            }
        }
        for v in doc["bufferViews"].as_array_mut().unwrap().drain(..) {
            let mut v = v;
            v["byteOffset"] =
                (binary.len() + v["byteOffset"].as_u64().unwrap_or(0) as usize).into();
            views.push(v);
        }
        for mut a in doc["accessors"].as_array_mut().unwrap().drain(..) {
            a["bufferView"] = (view_base + a["bufferView"].as_u64().unwrap() as usize).into();
            accessors.push(a);
        }
        let mut mesh = doc["meshes"][0].take();
        mesh["name"] = recipe["species"].clone();
        mesh["extras"] = json!({"recipe":recipe});
        for prim in mesh["primitives"].as_array_mut().unwrap() {
            prim["material"] = (material_base + prim["material"].as_u64().unwrap() as usize).into();
            prim["indices"] = (accessor_base + prim["indices"].as_u64().unwrap() as usize).into();
            for attr in prim["attributes"].as_object_mut().unwrap().values_mut() {
                *attr = (accessor_base + attr.as_u64().unwrap() as usize).into();
            }
        }
        meshes.push(mesh);
        binary.extend_from_slice(data);
    }
    for pose in &forest.instances {
        if pose.prototype >= meshes.len()
            || !pose.scale.is_finite()
            || pose.scale <= 0.
            || !pose.yaw.is_finite()
            || !pose.position.iter().all(|v| v.is_finite())
        {
            return Err(Error::other("Invalid forest transform or prototype"));
        }
        let (s, c) = (pose.yaw * 0.5).sin_cos();
        let scale = [pose.scale; 3];
        nodes.push(json!({"mesh":pose.prototype,"translation":pose.position,"rotation":[0.,s,0.,c],"scale":scale}));
    }
    let scene_nodes: Vec<_> = (0..nodes.len()).collect();
    let mut root = json!({
        "asset":{"version":"2.0","generator":"TreeGen Rust"},
        "scene":0,"scenes":[{"name":"Forest","nodes":scene_nodes}],
        "nodes":nodes,"meshes":meshes,"materials":materials,
        "buffers":[{"byteLength":binary.len()}],"bufferViews":views,"accessors":accessors,
    });
    if unlit {
        root["extensionsUsed"] = json!(["KHR_materials_unlit"]);
    }
    if !textures.is_empty() {
        root["images"] = images.into();
        root["samplers"] = samplers.into();
        root["textures"] = textures.into();
    }
    let mut header = serde_json::to_vec(&root)?;
    while header.len() % 4 != 0 {
        header.push(b' ');
    }
    let total = u32::try_from(28 + header.len() + binary.len())
        .map_err(|_| Error::other("GLB larger than 4 GiB"))?;
    let mut out = Vec::with_capacity(total as usize);
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend(total.to_le_bytes());
    for (tag, data) in [(b"JSON", header), (b"BIN\0", binary)] {
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(tag);
        out.extend(data);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_mesh_export_has_valid_offsets_and_transforms() {
        // Two pairs of bark and leaf images, separated by an untextured
        // grass mesh. Material and texture indices progress independently.
        let forest = plan(
            &json!({"species":"English Oak","trees":8,"mix":3,"pool":["Blue Fescue","Red Maple"],"seed":12,"grass":0,"shrubs":0}),
        );
        let data = glb(&forest).unwrap();
        assert_eq!(
            data.len(),
            u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize
        );
        let (g, bin) = metadata(&data).unwrap();
        assert_eq!(g["meshes"].as_array().unwrap().len(), 3);
        assert_eq!(g["nodes"].as_array().unwrap().len(), 8);
        assert_eq!(g["buffers"][0]["byteLength"], bin.len());
        for (i, n) in g["nodes"].as_array().unwrap().iter().enumerate() {
            assert_eq!(n["mesh"], forest.instances[i].prototype);
            for (axis, value) in forest.instances[i].position.iter().enumerate() {
                assert_eq!(n["translation"][axis].as_f64().unwrap() as f32, *value);
            }
        }
        let mut offset = 0;
        for v in g["bufferViews"].as_array().unwrap() {
            assert_eq!(v["byteOffset"], offset);
            offset += (v["byteLength"].as_u64().unwrap() as usize).next_multiple_of(4);
        }
        assert_eq!(offset, bin.len());
        let mut previous = None;
        for mesh in g["meshes"].as_array().unwrap() {
            for prim in mesh["primitives"].as_array().unwrap() {
                let index = prim["attributes"]["POSITION"].as_u64().unwrap() as usize;
                assert!(previous.is_none_or(|x| index > x));
                previous = Some(index);
                let v = g["accessors"][index]["bufferView"].as_u64().unwrap() as usize;
                assert_eq!(g["bufferViews"][v]["target"], 34962);
                assert_eq!(g["accessors"][index]["type"], "VEC3");
                assert_eq!(
                    g["accessors"][prim["indices"].as_u64().unwrap() as usize]["type"],
                    "SCALAR"
                );
            }
        }
        assert_eq!(g["images"].as_array().unwrap().len(), 4);
        assert_eq!(g["textures"].as_array().unwrap().len(), 4);
        assert_eq!(g["samplers"].as_array().unwrap().len(), 4);
        for (i, mat) in g["materials"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["pbrMetallicRoughness"].get("baseColorTexture").is_some())
            .enumerate()
        {
            let leaf = i % 2 == 1;
            assert_eq!(mat["name"], if leaf { "Leaves" } else { "Bark" });
            if leaf {
                assert_eq!(mat["alphaMode"], "MASK");
            }
            assert_eq!(mat["pbrMetallicRoughness"]["baseColorTexture"]["index"], i);
            assert_eq!(g["textures"][i]["source"], i);
            assert_eq!(g["textures"][i]["sampler"], i);
            assert_eq!(g["samplers"][i]["wrapS"], if leaf { 33071 } else { 10497 });
            let view = g["images"][i]["bufferView"].as_u64().unwrap() as usize;
            let offset = g["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
            assert_eq!(&bin[offset..offset + 8], b"\x89PNG\r\n\x1a\n");
        }
    }
}
