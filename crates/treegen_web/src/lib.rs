//! Portable WebAssembly API for embedding plant generation without a window,
//! graphics backend, Bevy app, bundler or JavaScript dependencies.
use serde_json::Value;
use std::cell::OnceCell;
use treegen_core::{Model, bark::Bark, catalog, generate, leaf::Leaf, preview, resolve};
use treegen_export as export;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn species() -> String {
    let items: Vec<_> = catalog()
        .iter()
        .map(|p| (&p.name, &p.latin, &p.kind))
        .collect();
    serde_json::to_string(&items).unwrap()
}
#[wasm_bindgen]
pub fn styles() -> String {
    serde_json::to_string(treegen_nodes::PRESETS).unwrap()
}
#[wasm_bindgen]
pub struct Specimen {
    model: Model,
    recipe: Value,
    bark: OnceCell<Option<preview::BarkTexture>>,
    leaf: OnceCell<Option<preview::LeafTexture>>,
}
#[wasm_bindgen]
impl Specimen {
    #[wasm_bindgen(constructor)]
    pub fn new(json: &str, lod: u8) -> Result<Specimen, JsValue> {
        let v = serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let recipe = resolve(v).map_err(|s| JsValue::from_str(&s))?;
        Ok(Self {
            model: generate(&recipe, lod),
            recipe,
            bark: OnceCell::new(),
            leaf: OnceCell::new(),
        })
    }
    pub fn triangles(&self) -> usize {
        self.model.triangles()
    }
    pub fn recipe(&self) -> String {
        serde_json::to_string_pretty(&self.recipe).unwrap()
    }
    pub fn glb(&self) -> Result<Vec<u8>, JsValue> {
        export::glb(&self.model, &self.recipe).map_err(|e| JsValue::from_str(&e.to_string()))
    }
    pub fn rgba(&self, size: usize, yaw: f32, pitch: f32) -> Vec<u8> {
        self.rgba_zoom(size, yaw, pitch, 1.)
    }

    /// Orthographic framing with a scale between 0.5 and 4.
    pub fn rgba_zoom(&self, size: usize, yaw: f32, pitch: f32, zoom: f32) -> Vec<u8> {
        // No tile allocation for export-only clients or nonwoody species.
        let bark = self
            .bark
            .get_or_init(|| Bark::from_recipe(&self.recipe).map(preview::BarkTexture::new));
        let leaf = self.leaf.get_or_init(|| {
            if self.model.foliage.indices.is_empty() {
                return None;
            }
            Leaf::from_recipe(&self.recipe).map(preview::LeafTexture::new)
        });
        preview::rgba_zoom(
            &self.model,
            size.clamp(1, 1024),
            yaw,
            pitch,
            zoom,
            bark.as_ref(),
            leaf.as_ref(),
        )
    }
}
