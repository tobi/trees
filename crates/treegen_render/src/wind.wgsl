#import bevy_pbr::{
    mesh_functions, mesh_view_bindings::globals,
    forward_io::{Vertex, VertexOutput},
    view_transformations::position_world_to_clip,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(100) var<uniform> wind: vec4<f32>;

@vertex
fn vertex(v: Vertex) -> VertexOutput {
    let world = mesh_functions::get_world_from_local(v.instance_index);
    let h = wind.x;
    let p = v.position / h;
    let weight = clamp(p.y, 0.0, 1.2);
    let t = globals.time;
    let gust = sin(1.45*t) + 0.27*sin(3.6*t + 2.3*p.z);
    let bend = weight * weight * 0.038 * gust;
    let flex = sin(3.8*t + p.x*8.0 + p.z*9.0) * length(p.xz) * 0.023;
    let flutter = wind.z * v.uv.y * 0.004 * sin(12.0*t + dot(p, vec3(41.,23.,63.)));
    let delta = vec3(bend + flutter, flex + flutter, bend * 0.36) * h * wind.y * weight;
    var out: VertexOutput;
    out.world_position = world * vec4(v.position + delta, 1.);
    out.position = position_world_to_clip(out.world_position.xyz);
    out.world_normal = mesh_functions::mesh_normal_local_to_world(v.normal, v.instance_index);
    out.color = v.color;
    out.uv = v.uv;
#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    out.instance_index = v.instance_index;
#endif
#ifdef VISIBILITY_RANGE_DITHER
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        v.instance_index, world[3]);
#endif
    return out;
}
