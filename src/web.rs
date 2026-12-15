//! Browser entry point for the full Bevy editor.
use super::*;
use std::cell::Cell;
use wasm_bindgen::prelude::*;

thread_local! { static STARTED: Cell<bool> = const { Cell::new(false) }; }

/// A browser may only own one Winit event loop. URL parameters select catalog
/// entries and built-in graph names. Custom graphs are loaded via Open.
#[wasm_bindgen]
pub fn launch(
    species: &str,
    seed: Option<u32>,
    style: &str,
    lod: u8,
    view: &str,
    age: Option<u32>,
    trees: Option<u32>,
    site: &str,
) {
    if STARTED.replace(true) {
        return;
    }
    let mut recipe =
        resolve(json!({"species": species})).unwrap_or_else(|_| catalog()[0].recipe.clone());
    if let Some(seed) = seed {
        recipe["seed"] = seed.into();
    }
    if treegen_nodes::preset(style).is_some() {
        recipe["shader"] = style.into();
    }
    if matches!(
        view,
        "trackside" | "racing" | "profile" | "leaves" | "forest" | "impostor" | "shader" | "tree"
    ) {
        recipe["workspace"] = view.into();
    }
    if let Some(years) = age {
        recipe["age"] = years.min(500).into();
    }
    if let Some(count) = trees {
        recipe["trees"] = count.clamp(5, 100).into();
    }
    if growth::SITES.iter().any(|(k, _)| *k == site) {
        recipe["site"] = site.into();
    }
    start(recipe, lod.min(2));
}
