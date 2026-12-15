//! Capture a single ring once, then inspect its tile UVs and channels without
//! rerendering the geometry. The ZIP export uses the same capture path.
use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
#[cfg(not(target_arch = "wasm32"))]
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use treegen_impostor::Atlas;
use treegen_render::impostor::{Impostor, ImpostorMaterial, ImpostorPlugin};

#[derive(Default, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Mode {
    #[default]
    Atlas,
    Billboard,
    Mesh,
}

#[derive(Component)]
struct PreviewCard;

pub(super) struct AtlasPlugin;
impl Plugin for AtlasPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ImpostorPlugin)
            .init_resource::<AtlasPreview>()
            .add_systems(Update, billboard.after(apply).before(modes::sync_scene))
            .add_systems(Update, refresh.after(pointer).before(layout::render));
    }
}

#[derive(Clone, Copy)]
pub(super) struct Settings {
    pub views: usize,
    pub size: usize,
    pub elevation: f32,
}

pub(super) fn settings(p: &Value) -> Settings {
    Settings {
        views: (num(p, "views", 8.) as usize)
            .clamp(4, 16)
            .next_power_of_two(),
        size: (num(p, "tileSize", 128.) as usize)
            .clamp(128, 512)
            .next_power_of_two(),
        elevation: num(p, "elevation", 10.).clamp(-45., 75.),
    }
}

pub(super) const CHANNELS: [&str; 5] = ["Albedo", "Normals", "Depth", "Coverage", "Roughness"];
pub(super) fn channel(p: &Value) -> usize {
    (num(p, "map", 0.) as usize).min(CHANNELS.len() - 1)
}

fn capture(recipe: &Value, lod: u8) -> Atlas {
    let config = settings(recipe);
    let mut model = treegen_core::generate(recipe, lod);
    for (part, k) in [
        (&mut model.wood, "roughness"),
        (&mut model.foliage, "leafRoughness"),
    ] {
        part.material
            .roughness
            .get_or_insert(num(recipe, k, 0.7).clamp(0.09, 1.));
    }
    let mut atlas = treegen_impostor::bake_textured(
        &model,
        config.views,
        config.size,
        config.elevation.to_radians(),
        recipe,
    );
    atlas.metadata["species"] = recipe["species"].clone();
    atlas.metadata["seed"] = recipe["seed"].clone();
    atlas.metadata["lod"] = json!(lod);
    atlas
}

pub fn export(recipe: &Value, lod: u8) -> Vec<(&'static str, Vec<u8>)> {
    capture(recipe, lod).files()
}

struct Request {
    recipe: Value,
    lod: u8,
}
impl Request {
    // Display-only fields can change while a bake is in flight.
    fn matches(&self, e: &Editor) -> bool {
        if self.lod != e.lod {
            return false;
        }
        let (Some(a), Some(b)) = (self.recipe.as_object(), e.p.as_object()) else {
            return false;
        };
        let view_key = |k: &str| matches!(k, "map" | "atlasFrame");
        a.iter().all(|(k, v)| view_key(k) || b.get(k) == Some(v))
            && b.keys().all(|k| view_key(k) || a.contains_key(k))
    }
    fn run(self) -> (Self, Atlas) {
        let result = capture(&self.recipe, self.lod);
        (self, result)
    }
}

#[derive(Resource, Default)]
pub(super) struct AtlasPreview {
    result: Option<(Request, Atlas)>,
    card: Option<Impostor>,
    #[cfg(not(target_arch = "wasm32"))]
    task: Option<Task<(Request, Atlas)>>,
    pub(super) image: Option<Handle<Image>>,
    pub(super) viewport: Vec2,
    pub(super) updating: bool,
    pub(super) map: usize,
}
impl AtlasPreview {
    pub(super) fn live(&self) -> bool {
        self.card.is_some()
    }
    pub(super) fn displayed(&self) -> Option<Settings> {
        self.result.as_ref().map(|(r, _)| settings(&r.recipe))
    }
    fn show(&mut self, images: &mut Assets<Image>, map: usize) {
        let Some((_, atlas)) = &self.result else {
            return;
        };
        let mut pixels = atlas.rgba.clone();
        if map != 0 {
            for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
                match map {
                    1 => p[..3].copy_from_slice(&atlas.normals[3 * i..3 * i + 3]),
                    2 => p[..3].fill(atlas.depth[i]),
                    3 => {
                        let a = p[3];
                        p.copy_from_slice(&[a, a, a, 255]);
                    }
                    4 => p[..3].fill(atlas.roughness[i]),
                    _ => unreachable!(),
                }
            }
        }
        let image = Image::new(
            Extent3d {
                width: atlas.width as u32,
                height: atlas.height as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        self.map = map;
        self.image = Some(images.add(image));
    }
}

// Keep the last successful capture visible while a new bake is in flight.
// Switching to a mesh uses the same camera and leaves the GPU assets cached.
fn billboard(
    mut commands: Commands,
    tools: Res<Tools>,
    mut preview: ResMut<AtlasPreview>,
    cards: Query<Entity, With<PreviewCard>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ImpostorMaterial>>,
) {
    if !tools.billboard() {
        for id in &cards {
            commands.entity(id).despawn();
        }
        return;
    }
    let preview = &mut *preview;
    let Some((request, atlas)) = &preview.result else {
        return;
    };
    let fresh = preview.card.is_none();
    if fresh {
        preview.card = Impostor::from_atlas(atlas, &mut meshes, &mut materials, &mut images).ok();
    }
    let Some(card) = &preview.card else { return };
    let scale = 10. / num(&request.recipe, "height", 10.).clamp(0.005, 150.);
    if let Ok(id) = cards.single() {
        if fresh {
            commands
                .entity(id)
                .insert((card.clone(), Transform::from_scale(Vec3::splat(scale))));
        }
    } else {
        commands.spawn((
            PreviewCard,
            card.clone(),
            Transform::from_scale(Vec3::splat(scale)),
        ));
    }
}

fn refresh(
    e: Res<Editor>,
    tools: Res<Tools>,
    mut preview: ResMut<AtlasPreview>,
    mut images: ResMut<Assets<Image>>,
    window: Single<&Window>,
    scale: Res<UiScale>,
) {
    if tools.tab != Tab::Impostor {
        // A high-resolution atlas can be tens of MB. Release the CPU maps and
        // texture on exit, and retire any completed background job.
        if preview.image.is_some() {
            preview.card = None;
            preview.image = None;
            preview.result = None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if preview.task.as_ref().is_some_and(|task| task.is_finished()) {
            preview.task = None;
        }
        return;
    }
    let preview = &mut *preview;
    preview.viewport = Vec2::new(window.width(), window.height()) / scale.0 - Vec2::new(588., 104.);
    let map = channel(&e.p);
    #[cfg(not(target_arch = "wasm32"))]
    if preview.task.as_ref().is_some_and(|task| task.is_finished()) {
        let (request, atlas) = block_on(preview.task.take().unwrap());
        if request.matches(&e) {
            preview.card = None;
            preview.result = Some((request, atlas));
            preview.show(&mut images, map);
        }
    }
    if preview.map != map && preview.result.is_some() {
        preview.show(&mut images, map);
    }
    preview.updating = !preview.result.as_ref().is_some_and(|(r, _)| r.matches(&e));
    if !preview.updating || matches!(tools.drag, Some(Drag::Slider { .. })) {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if preview.task.is_some() {
        return;
    }
    let request = Request {
        recipe: e.p.clone(),
        lod: e.lod,
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Keep at most one worker alive. A superseded result is discarded
        // before its pixels can replace the current texture.
        preview.task = Some(AsyncComputeTaskPool::get().spawn(async move { request.run() }));
    }
    #[cfg(target_arch = "wasm32")]
    {
        preview.card = None;
        preview.result = Some(request.run());
        preview.show(&mut images, map);
        preview.updating = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_controls_reuse_the_capture() {
        let mut editor = Editor::new(catalog()[0].recipe.clone(), 2);
        let request = Request {
            recipe: editor.p.clone(),
            lod: 2,
        };
        editor.p["map"] = json!(2);
        editor.p["atlasFrame"] = json!(3);
        assert!(request.matches(&editor));
        editor.p["elevation"] = json!(-30);
        assert!(!request.matches(&editor));
        assert_eq!(settings(&editor.p).elevation, -30.);
        editor.p = request.recipe.clone();
        editor.lod = 1;
        assert!(!request.matches(&editor));
    }
}
