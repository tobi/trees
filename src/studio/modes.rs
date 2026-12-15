//! World systems for a single specimen, a managed stand and a live graph preview.
use super::*;
use bevy::camera::Viewport;
use treegen_render::{
    age::{Growth, GrowthPlayback, GrowthSet},
    forest::{ForestPlugin, ForestSet, Grove},
};

pub(super) struct ModesPlugin;
impl Plugin for ModesPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ForestPlugin).add_systems(
            Update,
            (
                read_age.after(GrowthSet).before(keyboard),
                focus_leaves
                    .after(PlantRenderSet)
                    .after(apply)
                    .before(animate),
                write_age.after(apply).before(sync_scene),
                sync_scene.after(apply).before(animate).before(ForestSet),
            ),
        );
    }
}
// The specimen and the stand each own a clock. Only the visible clock
// drives the editor. Commands in this frame override the last tick.
fn read_age(
    clocks: Query<(&Growth, &GrowthPlayback, Has<Grove>), Or<(With<Specimen>, With<Grove>)>>,
    mut t: ResMut<Tools>,
    mut e: ResMut<Editor>,
) {
    if !t.growing {
        return;
    }
    if !matches!(t.tab, Tab::Forest | Tab::Shape) || t.focus.is_some() || t.drag.is_some() {
        t.growing = false;
        return;
    }
    if let Some((age, clock, _)) = clocks.iter().find(|(_, _, forest)| *forest == t.forest()) {
        if growth::age(&e.p) != age.years {
            e.p["age"] = age.years.into();
        }
        t.growing = clock.running;
    }
}
fn write_age(
    mut clocks: Query<
        (&mut Growth, &mut GrowthPlayback, Has<Grove>),
        Or<(With<Specimen>, With<Grove>)>,
    >,
    t: Res<Tools>,
    e: Res<Editor>,
) {
    for (mut age, mut clock, forest) in &mut clocks {
        let visible = forest == t.forest();
        let playing = visible && t.growing;
        if visible {
            age.set_if_neq(Growth::from_recipe(&e.p));
        }
        if clock.running != playing {
            clock.running = playing;
            clock.seconds_per_step = 0.16;
        }
    }
}
pub(super) fn fit(e: &mut Editor, tab: Tab) {
    e.fit();
    if tab == Tab::Forest {
        e.pitch = 0.58;
    }
}
pub(super) fn initial(t: &mut Tools, e: &mut Editor) {
    t.tab = match e.p["workspace"].as_str() {
        Some("profile") => Tab::Profile,
        Some("forest") => Tab::Forest,
        Some("impostor") => Tab::Impostor,
        Some("shader") => Tab::Nodes,
        Some("leaves") => {
            t.frame_leaf = true;
            Tab::Material
        }
        Some("tree") => Tab::Shape,
        _ if e.p["shader"].is_object() || e.p["shader"].is_string() => Tab::Nodes,
        _ => Tab::Shape,
    };
    fit(e, t.tab);
}
pub(super) fn sync_scene(
    atlas: Res<super::atlas::AtlasPreview>,
    mut commands: Commands,
    tools: Res<Tools>,
    e: Res<Editor>,
    mut camera: Single<&mut Camera, With<Camera3d>>,
    win: Single<&Window>,
    scale: Res<UiScale>,
    mut specimen: Single<&mut Visibility, With<Specimen>>,
    stand: Query<Entity, With<Grove>>,
    mut last: Local<Value>,
) {
    let mode = tools.tab;
    let forest = tools.forest();
    specimen.set_if_neq(if forest || (tools.billboard() && atlas.live()) {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    });
    let viewport = if mode == Tab::Nodes {
        let dpi = scale.0 * win.scale_factor();
        let w = win.physical_width().max(1);
        let h = win.physical_height().max(1);
        let width = ((board::DOCK * dpi).round() as u32).clamp(1, w);
        let top = (((68. + board::TOPBAR) * dpi).round() as u32).min(h - 1);
        Some(Viewport {
            physical_position: UVec2::new(w - width, top),
            physical_size: UVec2::new(
                width,
                ((board::PREVIEW * dpi).round() as u32).clamp(1, h - top),
            ),
            ..default()
        })
    } else {
        None
    };
    if camera
        .viewport
        .as_ref()
        .map(|v| (v.physical_size, v.physical_position))
        != viewport
            .as_ref()
            .map(|v| (v.physical_size, v.physical_position))
    {
        camera.viewport = viewport;
    }
    if !forest {
        *last = Value::Null;
        for g in &stand {
            commands.entity(g).despawn();
        }
        return;
    }
    if *last == e.p {
        return;
    }
    if let (Some(previous), Some(next)) = (last.as_object_mut(), e.p.as_object()) {
        // The renderer propagates the stand clock. Avoid planning the same
        // placement again when just the age or site control changed.
        for k in ["age", "site"] {
            if let Some(v) = next.get(k) {
                previous.insert(k.into(), v.clone());
            } else {
                previous.remove(k);
            }
        }
        if *last == e.p && !stand.is_empty() {
            return;
        }
    }
    *last = e.p.clone();
    let f = treegen_forest::plan(&e.p);
    let s = 6.9 / f.radius.max(0.01);
    let bundle = (Grove(f), Transform::from_scale(Vec3::splat(s)));
    if let Ok(id) = stand.single() {
        commands.entity(id).insert(bundle);
    } else {
        commands.spawn((bundle, Growth::from_recipe(&e.p), GrowthPlayback::default()));
    }
}
pub(super) fn render_recipe(recipe: &Value) -> Value {
    // View settings and node coordinates do not affect geometry or material caches.
    let mut p = recipe.clone();
    if let Some(map) = p.as_object_mut() {
        for k in [
            "workspace",
            "views",
            "tileSize",
            "elevation",
            "atlasFrame",
            "map",
            "trees",
            "spacing",
            "mix",
            "pool",
            "shrubs",
            "grass",
            "trail",
            "grouping",
        ] {
            map.remove(k);
        }
    }
    if p["shader"].is_object() {
        for stage in ["leaf", "bark", "vertex"] {
            if let Some(rows) = p["shader"][stage].as_array_mut() {
                for n in rows {
                    if let Some(map) = n.as_object_mut() {
                        map.remove("x");
                        map.remove("y");
                    }
                }
            }
        }
    }
    p
}

// Pick an actual point on the visible outer crown. A fixed "top third"
// target can land in empty air for saplings, sparse crowns and shrubs.
// Only inspect the CPU buffer when requested, never during idle frames.
fn focus_leaves(
    mut tools: ResMut<Tools>,
    mut e: ResMut<Editor>,
    specimen: Single<Entity, With<Specimen>>,
    parts: Query<(&ChildOf, &Name, &Mesh3d)>,
    meshes: Res<Assets<Mesh>>,
    gpu: Res<treegen_render::gpu::GpuScene>,
) {
    if !tools.frame_leaf {
        return;
    }
    tools.frame_leaf = false;
    let h = num(&e.p, "height", 10.).clamp(0.005, 150.);
    let scale = 10. / h;
    let pitch = 0.54;
    let view = Quat::from_rotation_y(e.yaw) * Quat::from_rotation_x(-pitch);
    let axis = view * Vec3::Z;
    // Compute plants have no Mesh3d positions in the main world. Their
    // compact leaf poses select the focus without a GPU readback.
    let focus = if let Some(group) = gpu.groups.first().filter(|_| !tools.forest()) {
        group.plan().focus(axis, h).map(|pos| pos * scale)
    } else {
        parts
            .iter()
            .find(|(parent, name, _)| parent.parent() == *specimen && name.as_str() == "Leaves")
            .and_then(|(_, _, mesh)| meshes.get(&mesh.0))
            .and_then(|m| m.attribute(Mesh::ATTRIBUTE_POSITION))
            .and_then(|attribute| attribute.as_float3())
            .and_then(|points| {
                let score = |p: Vec3| {
                    let d = p - Vec3::Y * 6.5;
                    d.dot(axis) - 0.055 * d.length_squared()
                };
                points
                    .iter()
                    .step_by(3)
                    .map(|p| Vec3::from(*p) * scale)
                    .max_by(|&a, &b| score(a).total_cmp(&score(b)))
            })
    };
    let Some(focus) = focus else {
        e.fit();
        e.status = "No foliage on this specimen".into();
        tools.notice_time = 3.;
        return;
    };
    e.pan = Vec2::ZERO;
    e.pitch = pitch;
    e.zoom = if e.selected().kind == "shrub" {
        6.
    } else if e.lod == 2 {
        8.5
    } else {
        14.
    };
    e.canopy = Some(focus - axis * 0.38);
}
