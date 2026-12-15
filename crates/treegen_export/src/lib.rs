//! File writers shared by the editor and headless command line.
use bevy_color::{Color, ColorToComponents};
use bevy_math::Vec3;
use serde_json::Value;
use serde_json::json;
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
};
use treegen_core::bark::{Bark, SIZE as BARK_SIZE};
use treegen_core::leaf::{CUTOFF, Leaf, SIZE as LEAF_SIZE};
use treegen_core::{Model, generate, num};
pub fn save(path: impl AsRef<Path>, p: &Value, lod: u8) -> io::Result<()> {
    let path = path.as_ref();
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    match ext {
        "json" => std::fs::write(path, serde_json::to_vec_pretty(p)?),
        "glb" => std::fs::write(path, glb(&generate(p, lod), p)?),
        "obj" => obj_from_recipe(p, lod, BufWriter::new(File::create(path)?)),
        _ => Err(io::Error::other("Choose .json, .obj or .glb")),
    }
}

/// Standalone OBJ files lack the alpha texture used by GLB. Generate the
/// outline directly in geometry, keeping the editable source recipe intact.
pub fn obj_from_recipe(p: &Value, lod: u8, w: impl Write) -> io::Result<()> {
    if Leaf::from_recipe(p).is_some() {
        let mut geometry = p.clone();
        geometry["leafSource"] = "geometry".into();
        obj(&generate(&geometry, lod), w)
    } else {
        obj(&generate(p, lod), w)
    }
}

/// Write an existing mesh verbatim. For textured plants use [`obj_from_recipe`].
pub fn obj(m: &Model, mut w: impl Write) -> io::Result<()> {
    let mut offset = 1;
    for (name, s) in m.parts() {
        if s.indices.is_empty() {
            continue;
        }
        writeln!(w, "o {name}")?;
        for ([x, y, z], col) in s.positions.iter().zip(&s.colors) {
            let [r, g, b, _] = Color::linear_rgb(col[0], col[1], col[2])
                .to_srgba()
                .to_f32_array();
            writeln!(w, "v {x} {y} {z} {r} {g} {b}")?;
        }
        for [x, y] in &s.uv {
            writeln!(w, "vt {x} {y}")?;
        }
        for [x, y, z] in &s.normals {
            writeln!(w, "vn {x} {y} {z}")?;
        }
        for tri in s.indices.chunks_exact(3) {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|x| x + offset);
            writeln!(w, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}")?;
        }
        offset += s.positions.len() as u32;
    }
    w.flush()
}
#[derive(Default)]
struct Buffer {
    bytes: Vec<u8>,
    views: Vec<Value>,
    access: Vec<Value>,
    images: Vec<Value>,
    samplers: Vec<Value>,
    textures: Vec<Value>,
}
impl Buffer {
    fn push(
        &mut self,
        data: impl Iterator<Item = [u8; 4]>,
        count: usize,
        ty: &str,
        component: u32,
    ) -> usize {
        let offset = self.bytes.len();
        self.bytes.extend(data.flatten());
        // PNGs also occupy buffer views, but only geometry has accessors.
        let view = self.views.len();
        self.views.push(json!({"target":if component==5125{34963}else{34962},"buffer":0,"byteOffset":offset,"byteLength":self.bytes.len()-offset}));
        let index = self.access.len();
        self.access
            .push(json!({"bufferView":view,"componentType":component,"type":ty,"count":count}));
        index
    }
    fn floats<const N: usize>(&mut self, v: &[[f32; N]], ty: &str) -> usize {
        self.push(
            v.iter().flatten().copied().map(f32::to_le_bytes),
            v.len(),
            ty,
            5126,
        )
    }

    /// The PNG view excludes trailing padding. The next view starts on a
    /// four-byte boundary, even when it contains vertex or index data.
    fn albedo(&mut self, name: &str, side: usize, rgba: &[u8], wrap: u32) -> io::Result<usize> {
        let offset = self.bytes.len();
        let mut encoder = png::Encoder::new(&mut self.bytes, side as u32, side as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        writer.write_image_data(rgba).map_err(io::Error::other)?;
        writer.finish().map_err(io::Error::other)?;
        let view = self.views.len();
        self.views.push(json!({
            "buffer": 0, "byteOffset": offset, "byteLength": self.bytes.len() - offset
        }));
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        let index = self.textures.len();
        self.textures
            .push(json!({"sampler":self.samplers.len(),"source":self.images.len()}));
        self.samplers
            .push(json!({"wrapS":wrap,"wrapT":wrap,"magFilter":9729,"minFilter":9987}));
        self.images
            .push(json!({"name":name,"bufferView":view,"mimeType":"image/png"}));
        Ok(index)
    }
}
pub fn glb(m: &Model, p: &Value) -> io::Result<Vec<u8>> {
    let mut b = Buffer::default();
    let mut prim = vec![];
    let mut mats = vec![];
    let mut uses_unlit = false;
    for (name, s) in m.parts() {
        if s.indices.is_empty() {
            continue;
        }
        let pos = b.floats(&s.positions, "VEC3");
        let (min, max) = s.positions.iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(a, b), &v| (a.min(v.into()), b.max(v.into())),
        );
        b.access[pos]["min"] = json!(min.to_array());
        b.access[pos]["max"] = json!(max.to_array());
        let normal = b.floats(&s.normals, "VEC3");
        let uv = b.floats(&s.uv, "VEC2");
        let col = b.floats(&s.colors, "VEC4");
        let idx = b.push(
            s.indices.iter().copied().map(u32::to_le_bytes),
            s.indices.len(),
            "SCALAR",
            5125,
        );
        prim.push(json!({"attributes":{"POSITION":pos,"NORMAL":normal,"TEXCOORD_0":uv,"COLOR_0":col},"indices":idx,"material":mats.len()}));
        let rough = num(
            p,
            if name == "Bark" {
                "roughness"
            } else {
                "leafRoughness"
            },
            0.7,
        )
        .clamp(0., 1.);
        let mut mat = json!({
            "name": name,
            "doubleSided": true,
            "pbrMetallicRoughness": {
                "metallicFactor": 0,
                "roughnessFactor": s.material.roughness.unwrap_or(rough),
            }
        });
        if let Some(metallic) = s.material.metallic {
            mat["pbrMetallicRoughness"]["metallicFactor"] = json!(metallic);
        }
        // Bark repeats along each tapered limb. Each leaf maps to its own
        // full tile, so clamp the margins to avoid wrapping a tip to its base.
        let texture = if name == "Bark" {
            Bark::from_recipe(p).map(|tile| b.albedo("Bark grain", BARK_SIZE, &tile.rgba(), 10497))
        } else {
            Leaf::from_recipe(p).map(|tile| b.albedo("Leaf blade", LEAF_SIZE, &tile.rgba(), 33071))
        }
        .transpose()?;
        if let Some(index) = texture {
            mat["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index":index});
        }
        if s.material.blend {
            mat["alphaMode"] = json!("BLEND");
        } else if name == "Leaves" && texture.is_some() {
            mat["alphaMode"] = json!("MASK");
            mat["alphaCutoff"] = json!(CUTOFF);
        }
        if s.material.unlit {
            uses_unlit = true;
            mat["extensions"] = json!({"KHR_materials_unlit": {}});
        }
        mats.push(mat);
    }
    if prim.is_empty() {
        return Err(io::Error::other("Empty model"));
    }
    let mut root = json!({
        "asset": {"version":"2.0","generator":"TreeGen Rust"},
        "scene": 0,
        "scenes": [{"nodes":[0]}],
        "nodes": [{"mesh":0,"name":p["species"],"extras":{"recipe":p}}],
        "meshes": [{"primitives":prim}],
        "materials": mats,
        "buffers": [{"byteLength":b.bytes.len()}],
        "bufferViews": b.views,
        "accessors": b.access,
    });
    if uses_unlit {
        root["extensionsUsed"] = json!(["KHR_materials_unlit"]);
    }
    if !b.textures.is_empty() {
        root["images"] = b.images.into();
        root["samplers"] = b.samplers.into();
        root["textures"] = b.textures.into();
    }
    let mut meta = serde_json::to_vec(&root)?;
    while meta.len() % 4 != 0 {
        meta.push(b' ');
    }
    let len = (28 + meta.len() + b.bytes.len()) as u32;
    let mut out = Vec::with_capacity(len as usize);
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend(len.to_le_bytes());
    for (tag, data) in [(b"JSON", meta), (b"BIN\0", b.bytes)] {
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(tag);
        out.extend(data);
    }
    Ok(out)
}

/// Write independently loadable levels alongside the editable recipe.
pub fn levels(base: &str, p: &Value) -> io::Result<()> {
    for level in 0..=2 {
        save(format!("{base}-LOD{level}.glb"), p, level)?;
    }
    save(format!("{base}.json"), p, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(recipe: &Value) -> Value {
        let bytes = glb(&generate(recipe, 2), recipe).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        serde_json::from_slice(&bytes[20..20 + len]).unwrap()
    }

    #[test]
    fn wood_and_leaves_use_separate_embedded_textures() {
        let mut recipe = treegen_core::catalog()[0].recipe.clone();
        let bytes = glb(&generate(&recipe, 2), &recipe).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let root: Value = serde_json::from_slice(&bytes[20..20 + len]).unwrap();
        assert_eq!(
            root["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["index"],
            0
        );
        let leaf = &root["materials"][1];
        assert_eq!(leaf["pbrMetallicRoughness"]["baseColorTexture"]["index"], 1);
        assert_eq!(leaf["alphaMode"], "MASK");
        assert_eq!(leaf["alphaCutoff"].as_f64().unwrap() as f32, CUTOFF);
        let bin = &bytes[28 + len..];
        for (index, wrap) in [10497, 33071].into_iter().enumerate() {
            let tex = &root["textures"][index];
            let sampler = &root["samplers"][tex["sampler"].as_u64().unwrap() as usize];
            assert_eq!(sampler["wrapS"], wrap);
            assert_eq!(sampler["wrapT"], wrap);
            let image = &root["images"][tex["source"].as_u64().unwrap() as usize];
            let view = &root["bufferViews"][image["bufferView"].as_u64().unwrap() as usize];
            assert!(view.get("target").is_none());
            let start = view["byteOffset"].as_u64().unwrap() as usize;
            let size = view["byteLength"].as_u64().unwrap() as usize;
            assert_eq!(start % 4, 0);
            let decoder = png::Decoder::new(std::io::Cursor::new(&bin[start..start + size]));
            let mut reader = decoder.read_info().unwrap();
            let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut rgba).unwrap();
            assert_eq!(info.color_type, png::ColorType::Rgba);
            if index == 1 {
                assert_eq!(rgba, Leaf::from_recipe(&recipe).unwrap().rgba());
                assert!(rgba.chunks_exact(4).any(|px| px[3] == 0));
                assert!(rgba.chunks_exact(4).any(|px| px[3] == 255));
            } else {
                assert_eq!(rgba, Bark::from_recipe(&recipe).unwrap().rgba());
            }
        }
        assert_eq!(bytes.len() % 4, 0);
        recipe["barkDetail"] = 0.into();
        let plain_wood = metadata(&recipe);
        assert!(
            plain_wood["materials"][0]["pbrMetallicRoughness"]
                .get("baseColorTexture")
                .is_none()
        );
        assert_eq!(
            plain_wood["materials"][1]["pbrMetallicRoughness"]["baseColorTexture"]["index"],
            0
        );
        assert_eq!(plain_wood["images"].as_array().unwrap().len(), 1);
        recipe["leafSource"] = "geometry".into();
        assert!(metadata(&recipe).get("images").is_none());
        let rock = treegen_core::preset_by_name("Granite Boulder").unwrap();
        assert!(metadata(&rock.recipe).get("textures").is_none());
    }

    #[test]
    fn standalone_obj_uses_geometry_without_modifying_the_recipe() {
        let mut recipe = treegen_core::catalog()[0].recipe.clone();
        recipe["branches"] = 2.into();
        recipe["forks"] = 1.into();
        let mut expected_recipe = recipe.clone();
        expected_recipe["leafSource"] = "geometry".into();
        let mut expected = Vec::new();
        obj(&generate(&expected_recipe, 2), &mut expected).unwrap();
        let mut actual = Vec::new();
        obj_from_recipe(&recipe, 2, &mut actual).unwrap();
        assert!(Leaf::from_recipe(&recipe).is_some());
        assert!(actual == expected);
    }

    #[test]
    fn glb_carries_graph_materials_and_preserves_unconnected_defaults() {
        let mut p = treegen_core::catalog()[0].recipe.clone();
        let natural = metadata(&p);
        assert!(natural.get("extensionsUsed").is_none());
        for mat in natural["materials"].as_array().unwrap() {
            assert!(mat.get("extensions").is_none());
            assert_eq!(mat["pbrMetallicRoughness"]["metallicFactor"], 0);
        }
        p["shader"] = json!({
            "version":1,"output":{"unlit":true},"leaf":[
                {"id":"amount","type":"value","params":{"value":0.75}},
                {"id":"u","type":"u"},
                {"id":"out","type":"surface","inputs":{
                    "metallic":"amount","roughness":"amount","opacity":"u"
                }}
            ]
        });
        let shaded = metadata(&p);
        assert_eq!(shaded["extensionsUsed"], json!(["KHR_materials_unlit"]));
        for mat in shaded["materials"].as_array().unwrap() {
            assert_eq!(mat["extensions"]["KHR_materials_unlit"], json!({}));
        }
        let bark = &shaded["materials"][0];
        assert_eq!(
            bark["pbrMetallicRoughness"],
            natural["materials"][0]["pbrMetallicRoughness"]
        );
        assert!(bark.get("alphaMode").is_none());
        let leaf = &shaded["materials"][1];
        assert_eq!(leaf["alphaMode"], "BLEND");
        assert!(leaf.get("alphaCutoff").is_none());
        assert_eq!(leaf["pbrMetallicRoughness"]["baseColorTexture"]["index"], 1);
        assert_eq!(leaf["pbrMetallicRoughness"]["metallicFactor"], 0.75);
        assert_eq!(leaf["pbrMetallicRoughness"]["roughnessFactor"], 0.75);
    }
}
