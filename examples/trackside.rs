//! Run with `cargo run --release --locked --example trackside`.
//! See src/trackside.rs for the shared native and WebAssembly implementation.
use bevy::prelude::*;
use treegen::trackside::TracksidePlugin;
fn main() {
    App::new()
        .add_plugins((DefaultPlugins, TracksidePlugin))
        .run();
}
