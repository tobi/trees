//! Connect the editable Plant / Grove entities to the GPU renderer. The
//! authoritative recipe and hierarchy remain available to the inspector,
//! exporter and growth systems even when the drawable lives on the GPU.
use super::*;
use bevy::platform::time::Instant;
use std::sync::Arc;
use treegen_render::{
    forest::{ForestSet, Grove, GroveMember},
    gpu::{GpuManaged, GpuScene, Group, Placement},
};

pub(super) struct VegetationPlugin;
impl Plugin for VegetationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlanCosts>()
            .add_systems(Update, sync.after(ForestSet).before(PlantRenderSet));
    }
}

/// The live geometry allocation and CPU plan for each distinct GPU group.
/// Never report plan generation as the time to expand vertices on the GPU.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub(super) struct PlanCosts {
    pub groups: usize,
    pub instances: usize,
    pub parts: usize,
    pub triangles: usize,
    pub vertices: usize,
    pub mesh_bytes: usize,
    pub texture_bytes: usize,
    pub upload_bytes: usize,
    pub plan_ms: f64,
    pub edit: EditCosts,
}

/// Main-world payload of the most recent change to GPU groups. These costs
/// exclude frame uploads, other ECS work and the GPU's own build timings.
#[derive(Default, Clone, Copy, Debug)]
pub(super) struct EditCosts {
    pub rebuilt: usize,
    pub repositioned: usize,
    pub upload_bytes: usize,
    pub cpu_ms: f64,
}

impl PlanCosts {
    fn include(&mut self, group: &Group, plan_ms: f64) {
        let p = group.plan();
        let n = group.len();
        let indices = p.wood_indices as usize + p.leaf_indices as usize;
        self.groups += 1;
        self.instances += n;
        self.vertices += n * p.vertices as usize;
        self.triangles += n * (indices / 3);
        self.parts += n * (usize::from(p.wood_indices > 0) + usize::from(p.leaf_indices > 0));
        self.mesh_bytes += group.mesh_bytes();
        self.upload_bytes += group.upload_bytes();
        self.plan_ms += plan_ms;
        // Two 256 px RGBA8 maps per group. Count every mip through 1 × 1.
        let bytes = |side: usize| (4 * side * side - 1) / 3 * 4;
        self.texture_bytes += bytes(bark::SIZE) + bytes(leaf::SIZE);
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Pose(Vec3, f32, f32);

struct Slot {
    recipe: Value,
    lod: u8,
    poses: Vec<Pose>,
    group: Option<Arc<Group>>,
    plan_ms: f64,
}

impl Slot {
    fn placements(poses: &[Pose]) -> Vec<Placement> {
        poses
            .iter()
            .map(|&Pose(p, yaw, s)| Placement::new(p, yaw, s))
            .collect()
    }
    fn prepare(recipe: Value, lod: u8, poses: Vec<Pose>) -> Self {
        let start = Instant::now();
        let group = Group::fixed(&recipe, lod, Self::placements(&poses));
        Self {
            recipe,
            lod,
            poses,
            group,
            plan_ms: start.elapsed().as_secs_f64() * 1_000.,
        }
    }
}

#[derive(Default)]
struct Cache {
    // Keep the previous slots only. Growth ticks can reuse unchanged layers,
    // without retaining every year, slider value or detail level in memory.
    slots: Vec<Option<Slot>>,
    forest: Option<bool>,
}

impl Cache {
    fn update(
        &mut self,
        index: usize,
        recipe: &Value,
        lod: u8,
        poses: Vec<Pose>,
        edit: &mut EditCosts,
    ) {
        let slot = &mut self.slots[index];
        if poses.is_empty() {
            *slot = None;
            return;
        }
        if let Some(cached) = slot
            .as_mut()
            .filter(|s| s.lod == lod && s.recipe == *recipe)
        {
            if cached.poses == poses {
                return;
            }
            if let Some(group) = &cached.group {
                // Rearranging a stand keeps the original prototype and its
                // generation time. Only the instance records need replacing.
                let start = Instant::now();
                cached.group = group.with_placements(Slot::placements(&poses));
                if cached.group.is_some() {
                    edit.cpu_ms += start.elapsed().as_secs_f64() * 1_000.;
                    edit.repositioned += 1;
                    edit.upload_bytes += poses.len() * size_of::<Placement>();
                }
                cached.poses = poses;
                return;
            }
        }
        let next = Slot::prepare(recipe.clone(), lod, poses);
        if let Some(group) = &next.group {
            edit.rebuilt += 1;
            edit.upload_bytes += group.upload_bytes();
            edit.cpu_ms += next.plan_ms;
        }
        *slot = Some(next);
    }

    fn managed(&self, index: usize) -> bool {
        self.slots
            .get(index)
            .and_then(Option::as_ref)
            .is_some_and(|s| s.group.is_some())
    }
}

fn assign(commands: &mut Commands, id: Entity, was: bool, planned: bool) {
    if !was && planned {
        commands.entity(id).insert(GpuManaged);
    } else if was && !planned {
        commands.entity(id).remove::<GpuManaged>();
    }
}

// ForestSet has already applied age and emitted each Plant child in placement
// order. Mark GPU roots before the normal mesh builder sees Changed<Plant>.
fn sync(
    mut commands: Commands,
    mut scene: ResMut<GpuScene>,
    mut costs: ResMut<PlanCosts>,
    mut lights: Query<&mut DirectionalLight>,
    mut cache: Local<Cache>,
    tools: Res<Tools>,
    editor: Res<Editor>,
    specimen: Single<(Entity, Ref<Plant>, Has<GpuManaged>, &Visibility), With<Specimen>>,
    forest: Query<(Ref<Grove>, &Transform, &Children)>,
    members: Query<Has<GpuManaged>, With<GroveMember>>,
) {
    if !scene.supported {
        return;
    }
    let stand = tools.forest();
    let (id, plant, managed, visibility) = specimen.into_inner();
    let visible = stand || (*visibility != Visibility::Hidden && !tools.atlas_grid());
    let sunlight = Vec3::new(editor.sun.cos() * 8., 10., editor.sun.sin() * 8.).normalize();
    if scene.sun != sunlight || scene.wind != editor.wind {
        scene.sun = sunlight;
        scene.wind = editor.wind;
    }
    let grove = forest.single().ok();
    let dirty = if stand {
        grove.as_ref().is_some_and(|(g, _, _)| g.is_changed())
    } else {
        plant.is_changed()
    };
    if !dirty && cache.forest == Some(stand) {
        let enabled = visible && !scene.groups.is_empty();
        if scene.enabled != enabled {
            scene.enabled = enabled;
        }
        return;
    }

    let mut next = PlanCosts::default();
    if stand {
        let Some((grove, transform, children)) = grove else {
            // A deferred or empty stand cannot display the previous specimen.
            scene.enabled = false;
            scene.groups.clear();
            *costs = default();
            cache.forest = None;
            return;
        };
        let root = &grove.0;
        let mut placements = vec![Vec::new(); root.prototypes.len()];
        for item in &root.instances {
            let p = transform.transform_point(item.position.into());
            placements[item.prototype].push(Pose(p, item.yaw, transform.scale.x * item.scale));
        }
        cache.slots.resize_with(root.prototypes.len(), || None);
        for (i, poses) in placements.into_iter().enumerate() {
            cache.update(
                i,
                &modes::render_recipe(&root.prototypes[i]),
                2,
                poses,
                &mut next.edit,
            );
        }
        let children = children
            .iter()
            .filter_map(|child| members.get(child).ok().map(|gpu| (child, gpu)));
        for ((child, old), item) in children.zip(&root.instances) {
            assign(&mut commands, child, old, cache.managed(item.prototype));
        }
        // Do not build a hidden CPU specimen on a direct forest launch.
        assign(&mut commands, id, managed, true);
    } else {
        cache.slots.resize_with(1, || None);
        let scale = 10. / num(&editor.p, "height", 10.).clamp(0.005, 150.);
        cache.update(
            0,
            &plant.recipe,
            plant.lod,
            vec![Pose(Vec3::ZERO, 0., scale)],
            &mut next.edit,
        );
        assign(&mut commands, id, managed, cache.managed(0));
    }
    cache.forest = Some(stand);
    scene.groups.clear();
    for slot in cache.slots.iter().flatten() {
        if let Some(group) = &slot.group {
            next.include(group, slot.plan_ms);
            scene.groups.push(group.clone());
        }
    }
    // The compute renderer supplies its own animated shadow map. Keep the
    // standard directional shadow pass for ordinary meshes in a mixed grove.
    let need_bevy_shadows = cache
        .slots
        .iter()
        .flatten()
        .any(|slot| slot.group.is_none());
    for mut light in &mut lights {
        if light.shadows_enabled != need_bevy_shadows {
            light.shadows_enabled = need_bevy_shadows;
        }
    }
    scene.enabled = visible && !scene.groups.is_empty();
    // Opening the profiler can mark the scene dirty through workspace
    // metadata. Preserve the actual edit behind that no-op update.
    if next.edit.rebuilt == 0 && next.edit.repositioned == 0 && next.groups == costs.groups {
        next.edit = costs.edit;
    }
    *costs = next;
}

#[cfg(test)]
mod tests {
    use super::*;
    use treegen_forest::{Forest, Instance};

    fn studio() -> (App, Entity) {
        let mut app = App::new();
        let tree = catalog()[0].recipe.clone();
        app.insert_resource(Editor::new(tree.clone(), 2))
            .insert_resource(GpuScene {
                supported: true,
                ..default()
            })
            .init_resource::<Tools>()
            .add_plugins((treegen_render::forest::ForestPlugin, VegetationPlugin));
        let root = app.world_mut().spawn((Specimen, Plant::new(tree, 2))).id();
        (app, root)
    }

    #[test]
    fn lighting_and_visibility_keep_plan_but_graph_changes_return_to_meshes() {
        let (mut app, root) = studio();
        app.update();
        let group = app.world().resource::<GpuScene>().groups[0].clone();
        assert!(app.world().get::<GpuManaged>(root).is_some());
        let h = num(&app.world().resource::<Editor>().p, "height", 10.);
        assert!(group.plan().focus(Vec3::Z, h).unwrap().is_finite());
        app.world_mut().resource_mut::<Editor>().wind = 0.75;
        *app.world_mut().get_mut::<Visibility>(root).unwrap() = Visibility::Hidden;
        app.update();
        let scene = app.world().resource::<GpuScene>();
        assert!(!scene.enabled);
        assert_eq!(scene.wind, 0.75);
        assert!(Arc::ptr_eq(&group, &scene.groups[0]));

        *app.world_mut().get_mut::<Visibility>(root).unwrap() = Visibility::Inherited;
        app.world_mut().get_mut::<Plant>(root).unwrap().recipe["shader"] = "sakura".into();
        app.update();
        assert!(app.world().get::<GpuManaged>(root).is_some());
        app.world_mut().get_mut::<Plant>(root).unwrap().recipe["shader"] = "unknown".into();
        app.update();
        assert!(app.world().get::<GpuManaged>(root).is_none());
        assert!(app.world().resource::<GpuScene>().groups.is_empty());
        assert_eq!(app.world().resource::<PlanCosts>().instances, 0);
        app.world_mut().get_mut::<Plant>(root).unwrap().recipe["shader"] = Value::Null;
        app.update();
        assert!(app.world().resource::<GpuScene>().enabled);
        assert!(app.world().get::<GpuManaged>(root).is_some());
    }

    #[test]
    fn mixed_grove_shares_placements_and_falls_back_independently() {
        let (mut app, _) = studio();
        app.world_mut().resource_mut::<Tools>().tab = Tab::Forest;
        let instance = |i| Instance {
            prototype: if i == 3 { 2 } else { usize::from(i == 1) },
            position: [i as f32, 0., 0.],
            yaw: 0.,
            scale: 1.,
        };
        let styled = catalog()
            .iter()
            .find(|x| x.kind == "rock")
            .unwrap()
            .recipe
            .clone();
        let forest = Forest {
            prototypes: vec![
                catalog()[0].recipe.clone(),
                styled,
                preset_by_name("Blue Fescue").unwrap().recipe.clone(),
            ],
            instances: (0..4).map(instance).collect(),
            radius: 10.,
        };
        let grove = app.world_mut().spawn(Grove(forest)).id();
        app.update();
        let world = app.world();
        let children = world.get::<Children>(grove).unwrap();
        let managed = children
            .iter()
            .map(|id| world.get::<GpuManaged>(id).is_some())
            .collect::<Vec<_>>();
        assert_eq!(managed, [true, false, true, true]);
        let groups = &world.resource::<GpuScene>().groups;
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[1].len(), 1);
        let costs = world.resource::<PlanCosts>();
        assert_eq!(costs.instances, 3);
        assert_eq!(
            costs.vertices,
            (2 * groups[0].plan().vertices + groups[1].plan().vertices) as usize
        );
        assert_eq!(
            costs.mesh_bytes,
            groups[0].mesh_bytes() + groups[1].mesh_bytes()
        );
        assert!(costs.upload_bytes < costs.mesh_bytes);
        assert_eq!(costs.edit.rebuilt, 2);
        assert_eq!(costs.edit.upload_bytes, costs.upload_bytes);

        let (tree, grass) = (groups[0].clone(), groups[1].clone());
        app.world_mut().get_mut::<Grove>(grove).unwrap().0.instances[0].position[2] = 2.;
        app.update();
        let moved = &app.world().resource::<GpuScene>().groups;
        assert!(!Arc::ptr_eq(&tree, &moved[0]));
        assert!(std::ptr::eq(tree.plan(), moved[0].plan()));
        assert!(Arc::ptr_eq(&grass, &moved[1]));
        let costs = app.world().resource::<PlanCosts>();
        assert_eq!(costs.edit.rebuilt, 0);
        assert_eq!(costs.edit.repositioned, 1);
        assert_eq!(costs.edit.upload_bytes, 2 * size_of::<Placement>());
        assert!(costs.edit.upload_bytes < costs.upload_bytes);
        app.world_mut()
            .get_mut::<Grove>(grove)
            .unwrap()
            .0
            .instances
            .push(instance(4));
        app.update();
        let larger = &app.world().resource::<GpuScene>().groups;
        assert_eq!(larger[0].len(), 3);
        assert!(std::ptr::eq(tree.plan(), larger[0].plan()));
        assert!(Arc::ptr_eq(&grass, &larger[1]));
        assert_eq!(
            app.world().resource::<PlanCosts>().edit.upload_bytes,
            3 * size_of::<Placement>()
        );
        app.world_mut()
            .get_mut::<Grove>(grove)
            .unwrap()
            .0
            .prototypes[0]["age"] = 18.into();
        app.update();
        let updated = &app.world().resource::<GpuScene>().groups;
        assert!(!std::ptr::eq(tree.plan(), updated[0].plan()));
        assert!(Arc::ptr_eq(&grass, &updated[1]));
        let edit = app.world().resource::<PlanCosts>().edit;
        assert_eq!(edit.rebuilt, 1);
        assert_eq!(edit.upload_bytes, updated[0].upload_bytes());
    }
}
