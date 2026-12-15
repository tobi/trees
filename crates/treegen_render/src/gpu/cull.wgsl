// One invocation per placement, independent of prototype triangle count.
// Each bucket reserves room for every placement, including both sides of
// a dither band. Zero firstInstance keeps this valid on baseline WebGPU.
struct Instance { pose:vec4<f32>, axis:vec4<f32> }
struct Draw { indices:u32, count:atomic<u32>, first:u32, base:i32, offset:u32 }
struct Bounds { sphere:vec4<f32>, count:u32, adaptive:u32, pad:vec2<u32> }
@group(0) @binding(0) var<storage,read> trees:array<Instance>;
@group(0) @binding(1) var<storage,read_write> visible:array<Instance>;
@group(0) @binding(2) var<storage,read_write> commands:array<Draw>;
@group(0) @binding(3) var<uniform> bounds:Bounds;
fn append_instance(bucket:u32, tree:Instance, fade:f32) {
    let i = atomicAdd(&commands[bucket].count, 1u);
    visible[bucket * bounds.count + i] = Instance(tree.pose, vec4(tree.axis.xy,fade,0.));
}
fn intersects(m:mat4x4<f32>, centre:vec3<f32>, r:f32) -> bool {
    let v = m * vec4(centre,1.);
    let rows = transpose(m);
    // Plane tests in homogeneous coordinates for reverse-Z and ortho.
    return v.w+v.x >= -r*length((rows[3]+rows[0]).xyz)
        && v.w-v.x >= -r*length((rows[3]-rows[0]).xyz)
        && v.w+v.y >= -r*length((rows[3]+rows[1]).xyz)
        && v.w-v.y >= -r*length((rows[3]-rows[1]).xyz)
        && v.w-v.z >= -r*length((rows[3]-rows[2]).xyz)
        && v.z >= -r*length(rows[2].xyz);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>) {
    let i=id.x;
    if i>=bounds.count {return;}
    let t=trees[i];
    let d=distance(t.pose.xyz,frame.eye_time.xyz);
    if bounds.adaptive!=0u && d>=220. { return; }
    let centre = t.pose.xyz+vec3(0.,bounds.sphere.y*t.pose.w,0.);
    let radius = bounds.sphere.w*t.pose.w;
    // Shadow casters outside the camera frustum may still be visible on the road.
    if intersects(frame.light,centre,radius) { append_instance(4u,t,1.); }
    if !intersects(frame.clip,centre,radius) {return;}
    if bounds.adaptive==0u {append_instance(0u,t,1.);return;}
    // Negative fade encodes the complementary side of the previous layer.
    if d<23. { append_instance(0u,t,1.-smoothstep(18.,23.,d)); }
    if d>=18. && d<52. {
        append_instance(1u,t,select(1.-smoothstep(42.,52.,d),-(1.-smoothstep(18.,23.,d)),d<23.));
    }
    if d>=42. && d<102. {
        append_instance(2u,t,select(1.-smoothstep(86.,102.,d),-(1.-smoothstep(42.,52.,d)),d<52.));
    }
    if d>=86. {
        append_instance(3u,t,select(1.-smoothstep(190.,220.,d),-(1.-smoothstep(86.,102.,d)),d<102.));
    }
}
