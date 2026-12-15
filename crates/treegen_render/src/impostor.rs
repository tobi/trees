//! Camera-facing, single-ring tree impostors. Add [`ImpostorPlugin`] to the app.
//! The vertex shader faces each card toward the current camera and selects
//! the closest azimuth in local space. Perspective and orthographic views
//! can render the same instance simultaneously. The cards use unlit albedo
//! with alpha testing. Bake near the expected viewing elevation.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use treegen_render::impostor::{Impostor, ImpostorMaterial};
//!
//! fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>,
//!          mut materials: ResMut<Assets<ImpostorMaterial>>, mut images: ResMut<Assets<Image>>) {
//!     let oak = treegen_core::preset_by_name("English Oak").unwrap();
//!     let model = treegen_core::generate(&oak.recipe, 2);
//!     let ring = treegen_impostor::bake(&model, 8, 128, 0.);
//!     let oak = Impostor::new(ring, &mut meshes, &mut materials, &mut images).unwrap();
//!     for i in 0..20 {
//!         commands.spawn((oak.clone(), Transform::from_xyz(i as f32 * 8., 0., 0.)));
//!     }
//! }
//! ```
use bevy::{
    asset::RenderAssetUsages,
    camera::primitives::Aabb,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat},
    shader::ShaderRef,
};
use serde_json::Value;
use std::sync::Arc;
use treegen_impostor::Atlas;

/// Standard Bevy alpha masking with camera-facing vertices and ring UVs.
pub type ImpostorMaterial = ExtendedMaterial<StandardMaterial, RingShader>;

/// Uniform data shared by all instances of a baked atlas. The baker outputs
/// at most 16 frames. Vec4 alignment also works for WebGL uniform blocks.
#[derive(Asset, AsBindGroup, Reflect, Clone, Debug)]
pub struct RingShader {
    #[uniform(100)]
    pivot_ground: Vec4,
    #[uniform(100)]
    frame_count: Vec4,
    #[uniform(100)]
    tiles: [Vec4; 16],
}

impl MaterialExtension for RingShader {
    fn vertex_shader() -> ShaderRef {
        "embedded://treegen_render/impostor.wgsl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        Self::vertex_shader()
    }

    fn deferred_vertex_shader() -> ShaderRef {
        Self::vertex_shader()
    }
}

struct Ring {
    mesh: Handle<Mesh>,
    material: Handle<ImpostorMaterial>,
    bounds: Aabb,
}

/// Place at the tree's base. Clones share a single quad, material and texture.
/// Insert a replacement to change the atlas while preserving the card entity.
/// Removing this component or despawning the entity releases its card.
#[derive(Component, Clone)]
#[component(immutable)]
#[require(Transform, Visibility)]
pub struct Impostor(Arc<Ring>);

impl Impostor {
    /// Transfer ownership of the RGBA buffer to Bevy.
    pub fn new(
        mut atlas: Atlas,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<ImpostorMaterial>,
        images: &mut Assets<Image>,
    ) -> Result<Self, &'static str> {
        let rgba = std::mem::take(&mut atlas.rgba);
        Self::upload(&atlas, rgba, meshes, materials, images)
    }

    /// Retain an atlas for export or inspection. Only the albedo buffer is copied.
    pub fn from_atlas(
        atlas: &Atlas,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<ImpostorMaterial>,
        images: &mut Assets<Image>,
    ) -> Result<Self, &'static str> {
        Self::upload(atlas, atlas.rgba.clone(), meshes, materials, images)
    }

    fn upload(
        atlas: &Atlas,
        rgba: Vec<u8>,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<ImpostorMaterial>,
        images: &mut Assets<Image>,
    ) -> Result<Self, &'static str> {
        let meta = &atlas.metadata;
        let number = |v: &Value| {
            v.as_f64()
                .map(|n| n as f32)
                .filter(|n| n.is_finite())
                .ok_or("Invalid atlas number")
        };
        let p = &meta["pivot"];
        let pivot = Vec3::new(number(&p[0])?, number(&p[1])?, number(&p[2])?);
        let span = number(&meta["span"])?;
        let ground = (number(&meta["groundUv"][1])? - 0.5) * span;
        let frames = meta["frames"].as_array().ok_or("Missing atlas frames")?;
        if meta["system"] != "ring"
            || span <= 0.
            || !(1..=16).contains(&frames.len())
            || !ground.is_finite()
            || !(1..=u32::MAX as usize).contains(&atlas.width)
            || !(1..=u32::MAX as usize).contains(&atlas.height)
            || atlas
                .width
                .checked_mul(atlas.height)
                .and_then(|n| n.checked_mul(4))
                != Some(rgba.len())
        {
            return Err("Invalid ring atlas dimensions");
        }
        let mut tiles = [Vec4::ZERO; 16];
        for (tile, frame) in tiles.iter_mut().zip(frames) {
            let min = &frame["uvMin"];
            let max = &frame["uvMax"];
            let (u, v, s, t) = (
                number(&min[0])?,
                number(&min[1])?,
                number(&max[0])?,
                number(&max[1])?,
            );
            if u < 0. || v < 0. || s > 1. || t > 1. || u >= s || v >= t {
                return Err("Invalid atlas tile");
            }
            *tile = Vec4::new(u, v, s, t);
        }

        // Bevy cannot infer the rotated extents from the flat quad. The shader's
        // vertical offset is ground - dot(pivot, up), where up.y is in [0, 1].
        let offset = ground.abs().max((ground - pivot.y).abs()) + pivot.xz().length();
        let half = span * 0.5;
        let radius = Vec3::splat(half.hypot(half + offset));
        let bounds = Aabb::from_min_max(pivot - radius, pivot + radius);
        let image = Image::new(
            Extent3d {
                width: atlas.width as u32,
                height: atlas.height as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        let material = materials.add(ImpostorMaterial {
            base: StandardMaterial {
                base_color_texture: Some(images.add(image)),
                alpha_mode: AlphaMode::Mask(0.35),
                unlit: true,
                cull_mode: None,
                ..default()
            },
            extension: RingShader {
                pivot_ground: pivot.extend(ground),
                frame_count: Vec4::X * frames.len() as f32,
                tiles,
            },
        });
        Ok(Self(Arc::new(Ring {
            mesh: meshes.add(Rectangle::new(span, span)),
            material,
            bounds,
        })))
    }
}

#[derive(Component)]
struct Card;

/// Registers the embedded shader and manages card children on component
/// insertion and removal. Camera movement requires no ECS updates to cards.
pub struct ImpostorPlugin;
impl Plugin for ImpostorPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "impostor.wgsl");
        app.add_plugins(MaterialPlugin::<ImpostorMaterial>::default())
            .add_observer(insert_card)
            .add_observer(remove_card);
    }
}

fn insert_card(
    event: On<Insert, Impostor>,
    mut commands: Commands,
    trees: Query<(&Impostor, Option<&Children>)>,
    cards: Query<(), With<Card>>,
) {
    let Ok((tree, children)) = trees.get(event.entity) else {
        return;
    };
    let drawable = (
        Mesh3d(tree.0.mesh.clone()),
        MeshMaterial3d(tree.0.material.clone()),
        tree.0.bounds,
        bevy::light::NotShadowCaster,
    );
    if let Some(card) = children.and_then(|list| list.iter().find(|&id| cards.contains(id))) {
        commands.entity(card).insert(drawable);
    } else {
        commands.entity(event.entity).with_child((Card, drawable));
    }
}

fn remove_card(
    event: On<Remove, Impostor>,
    mut commands: Commands,
    children: Query<&Children>,
    cards: Query<(), With<Card>>,
) {
    if let Ok(list) = children.get(event.entity) {
        for child in list.iter().filter(|&id| cards.contains(id)) {
            // Despawning the root also despawns its children.
            commands.entity(child).try_despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn atlas() -> Atlas {
        Atlas {
            width: 4,
            height: 1,
            rgba: vec![255; 16],
            normals: vec![],
            depth: vec![],
            roughness: vec![],
            metadata: json!({
                "system": "ring", "pivot": [0., 2., 0.], "span": 8.,
                "groundUv": [0.5, 0.75],
                "frames": [
                    {"uvMin":[0.,0.],"uvMax":[0.25,1.]},
                    {"uvMin":[0.25,0.],"uvMax":[0.5,1.]},
                    {"uvMin":[0.5,0.],"uvMax":[0.75,1.]},
                    {"uvMin":[0.75,0.],"uvMax":[1.,1.]}
                ]
            }),
        }
    }

    #[test]
    fn single_quad_uses_atlas_order_and_keeps_alpha_mask() {
        let mut meshes = Assets::default();
        let mut materials = Assets::default();
        let tree = Impostor::new(atlas(), &mut meshes, &mut materials, &mut default()).unwrap();
        assert_eq!(meshes.len(), 1);
        assert_eq!(meshes.get(&tree.0.mesh).unwrap().count_vertices(), 4);
        let material = materials.get(&tree.0.material).unwrap();
        assert_eq!(material.base.alpha_mode, AlphaMode::Mask(0.35));
        assert!(material.base.unlit);
        assert_eq!(material.extension.pivot_ground, Vec4::new(0., 2., 0., 2.));
        assert_eq!(material.extension.frame_count.x, 4.);
        for (i, tile) in material.extension.tiles[..4].iter().enumerate() {
            let u = i as f32 * 0.25;
            assert_eq!(*tile, Vec4::new(u, 0., u + 0.25, 1.));
        }
        // At a vertical view the quad rotates into the XZ plane.
        assert!(tree.0.bounds.half_extents.z >= 6.);
    }

    #[test]
    fn invalid_tiles_and_oversized_rings_do_not_allocate_assets() {
        let mut atlas = atlas();
        let mut meshes = Assets::default();
        let mut materials = Assets::default();
        let mut images = Assets::default();
        let tile = atlas.metadata["frames"][0].clone();
        atlas.metadata["frames"] = json!(vec![tile; 17]);
        assert!(Impostor::from_atlas(&atlas, &mut meshes, &mut materials, &mut images).is_err());
        atlas.metadata["frames"] = json!([{"uvMin":[0.,0.],"uvMax":[1.1,1.]}]);
        assert!(Impostor::new(atlas, &mut meshes, &mut materials, &mut images).is_err());
        assert!(meshes.is_empty() && materials.is_empty() && images.is_empty());
    }

    #[test]
    fn clones_share_handles_and_replacement_preserves_the_child() {
        let mut app = App::new();
        app.add_plugins(TransformPlugin)
            .add_observer(insert_card)
            .add_observer(remove_card);
        let mut meshes = Assets::default();
        let mut materials = Assets::default();
        let mut images = Assets::default();
        let mut bake = || Impostor::new(atlas(), &mut meshes, &mut materials, &mut images).unwrap();
        let tree = bake();
        let pose = Transform::from_xyz(1., 2., 3.)
            .with_rotation(Quat::from_rotation_y(1.2))
            .with_scale(Vec3::new(1., 2., 3.));
        let a = app.world_mut().spawn((tree.clone(), pose)).id();
        let b = app.world_mut().spawn(tree).id();
        app.update();
        let ca = app.world().get::<Children>(a).unwrap()[0];
        let cb = app.world().get::<Children>(b).unwrap()[0];
        assert_eq!(app.world().get::<Mesh3d>(ca), app.world().get::<Mesh3d>(cb));
        let material = |id| {
            app.world()
                .get::<MeshMaterial3d<ImpostorMaterial>>(id)
                .unwrap()
                .0
                .id()
        };
        assert_eq!(material(ca), material(cb));
        assert_eq!(app.world().get::<Transform>(ca), Some(&Transform::IDENTITY));
        assert_eq!(
            app.world().get::<GlobalTransform>(ca),
            app.world().get::<GlobalTransform>(a)
        );

        let other = app.world_mut().spawn(ChildOf(a)).id();
        app.world_mut().entity_mut(a).insert(bake());
        app.update();
        assert_eq!(app.world().get::<Children>(a).unwrap().len(), 2);
        assert_ne!(
            app.world().get::<Mesh3d>(ca).unwrap(),
            app.world().get::<Mesh3d>(cb).unwrap()
        );
        app.world_mut().entity_mut(a).remove::<Impostor>();
        app.update();
        assert!(app.world().get_entity(ca).is_err());
        assert!(app.world().get_entity(other).is_ok());
        assert!(app.world().get_entity(cb).is_ok());
        app.world_mut().entity_mut(b).despawn();
        app.update();
        assert!(app.world().get_entity(cb).is_err());
    }
}
