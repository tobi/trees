//! Synchronise forest placements with Plant children. Install alongside TreePlugin.
use super::age::{Growth, GrowthSet};
use super::*;
use treegen_forest::Forest;

#[derive(Component)]
#[require(Transform, Visibility)]
pub struct Grove(pub Forest);

/// Only this plugin's children are managed or removed by a Grove.
#[derive(Component)]
pub struct GroveMember;

#[derive(SystemSet, Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct ForestSet;
pub struct ForestPlugin;
impl Plugin for ForestPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (grow_stands, sync_groves)
                .chain()
                .in_set(ForestSet)
                .after(GrowthSet)
                .before(super::PlantRenderSet),
        );
    }
}

// A stand can own one age clock shared by every tree. A tick changes
// prototype recipes, without touching the spatial plan or ground cover.
fn grow_stands(mut stands: Query<(&mut Grove, &Growth), Or<(Changed<Growth>, Changed<Grove>)>>) {
    for (mut grove, age) in &mut stands {
        for prototype in &mut grove.0.prototypes {
            age.update_recipe(prototype);
        }
    }
}

fn sync_groves(
    mut commands: Commands,
    changed: Query<(Entity, &Grove, Option<&Children>), Changed<Grove>>,
    mut removed: RemovedComponents<Grove>,
    former: Query<&Children, Without<Grove>>,
    mut plants: Query<(&mut Plant, &mut Transform), With<GroveMember>>,
) {
    for root in removed.read() {
        if let Ok(children) = former.get(root) {
            for child in children.iter() {
                if plants.contains(child) {
                    commands.entity(child).despawn();
                }
            }
        }
    }
    for (root, grove, children) in &changed {
        let mut existing = children
            .into_iter()
            .flat_map(|c| c.iter())
            .filter(|&id| plants.contains(id))
            .collect::<Vec<_>>()
            .into_iter();
        for item in &grove.0.instances {
            let Some(recipe) = grove.0.prototypes.get(item.prototype) else {
                continue;
            };
            let pose = Transform {
                translation: Vec3::from(item.position),
                rotation: Quat::from_rotation_y(item.yaw),
                scale: Vec3::splat(item.scale),
            };
            if let Some(id) = existing.next() {
                let (mut plant, mut transform) = plants.get_mut(id).unwrap();
                if plant.lod != 2 || plant.recipe != *recipe {
                    *plant = Plant::new(recipe.clone(), 2);
                }
                transform.set_if_neq(pose);
            } else {
                commands.entity(root).with_child((
                    GroveMember,
                    Plant::new(recipe.clone(), 2),
                    pose,
                ));
            }
        }
        for unused in existing {
            commands.entity(unused).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn a_shared_clock_preserves_placement_and_only_ages_trees() {
        let mut app = App::new();
        app.add_plugins((age::GrowthPlugin, ForestPlugin));
        let planned = treegen_forest::plan(&json!({"species":"English Oak","trees":5,"mix":1}));
        let placement = planned.instances.clone();
        let root = app
            .world_mut()
            .spawn((
                Grove(planned),
                Growth::default(),
                age::GrowthPlayback {
                    running: true,
                    ..default()
                },
            ))
            .id();
        app.update();
        let old: Vec<_> = app.world().get::<Children>(root).unwrap().iter().collect();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(500));
        app.update();
        let grove = app.world().get::<Grove>(root).unwrap();
        assert_eq!(grove.0.instances, placement);
        assert_eq!(
            old,
            app.world()
                .get::<Children>(root)
                .unwrap()
                .iter()
                .collect::<Vec<_>>()
        );
        for (i, id) in old.iter().enumerate() {
            let v = &app.world().get::<Plant>(*id).unwrap().recipe;
            if i < 5 {
                assert_eq!(v["age"], 2);
            } else {
                assert!(v.get("age").is_none());
            }
        }
    }

    #[test]
    fn syncing_keeps_unchanged_members_and_ignores_unrelated_children() {
        let mut app = App::new();
        app.add_plugins(ForestPlugin);
        let create = |count, spacing| {
            Grove(treegen_forest::plan(
                &json!({"trees":count,"spacing":spacing,"grass":0,"shrubs":0,"mix":1}),
            ))
        };
        let root = app.world_mut().spawn(create(7, 5)).id();
        let other = app.world_mut().spawn(ChildOf(root)).id();
        app.update();
        let old: Vec<_> = app
            .world()
            .get::<Children>(root)
            .unwrap()
            .iter()
            .filter(|id| *id != other)
            .collect();
        assert_eq!(old.len(), 7);
        let first = old[0];
        let before = *app.world().get::<Transform>(first).unwrap();
        app.world_mut().entity_mut(root).insert(create(5, 7));
        app.update();
        assert_eq!(app.world().get::<Children>(root).unwrap().len(), 6);
        assert_ne!(app.world().get::<Transform>(first), Some(&before));
        app.world_mut().entity_mut(root).remove::<Grove>();
        app.update();
        assert_eq!(
            app.world()
                .get::<Children>(root)
                .unwrap()
                .iter()
                .collect::<Vec<_>>(),
            [other]
        );
    }
}
