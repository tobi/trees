//! Measurements of the CPU work that prepares a plant for rendering.
//! Read these components after [`crate::PlantRenderSet`] in Update. Snapshot
//! collection runs only when the renderer processes a changed [`crate::Plant`].

use bevy::prelude::*;

/// Logical asset sizes. For a stand, sum each distinct mesh and each distinct
/// texture once. The IDs do not retain the underlying assets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartCost {
    pub mesh: AssetId<Mesh>,
    pub texture: Option<AssetId<Image>>,
    pub vertices: usize,
    pub triangles: usize,
    /// Packed vertex attributes and triangle indices, excluding allocator slack.
    pub mesh_bytes: usize,
    /// All mip levels of the base colour texture, excluding driver overhead.
    pub texture_bytes: usize,
}

/// Last build or lookup for a single plant root. CPU times exclude ECS command
/// application, render extraction, GPU uploads and drawing. On a cache hit,
/// the first two times still describe the build that produced these assets.
#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct PlantCost {
    /// Mesh generation, including any growth and shader graph evaluation.
    pub generation_ms: f64,
    /// Total CPU preparation, including generation, texture lookup or creation,
    /// mesh conversion and registration of Bevy assets.
    pub prepare_ms: f64,
    /// Duration of this request. Includes preparation on a cache miss.
    pub lookup_ms: f64,
    /// True if this request reused a matching plant recipe and detail level.
    pub cached: bool,
    /// One entry for each nonempty surface, in bark then foliage order.
    pub parts: Vec<PartCost>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Plant, PlantCache, PlantMaterial, Wind, rebuild};

    #[test]
    fn measurements_follow_asset_reuse_and_component_lifetime() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<PlantMaterial>>()
            .init_resource::<Wind>()
            .init_resource::<PlantCache>()
            .add_systems(Update, rebuild);
        let oak = || Plant::new(treegen_core::catalog()[0].recipe.clone(), 2);
        let first = app.world_mut().spawn(oak()).id();
        app.update();
        let cold = app.world().get::<PlantCost>(first).unwrap().clone();
        assert!(!cold.cached);
        assert!(cold.lookup_ms >= cold.prepare_ms && cold.prepare_ms >= cold.generation_ms);
        assert!(cold.generation_ms >= 0.);
        assert_eq!(cold.parts.len(), 2);
        let meshes = app.world().resource::<Assets<Mesh>>();
        let images = app.world().resource::<Assets<Image>>();
        for part in &cold.parts {
            let mesh = meshes.get(part.mesh).unwrap();
            let image = images.get(part.texture.unwrap()).unwrap();
            assert_eq!(part.vertices, mesh.count_vertices());
            assert_eq!(3 * part.triangles, mesh.indices().unwrap().len());
            assert_eq!(part.mesh_bytes, 48 * part.vertices + 12 * part.triangles);
            assert_eq!(part.texture_bytes, image.data.as_ref().unwrap().len());
            assert!(part.texture_bytes > 4 * image.width() as usize * image.height() as usize);
        }
        let second = app.world_mut().spawn(oak()).id();
        app.update();
        let reused = app.world().get::<PlantCost>(second).unwrap();
        assert!(reused.cached && reused.lookup_ms >= 0.);
        assert_eq!(reused.parts, cold.parts);
        assert_eq!(reused.generation_ms, cold.generation_ms);
        assert_eq!(reused.prepare_ms, cold.prepare_ms);
        assert_eq!(app.world().get::<PlantCost>(first), Some(&cold));
        app.world_mut().entity_mut(first).remove::<Plant>();
        app.update();
        assert!(app.world().get::<PlantCost>(first).is_none());

        // Even an empty plant has a timing snapshot and needs cleanup.
        let mut empty = oak();
        empty.recipe["species"] = "Blue Fescue".into();
        empty.recipe["density"] = 0.into();
        let root = app.world_mut().spawn(empty).id();
        app.update();
        assert!(app.world().get::<PlantCost>(root).unwrap().parts.is_empty());
        app.world_mut().entity_mut(root).remove::<Plant>();
        app.update();
        assert!(app.world().get::<PlantCost>(root).is_none());
    }
}
