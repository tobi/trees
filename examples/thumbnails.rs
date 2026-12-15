//! Regenerate the embedded catalog atlas with `cargo run --example thumbnails`.
//! Uses the same meshes as the editor. No window or GPU is required.
use bevy::{
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use std::sync::OnceLock;
use treegen_core::{bark::Bark, catalog, generate, leaf::Leaf, preview};

const CELLS: usize = 38;
const TILE: usize = 52;
const SIDE: usize = CELLS * TILE;
fn main() {
    let entries = catalog();
    assert_eq!(entries.len(), CELLS * CELLS);
    // Multiple species share the same leaf shape and venation. Deduplicate
    // these keys before fan-out and let one worker generate each texture.
    let mut maps = Vec::new();
    let leaf_index: Vec<_> = entries
        .iter()
        .map(|p| {
            let key = Leaf::from_recipe(&p.recipe)?;
            Some(
                maps.iter()
                    .position(|(leaf, _)| *leaf == key)
                    .unwrap_or_else(|| {
                        maps.push((key, OnceLock::new()));
                        maps.len() - 1
                    }),
            )
        })
        .collect();
    let maps = &maps;
    let leaf_index = &leaf_index;
    let mut rgba = vec![0; SIDE * SIDE * 4];
    std::thread::scope(|scope| {
        for (row, strip) in rgba.chunks_mut(SIDE * TILE * 4).enumerate() {
            scope.spawn(move || {
                for col in 0..CELLS {
                    let p = &entries[row * CELLS + col];
                    let bark = Bark::from_recipe(&p.recipe).map(preview::BarkTexture::new);
                    let leaf = leaf_index[row * CELLS + col].map(|index| {
                        let (key, cell) = &maps[index];
                        cell.get_or_init(|| preview::LeafTexture::new(*key))
                    });
                    let tile = preview::rgba_with_textures(
                        &generate(&p.recipe, 2),
                        TILE,
                        0.45,
                        0.16,
                        bark.as_ref(),
                        leaf,
                    );
                    for (y, line) in tile.chunks_exact(TILE * 4).enumerate() {
                        let begin = (y * SIDE + col * TILE) * 4;
                        strip[begin..begin + line.len()].copy_from_slice(line);
                    }
                }
            });
        }
    });
    let atlas = Image::new(
        Extent3d {
            width: SIDE as u32,
            height: SIDE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    atlas
        .try_into_dynamic()
        .unwrap()
        .save("src/specimens.png")
        .unwrap();
}
