//! Camera-facing, single-ring tree impostors. Add [`ImpostorPlugin`] to the app.
//! The highest-order active 3D camera drives all cards. The cards use unlit
//! albedo with alpha testing. Bake near the expected viewing elevation.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use treegen_render::impostor::Impostor;
//!
//! fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>,
//!          mut materials: ResMut<Assets<StandardMaterial>>, mut images: ResMut<Assets<Image>>) {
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
    camera::visibility::VisibilitySystems,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    transform::TransformSystems,
};
use serde_json::Value;
use std::{f32::consts::TAU, sync::Arc};
use treegen_impostor::Atlas;

struct Ring {
    pivot: Vec3,
    ground: f32,
    views: Vec<Handle<Mesh>>,
    material: Handle<StandardMaterial>,
}

/// Place at the tree's base. Clones share the texture, material and view meshes.
/// Removing this component or despawning the entity releases its card.
#[derive(Component, Clone)]
#[require(Transform, Visibility)]
pub struct Impostor(Arc<Ring>);

impl Impostor {
    /// Transfer ownership of the RGBA buffer to Bevy.
    pub fn new(
        mut atlas: Atlas,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Result<Self, &'static str> {
        let rgba = std::mem::take(&mut atlas.rgba);
        Self::upload(&atlas, rgba, meshes, materials, images)
    }

    /// Retain an atlas for export or inspection. Only the albedo buffer is copied.
    pub fn from_atlas(
        atlas: &Atlas,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Result<Self, &'static str> {
        Self::upload(atlas, atlas.rgba.clone(), meshes, materials, images)
    }

    fn upload(
        atlas: &Atlas,
        rgba: Vec<u8>,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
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
            || frames.is_empty()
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
        // Rectangle uses top-right, top-left, bottom-left, bottom-right order.
        let mut views = Vec::with_capacity(frames.len());
        for frame in frames {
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
            let mesh = Mesh::from(Rectangle::new(span, span)).with_inserted_attribute(
                Mesh::ATTRIBUTE_UV_0,
                vec![[s, v], [u, v], [u, t], [s, t]],
            );
            views.push(meshes.add(mesh));
        }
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
        let material = materials.add(StandardMaterial {
            base_color_texture: Some(images.add(image)),
            alpha_mode: AlphaMode::Mask(0.35),
            unlit: true,
            cull_mode: None,
            ..default()
        });
        Ok(Self(Arc::new(Ring {
            pivot,
            ground,
            views,
            material,
        })))
    }
}

#[derive(Component)]
struct Card;

pub struct ImpostorPlugin;
impl Plugin for ImpostorPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, manage.before(TransformSystems::Propagate))
            .add_systems(
                PostUpdate,
                orient
                    .after(TransformSystems::Propagate)
                    .before(VisibilitySystems::CheckVisibility),
            );
    }
}

fn manage(
    mut commands: Commands,
    mut removed: RemovedComponents<Impostor>,
    changed: Query<(Entity, &Impostor), Changed<Impostor>>,
    children: Query<&Children>,
    cards: Query<(), With<Card>>,
) {
    let mut clear = |id| {
        if let Ok(list) = children.get(id) {
            for child in list.iter().filter(|&id| cards.contains(id)) {
                commands.entity(child).despawn();
            }
        }
    };
    for id in removed.read().filter(|&id| !changed.contains(id)) {
        clear(id);
    }
    for (id, _) in &changed {
        clear(id);
    }
    for (id, ring) in &changed {
        commands.entity(id).with_child((
            Card,
            Mesh3d(ring.0.views[0].clone()),
            MeshMaterial3d(ring.0.material.clone()),
            bevy::light::NotShadowCaster,
        ));
    }
}

impl Ring {
    fn pose(&self, direction: Vec3) -> (usize, Transform) {
        let normal = direction.try_normalize().unwrap_or(Vec3::Z);
        let right = Vec3::Y.cross(normal).try_normalize().unwrap_or(Vec3::X);
        let up = normal.cross(right);
        let rotation = Quat::from_mat3(&Mat3::from_cols(right, up, normal));
        let n = self.views.len() as f32;
        let index = (normal.x.atan2(normal.z) * n / TAU).round().rem_euclid(n) as usize;
        // Keep the projected foot fixed even when camera pitch differs from the bake.
        let centre = self.pivot + up * (self.ground - self.pivot.dot(up));
        (
            index,
            Transform::from_translation(centre).with_rotation(rotation),
        )
    }
}

fn orient(
    cameras: Query<(&Camera, &GlobalTransform, &Projection), (With<Camera3d>, Without<Card>)>,
    trees: Query<(&Impostor, &GlobalTransform), Without<Card>>,
    mut cards: Query<(&ChildOf, &mut Mesh3d, &mut Transform, &mut GlobalTransform), With<Card>>,
) {
    let Some((_, camera, projection)) = cameras
        .iter()
        .filter(|(c, _, _)| c.is_active)
        .max_by_key(|(c, _, _)| c.order)
    else {
        return;
    };
    for (parent, mut mesh, mut local, mut world) in &mut cards {
        let Ok((tree, root)) = trees.get(parent.parent()) else {
            continue;
        };
        let direction = match projection {
            Projection::Orthographic(_) => *camera.back(),
            _ => camera.translation() - root.transform_point(tree.0.pivot),
        };
        let basis = root.affine().matrix3;
        if basis.determinant() == 0. {
            continue;
        }
        let (index, pose) = tree.0.pose(basis.inverse().mul_vec3(direction));
        let view = &tree.0.views[index];
        if mesh.0 != *view {
            mesh.0 = view.clone();
        }
        local.set_if_neq(pose);
        world.set_if_neq(root.mul_transform(pose));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ring() -> Impostor {
        let atlas = Atlas {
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
        };
        Impostor::new(atlas, &mut default(), &mut default(), &mut default()).unwrap()
    }

    #[test]
    fn azimuth_wraps_and_foot_stays_on_projected_origin() {
        let ring = ring();
        for (i, dir) in [Vec3::Z, Vec3::X, Vec3::NEG_Z, Vec3::NEG_X]
            .into_iter()
            .enumerate()
        {
            let (index, pose) = ring.0.pose(dir);
            assert_eq!(index, i);
            assert_eq!(pose.translation, Vec3::Y * 2.);
            assert!((pose.rotation * Vec3::Z).abs_diff_eq(dir, 1e-5));
        }
        let dir = Vec3::new(-0.1, 0.5, 1.).normalize();
        let (index, pose) = ring.0.pose(dir);
        assert_eq!(index, 0);
        let foot = pose.transform_point(Vec3::NEG_Y * 2.);
        assert!(foot.cross(dir).length() < 1e-5);
    }

    #[test]
    fn clones_share_handles_and_removal_preserves_other_children() {
        let mut app = App::new();
        app.add_plugins((TransformPlugin, ImpostorPlugin));
        let tree = ring();
        let a = app.world_mut().spawn(tree.clone()).id();
        let b = app.world_mut().spawn(tree).id();
        app.update();
        let ca = app.world().get::<Children>(a).unwrap()[0];
        let cb = app.world().get::<Children>(b).unwrap()[0];
        assert_eq!(app.world().get::<Mesh3d>(ca), app.world().get::<Mesh3d>(cb));
        let other = app.world_mut().spawn(ChildOf(a)).id();
        app.world_mut().entity_mut(a).remove::<Impostor>();
        app.update();
        assert!(app.world().get_entity(ca).is_err());
        assert!(app.world().get_entity(other).is_ok());
        assert!(app.world().get_entity(cb).is_ok());
    }
}
