//! Run with `cargo run --release --locked --example trackside`.
//! A single driver's camera laps a 240 m radius bend at 144 km/h.
//! Hold Down to slow to 36 km/h or Space to stop the camera.
use bevy::{
    camera::visibility::{VisibilityRange, VisibilitySystems},
    light::CascadeShadowConfigBuilder,
    prelude::*,
    transform::TransformSystems,
};
use std::f32::consts::{FRAC_PI_2, TAU};
use treegen_render::{
    Plant, TreePlugin, Wind,
    gpu::{GpuScene, GpuVegetationPlugin, Group, Placement},
    impostor::{Impostor, ImpostorMaterial, ImpostorPlugin},
    timing::{Timing, TimingPlugin},
};

const RADIUS: f32 = 240.;
const SKY: Color = Color::srgb(0.69, 0.81, 0.90);

/// Complete demonstration scene. Install after DefaultPlugins on a fresh App.
pub struct TracksidePlugin;
impl Plugin for TracksidePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            TreePlugin,
            ImpostorPlugin,
            TimingPlugin,
            GpuVegetationPlugin,
        ))
        .insert_resource(ClearColor(SKY))
        .insert_resource(Wind(0.18))
        .add_systems(Startup, circuit)
        .add_systems(Update, (drive, telemetry))
        .add_systems(
            PostUpdate,
            set_ranges
                .after(TransformSystems::Propagate)
                .before(VisibilitySystems::CheckVisibility),
        );
    }
}

// Adjacent LODs share exactly the same dither margin, in metres.
#[derive(Component)]
struct Band(usize);
const MARGINS: [(f32, f32); 5] = [(0., 0.), (18., 23.), (42., 52.), (86., 102.), (190., 220.)];

// VisibilityRange is per drawable. Plant creates bark and foliage in Update,
// while Impostor creates a stable camera-facing quad on insertion.
// Added<Mesh3d> also catches replacement children after a recipe change.
fn set_ranges(
    mut commands: Commands,
    new_meshes: Query<(Entity, &ChildOf), Added<Mesh3d>>,
    bands: Query<&Band>,
) {
    for (mesh, parent) in &new_meshes {
        let Ok(&Band(i)) = bands.get(parent.parent()) else {
            continue;
        };
        let (a, b) = MARGINS[i];
        let (c, d) = MARGINS[i + 1];
        commands.entity(mesh).insert(VisibilityRange {
            start_margin: a..b,
            end_margin: c..d,
            use_aabb: false,
        });
    }
}

fn circuit(
    mut commands: Commands,
    mut fonts: ResMut<Assets<Font>>,
    mut cache: ResMut<treegen_render::PlantCache>,
    mut gpu: ResMut<GpuScene>,
    mut cards: ResMut<Assets<ImpostorMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    // All six prototypes need to coexist in the cache while spawning.
    cache.budget = 96 << 20;
    let font = fonts
        .add(Font::try_from_bytes(include_bytes!("ui_assets/Inter-Regular.ttf").to_vec()).unwrap());
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: px(18),
                left: px(18),
                padding: UiRect::axes(px(16), px(12)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.06, 0.04, 0.86)),
            BorderRadius::all(px(10)),
        ))
        .with_child((
            Text::new("Preparing trees…"),
            TextFont {
                font,
                font_size: 16.,
                ..default()
            },
        ));
    // A prototype owns all its LODs. Changing the camera only updates the
    // view uniform, regardless of the number of roadside placements.
    let recipes = ["English Oak", "Red Maple"].map(|species| {
        treegen_core::resolve(serde_json::json!({
            "species":species, "branches":13, "forks":5, "density":0.9
        }))
        .unwrap()
    });
    let mut rows = [Vec::new(), Vec::new()];
    for i in 0..224 {
        let a = TAU * i as f32 / 224.;
        let side = if i % 2 == 0 { -1. } else { 1. };
        let radius = RADIUS + side * (13. + 3. * (a * 29.).sin());
        let pos = Vec3::new(radius * a.sin(), 0., radius * a.cos());
        rows[usize::from(i % 5 == 1)].push((pos, 2.4 * i as f32, 0.90 + 0.16 * (a * 41.).cos()));
    }
    gpu.track = true;
    for (recipe, row) in recipes.into_iter().zip(rows) {
        if gpu.supported
            && let Some(group) = Group::adaptive(
                &recipe,
                row.iter()
                    .map(|&(p, y, s)| Placement::new(p, y, s))
                    .collect(),
            )
        {
            gpu.groups.push(group);
            continue;
        }
        let mesh = treegen_core::generate(&recipe, 2);
        let atlas = treegen_impostor::bake_textured(&mesh, 8, 128, -0.04, &recipe);
        let card = Impostor::new(atlas, &mut meshes, &mut cards, &mut images).unwrap();
        for (p, y, s) in row {
            let pose = Transform::from_translation(p)
                .with_rotation(Quat::from_rotation_y(y))
                .with_scale(Vec3::splat(s));
            for lod in 0..3 {
                commands.spawn((pose, Band(lod), Plant::new(recipe.clone(), lod as u8)));
            }
            commands.spawn((pose, Band(3), card.clone()));
        }
    }
    // On the indirect path one fragment program shades asphalt, grass,
    // paint, fog and shadows. Keep Bevy meshes on the fallback path.
    if gpu.groups.len() == 2 {
        gpu.demo_circuit = Some(RADIUS);
    } else {
        gpu.racing = false;
        for (offset, width, height, colour) in [
            (0., 400., -0.02, Color::srgb_u8(84, 119, 61)),
            (0., 11., 0., Color::srgb_u8(61, 63, 66)),
            (-5.1, 0.15, 0.01, Color::WHITE),
            (5.1, 0.15, 0.01, Color::WHITE),
        ] {
            let r = RADIUS + offset;
            commands.spawn((
                Mesh3d(
                    meshes.add(
                        Annulus::new(r - width / 2., r + width / 2.)
                            .mesh()
                            .resolution(512),
                    ),
                ),
                MeshMaterial3d(materials.add(colour)),
                Transform::from_xyz(0., height, 0.)
                    .with_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
            ));
        }
        commands.spawn((
            DirectionalLight {
                illuminance: 7500.,
                shadows_enabled: gpu.groups.len() != 2,
                ..default()
            },
            CascadeShadowConfigBuilder {
                num_cascades: 2,
                first_cascade_far_bound: 18.,
                maximum_distance: 62.,
                ..default()
            }
            .build(),
            Transform::from_xyz(-5., 6., 4.).looking_at(Vec3::ZERO, Vec3::Y),
        ));
    }
    commands.spawn((
        Camera3d::default(),
        if gpu.racing { Msaa::Off } else { Msaa::Sample4 },
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        Projection::Perspective(PerspectiveProjection {
            fov: 58_f32.to_radians(),
            ..default()
        }),
        DistanceFog {
            color: SKY,
            falloff: FogFalloff::Linear {
                start: 68.,
                end: 214.,
            },
            ..default()
        },
    ));
}

fn drive(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mut angle: Local<f32>,
    mut camera: Single<&mut Transform, With<Camera3d>>,
) {
    let speed = if keys.pressed(KeyCode::ArrowDown) {
        10.
    } else {
        40.
    };
    if !keys.pressed(KeyCode::Space) {
        *angle = (*angle + speed * time.delta_secs() / RADIUS) % TAU;
    }
    let eye = |a: f32| Vec3::new(RADIUS * a.sin(), 1.32, RADIUS * a.cos());
    camera.set_if_neq(
        Transform::from_translation(eye(*angle)).looking_at(eye(*angle + 18. / RADIUS), Vec3::Y),
    );
}

// Compare the same camera position with and without vegetation. Both sets
// of assets stay resident. Skip several frames after switching to clear the
// render pipeline and discard initial shader compilation.
fn telemetry(
    keys: Res<ButtonInput<KeyCode>>,
    mut timing: ResMut<Timing>,
    mut gpu: ResMut<GpuScene>,
    mut frames: Local<u8>,
    mut vegetation: Query<&mut Visibility, With<Band>>,
    mut msaa: Single<&mut Msaa, With<Camera3d>>,
    mut text: Single<&mut Text>,
) {
    #[cfg(not(target_arch = "wasm32"))]
    let start_hidden = *frames == 0 && std::env::var("TREEGEN_NO_TREES").as_deref() == Ok("1");
    #[cfg(target_arch = "wasm32")]
    let start_hidden = false;
    if keys.just_pressed(KeyCode::KeyR) && gpu.demo_circuit.is_some() {
        gpu.racing = !gpu.racing;
        **msaa = if gpu.racing { Msaa::Off } else { Msaa::Sample4 };
        *frames = 0;
    }
    if start_hidden || keys.just_pressed(KeyCode::KeyV) {
        gpu.enabled = !gpu.enabled;
        for mut v in &mut vegetation {
            *v = if gpu.enabled {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
        *frames = 0;
    }
    if keys.just_pressed(KeyCode::Space) || keys.just_released(KeyCode::Space) {
        *frames = 0;
    }
    if *frames < 8 {
        *frames += 1;
        timing.reset();
    }
    let state = if gpu.enabled { "Trees on" } else { "Trees off" };
    let numbers = if timing.samples == 0 {
        "Warming up".to_owned()
    } else {
        let gpu = timing.gpu_ms.map_or("n/a".into(), |v| format!("{v:.2} ms"));
        let plants = timing
            .vegetation_ms
            .map_or(String::new(), |ms| format!("    Track + trees {ms:.2} ms"));
        format!(
            "{:.1} FPS    Mean {:.2} ms    P95 {:.2} ms    GPU {gpu}{plants}",
            timing.fps, timing.frame_ms, timing.p95_ms
        )
    };
    let speed = if keys.pressed(KeyCode::Space) {
        0
    } else if keys.pressed(KeyCode::ArrowDown) {
        36
    } else {
        144
    };
    let backend = if gpu.groups.is_empty() {
        "Mesh LOD"
    } else if gpu.racing {
        "GPU Racing"
    } else {
        "GPU Full"
    };
    let toggle = if gpu.demo_circuit.is_some() {
        "     R  Full / Racing"
    } else {
        ""
    };
    let line = format!(
        "{speed} km/h     {backend}     {state}     {numbers}\nV  Toggle trees     Space  Hold view     Down  Slow down{toggle}"
    );
    if text.0 != line {
        text.0 = line;
    }
}
