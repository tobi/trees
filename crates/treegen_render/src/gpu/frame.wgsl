struct Frame {
    clip: mat4x4<f32>,
    light: mat4x4<f32>,
    eye_time: vec4<f32>,
    sun_wind: vec4<f32>,
    // xz of shadow receiver centre, half extent, track flag
    ground: vec4<f32>,
    // Racing flag, shadow action (0 redraw, 1 reuse, 2..5 slice),
    // then XZ translation for the future shadow map.
    options: vec4<f32>,
}
@group(1) @binding(0) var<uniform> frame: Frame;
