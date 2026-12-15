//! Run with cargo run --release --example grove
use bevy::prelude::*;
use serde_json::json;
use treegen_core::resolve;
use treegen_render::{Plant, TreePlugin, Wind};

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, TreePlugin))
        .insert_resource(Wind(0.5))
        .insert_resource(ClearColor(Color::srgb(0.62, 0.75, 0.81)))
        .add_systems(Startup, grove)
        .run();
}

fn grove(mut commands: Commands) {
    for (i, name) in [
        "Silver Birch",
        "English Oak",
        "Japanese Maple",
        "Blue Spruce",
    ]
    .iter()
    .enumerate()
    {
        let recipe = resolve(json!({"species":name,"seed":71+i})).unwrap();
        commands.spawn((
            Plant::new(recipe, 1),
            Transform::from_xyz(i as f32 * 10. - 15., 0., 0.),
        ));
    }
    commands.spawn((
        DirectionalLight {
            illuminance: 8500.,
            ..default()
        },
        Transform::from_xyz(8., 10., 5.).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0., 9., 33.).looking_at(Vec3::Y * 7., Vec3::Y),
    ));
}
