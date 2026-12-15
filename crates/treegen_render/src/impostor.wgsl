#import bevy_pbr::{
    mesh_functions, mesh_view_bindings::view,
    view_transformations::position_world_to_clip,
}
#ifdef PREPASS_PIPELINE
#import bevy_pbr::prepass_io::{Vertex, VertexOutput}
#else
#import bevy_pbr::forward_io::{Vertex, VertexOutput}
#endif

struct Ring {
    pivot_ground: vec4<f32>,
    frame_count: vec4<f32>,
    tiles: array<vec4<f32>, 16>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(100) var<uniform> ring: Ring;

@vertex
fn vertex(v: Vertex) -> VertexOutput {
    let world = mesh_functions::get_world_from_local(v.instance_index);
    let pivot = ring.pivot_ground.xyz;
    let perspective = view.world_position.xyz - (world * vec4(pivot, 1.0)).xyz;
    let eye = select(perspective, view.world_from_view[2].xyz, view.clip_from_view[3].w == 1.0);

    // Transform a direction, not a point. Work in the baked tree's frame
    // so each instance can have its own yaw, scale and parent transform.
    let local = mesh_functions::get_local_from_world(v.instance_index);
    let direction = (local * vec4(eye, 0.0)).xyz;
    var normal = vec3(0.0, 0.0, 1.0);
    if dot(direction, direction) > 1e-14 {
        normal = normalize(direction);
    }
    var right = vec3(1.0, 0.0, 0.0);
    var turns = 0.0;
    if dot(normal.xz, normal.xz) > 1e-10 {
        right = normalize(vec3(normal.z, 0.0, -normal.x));
        turns = atan2(normal.x, normal.z) * 0.15915494309189535;
    }
    let up = cross(normal, right);
    // Pin the projected foot to the tree base as camera pitch changes.
    let lift = ring.pivot_ground.w - dot(pivot, up);
    let corner = vec4(pivot + right * v.position.x + up * (v.position.y + lift), 1.0);

    // Round to the nearest view and wrap around +Z.
    let count = ring.frame_count.x;
    let index = floor(turns * count + 0.5);
    let tile = ring.tiles[u32(index - count * floor(index / count))];
    var out: VertexOutput;
    out.uv = mix(tile.xy, tile.zw, v.uv);
    out.world_position = world * corner;
    out.position = position_world_to_clip(out.world_position.xyz);
#ifdef PREPASS_PIPELINE
#ifdef NORMAL_PREPASS_OR_DEFERRED_PREPASS
    out.world_normal = mesh_functions::mesh_normal_local_to_world(normal, v.instance_index);
#endif
#ifdef MOTION_VECTOR_PREPASS
    out.previous_world_position = mesh_functions::get_previous_world_from_local(v.instance_index) * corner;
#endif
#ifdef UNCLIPPED_DEPTH_ORTHO_EMULATION
    out.unclipped_depth = out.position.z;
    out.position.z = min(out.position.z, 1.0);
#endif
#else
    out.world_normal = mesh_functions::mesh_normal_local_to_world(normal, v.instance_index);
#endif
#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    out.instance_index = v.instance_index;
#endif
#ifdef VISIBILITY_RANGE_DITHER
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        v.instance_index, world[3]);
#endif
    return out;
}
