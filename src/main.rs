mod track_bench;
use bevy::prelude::*;
mod entry;
mod studio;
mod ui_assets;
use serde_json::{Value, json};
#[cfg(not(target_arch = "wasm32"))]
use std::{env, fs};
use treegen::*;

#[cfg(not(target_arch = "wasm32"))]
fn load(path: &str) -> Result<Value, String> {
    let data = fs::read(path).map_err(|e| e.to_string())?;
    resolve(serde_json::from_slice(&data).map_err(|e| e.to_string())?)
}
#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let mut p = catalog()[0].recipe.clone();
    let mut lod = 1u8;
    let mut output = None;
    let mut bundle = None;
    let mut forest = None;
    let mut atlas = None;
    let mut profile = None;
    let mut samples = 3usize;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("Missing value after {arg}"))
        };
        match arg.as_str() {
            "--list" => {
                for s in catalog() {
                    println!("{}\t{}\t{}", s.name, s.latin, s.kind)
                }
                return Ok(());
            }
            "--help" | "-h" => {
                println!(
                    "treegen [--list] [--species NAME | --load FILE] [--seed N] [--set KEY=JSON] [--lod 0|1|2] [--age YEARS] [--site SITE] [--view tree|leaves|forest|shader|impostor|profile|trackside|racing] [--profile FILE.json] [--samples N] [--forest FILE.glb] [--atlas FILE.zip] [--levels PREFIX] [--export FILE.glb|FILE.obj|FILE.json]"
                );
                return Ok(());
            }
            "--species" => p = resolve(json!({"species":value()?}))?,
            "--load" => p = load(&value()?)?,
            "--seed" => p["seed"] = json!(value()?.parse::<u32>().map_err(|_| "Invalid seed")?),
            "--lod" => {
                lod = value()?
                    .parse::<u8>()
                    .ok()
                    .filter(|v| *v <= 2)
                    .ok_or("Invalid LOD")?
            }
            "--profile" => profile = Some(value()?),
            "--samples" => {
                samples = value()?
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=bench::MAX_SAMPLES).contains(n))
                    .ok_or("Samples must be 1 to 15")?
            }
            "--forest" => forest = Some(value()?),
            "--atlas" => atlas = Some(value()?),
            "--age" => {
                p["age"] = json!(value()?.parse::<u32>().map_err(|_| "Invalid age")?.min(500))
            }
            "--site" => p["site"] = value()?.into(),
            "--view" => p["workspace"] = value()?.into(),
            "--levels" => bundle = Some(value()?),
            "--export" => output = Some(value()?),
            "--set" => {
                let setting = value()?;
                let (k, v) = setting.split_once('=').ok_or("Use KEY=JSON")?;
                p[k] = serde_json::from_str(v).map_err(|e| e.to_string())?;
            }
            _ => return Err(format!("Unknown argument {arg}. Try --help")),
        }
    }
    if let Some(path) = profile {
        let reports = [0, 1, 2].map(|lod| bench::measure(&p, lod, samples));
        let summary = bench::summary(&p, &reports, samples);
        for r in reports {
            println!(
                "LOD {}    {} triangles    {:.2} ms build    {:.2} ms textures    CPU 128/256/512/1024 px {:.2?} ms",
                r.lod, r.triangles, r.generation_ms, r.texture_ms, r.render_ms
            );
        }
        return fs::write(path, serde_json::to_vec_pretty(&summary).unwrap())
            .map_err(|e| e.to_string());
    }
    if let Some(path) = forest {
        return fs::write(
            path,
            treegen_forest::glb(&treegen_forest::plan(&p)).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string());
    }
    if let Some(path) = atlas {
        return fs::write(path, atlas_zip(&p, lod).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string());
    }
    if let Some(base) = bundle {
        return export::levels(&base, &p).map_err(|e| e.to_string());
    }
    if let Some(path) = output {
        return export::save(path, &p, lod).map_err(|e| e.to_string());
    }
    start(p, lod);
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
#[cfg(target_arch = "wasm32")]
mod web;

fn atlas_zip(p: &Value, lod: u8) -> std::io::Result<Vec<u8>> {
    use std::io::{Cursor, Write};
    use zip::{ZipWriter, write::SimpleFileOptions};
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in studio::atlas::export(p, lod) {
        archive.start_file(name, options)?;
        archive.write_all(&bytes)?;
    }
    archive.start_file("recipe.json", options)?;
    serde_json::to_writer_pretty(&mut archive, p)?;
    Ok(archive.finish()?.into_inner())
}
#[derive(Component)]
struct Specimen;
fn start(p: Value, lod: u8) {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "TreeGen  /  Botanical studio".into(),
            resolution: (1440, 900).into(),
            #[cfg(not(target_arch = "wasm32"))]
            present_mode: if env::var("TREEGEN_UNCAPPED").as_deref() == Ok("1") {
                bevy::window::PresentMode::AutoNoVsync
            } else {
                default()
            },
            #[cfg(target_arch = "wasm32")]
            canvas: Some("#treegen".into()),
            #[cfg(target_arch = "wasm32")]
            fit_canvas_to_parent: true,
            #[cfg(target_arch = "wasm32")]
            prevent_default_event_handling: true,
            ..default()
        }),
        ..default()
    }));
    if p["workspace"] == "trackside" || p["workspace"] == "racing" {
        app.add_plugins((trackside::TracksidePlugin, track_bench::TrackBenchPlugin));
        app.world_mut()
            .resource_mut::<treegen_render::gpu::GpuScene>()
            .racing = p["workspace"] == "racing";
    } else {
        app.add_plugins((
            TreePlugin,
            treegen_render::gpu::GpuVegetationPlugin,
            studio::StudioPlugin,
        ))
        .insert_resource(ClearColor(Color::srgb_u8(229, 234, 228)))
        .insert_resource(AmbientLight {
            color: Color::WHITE,
            brightness: 480.,
            ..default()
        })
        .insert_resource(Editor::new(p, lod))
        .add_systems(Startup, setup)
        .add_systems(Update, animate);
    }
    #[cfg(target_arch = "wasm32")]
    app.add_systems(Last, web_ready);
    app.run();
}
#[derive(Resource)]
struct Editor {
    p: Value,
    lod: u8,
    search: String,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: Vec2,
    canopy: Option<Vec3>,
    wind: f32,
    sun: f32,
    base: String,
    status: String,
    history: Vec<Value>,
    redo: Vec<Value>,
    kind: String,
    draw: bool,
    stroke: Vec<[f32; 3]>,
    anchor: f32,
}
impl Editor {
    // Reserve the library and inspector widths when framing a narrow window.
    fn camera_distance(&self, win: &Window, scale: &UiScale) -> f32 {
        let scene_width = (win.width() - (278. + 310.) * scale.0).max(1.);
        let framing = (0.94 * win.height() / scene_width).clamp(1., 3.);
        25.5 * framing / self.zoom
    }
    fn new(p: Value, lod: u8) -> Self {
        Self {
            p,
            lod,
            search: String::new(),
            yaw: 0.45,
            pitch: 0.13,
            zoom: 1.,
            pan: Vec2::ZERO,
            canopy: None,
            wind: 0.32,
            sun: 0.8,
            base: "specimen".into(),
            status: String::new(),
            history: vec![],
            redo: vec![],
            kind: "All".into(),
            draw: false,
            stroke: vec![],
            anchor: 0.45,
        }
    }
}
fn setup(
    mut c: Commands,
    ed: Res<Editor>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
) {
    c.spawn((
        Camera2d,
        IsDefaultUiCamera,
        Camera {
            order: 1,
            clear_color: ClearColorConfig::None,
            ..default()
        },
    ));
    c.spawn((
        Camera3d::default(),
        Transform::from_xyz(0., 6., 18.).looking_at(Vec3::Y * 5., Vec3::Y),
        bevy::core_pipeline::tonemapping::Tonemapping::None,
    ));
    c.spawn((
        DirectionalLight {
            shadows_enabled: true,
            illuminance: 6200.,
            ..default()
        },
        Transform::from_xyz(5., 10., 4.).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    c.spawn((
        studio::soil::Ground,
        Mesh3d(meshes.add(Cylinder::new(7.4, 0.13).mesh().resolution(128))),
        MeshMaterial3d(mats.add(StandardMaterial {
            base_color: Color::srgb_u8(137, 149, 130),
            perceptual_roughness: 1.,
            ..default()
        })),
        Transform::from_xyz(0., -0.08, 0.),
    ));
    c.spawn((
        Specimen,
        treegen_render::age::Growth::from_recipe(&ed.p),
        treegen_render::age::GrowthPlayback::default(),
        Plant {
            recipe: ed.p.clone(),
            lod: ed.lod,
        },
        Transform::from_scale(Vec3::splat(10. / num(&ed.p, "height", 10.).max(0.005))),
        Visibility::default(),
    ));
}
fn animate(
    tools: Res<studio::Tools>,
    win: Single<&Window>,
    scale: Res<UiScale>,
    ed: Res<Editor>,
    mut wind: ResMut<Wind>,
    mut light: Single<&mut DirectionalLight>,
    mut cam: Single<&mut Transform, With<Camera3d>>,
    mut sun: Single<&mut Transform, (With<DirectionalLight>, Without<Camera3d>)>,
    mut tree: Single<
        &mut Transform,
        (With<Specimen>, Without<Camera3d>, Without<DirectionalLight>),
    >,
) {
    let rot = Quat::from_rotation_y(ed.yaw) * Quat::from_rotation_x(-ed.pitch);
    let (center_y, distance) = if tools.profiling() {
        if tools.forest() {
            (1.5, 18.5 / ed.zoom)
        } else {
            (5., 17. / ed.zoom)
        }
    } else if tools.forest() {
        (1.52, ed.camera_distance(&win, &scale) * 0.98)
    } else if tools.graph() {
        (5., 27. / ed.zoom)
    } else {
        (5., ed.camera_distance(&win, &scale))
    };
    let center = ed.canopy.unwrap_or(Vec3::Y * center_y) + rot * ed.pan.extend(0.);
    cam.set_if_neq(
        Transform::from_translation(center + rot * Vec3::Z * distance).looking_at(center, Vec3::Y),
    );
    sun.set_if_neq(
        Transform::from_xyz(ed.sun.cos() * 8., 10., ed.sun.sin() * 8.)
            .looking_at(Vec3::ZERO, Vec3::Y),
    );
    let illuminance = if tools.forest() { 4450. } else { 6200. };
    if light.illuminance != illuminance {
        light.illuminance = illuminance;
    }
    if wind.0 != ed.wind {
        wind.0 = ed.wind;
    }
    let s = Vec3::splat(10. / num(&ed.p, "height", 10.).clamp(0.005, 150.));
    if tree.scale != s {
        tree.scale = s;
    }
}

#[cfg(target_arch = "wasm32")]
fn web_ready(
    mut frames: Local<u8>,
    meshes: Query<&Mesh3d, With<Name>>,
    gpu: Option<Res<treegen_render::gpu::GpuScene>>,
) {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen(
        inline_js = "export function showEditor(){ window.dispatchEvent(new Event('treegen-ready')); }"
    )]
    extern "C" {
        fn showEditor();
    }
    // The atlas workspace intentionally hides prepared GPU geometry.
    let indirect = gpu.is_some_and(|s| s.supported && !s.groups.is_empty());
    if *frames < 4 && (indirect || !meshes.is_empty()) {
        *frames += 1;
        if *frames == 4 {
            showEditor();
        }
    }
}
