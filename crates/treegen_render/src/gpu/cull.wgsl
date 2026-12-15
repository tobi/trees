// One invocation per placement, independent of prototype triangle count.
// Each bucket reserves room for every placement, including both sides of
// a dither band. Zero firstInstance keeps this valid on baseline WebGPU.
struct Instance { pose:vec4<f32>, axis:vec4<f32> }
struct Draw { indices:u32, count:atomic<u32>, first:u32, base:i32, offset:u32 }
struct Bounds { sphere:vec4<f32>, count:u32, adaptive:u32, cylinder:vec2<f32> }
@group(0) @binding(0) var<storage,read> trees:array<Instance>;
@group(0) @binding(1) var<storage,read_write> visible:array<Instance>;
@group(0) @binding(2) var<storage,read_write> commands:array<Draw>;
@group(0) @binding(3) var<uniform> bounds:Bounds;
fn append_instance(bucket:u32, tree:Instance, fade:f32) {
    let i = atomicAdd(&commands[bucket].count, 1u);
    // The dominant wind wave is uniform across this entire tree.
    let phase=frame.eye_time.w*1.45+dot(tree.pose.xz,vec2(0.16,0.10));
    visible[bucket * bounds.count + i] = Instance(tree.pose, vec4(tree.axis.xy,fade,sin(phase)));
}
// Support radius of a vertical cylinder along a frustum plane normal.
// Node deformations without a radial envelope retain the sphere test.
fn support(n:vec3<f32>, dims:vec3<f32>)->f32{
    if dims.x==0. {return dims.z*length(n);}
    return dims.x*length(n.xz)+dims.y*abs(n.y);
}
fn intersects(m:mat4x4<f32>, centre:vec3<f32>, dims:vec3<f32>) -> bool {
    let v=m*vec4(centre,1.);
    let r=transpose(m);
    return v.w+v.x>=-support((r[3]+r[0]).xyz,dims)
        && v.w-v.x>=-support((r[3]-r[0]).xyz,dims)
        && v.w+v.y>=-support((r[3]+r[1]).xyz,dims)
        && v.w-v.y>=-support((r[3]-r[1]).xyz,dims)
        && v.w-v.z>=-support((r[3]-r[2]).xyz,dims)
        && v.z>=-support(r[2].xyz,dims);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>) {
    let i=id.x;
    if i>=bounds.count || frame.ground.w<0. {return;}
    let t=trees[i];
    let d=distance(t.pose.xyz,frame.eye_time.xyz);
    if bounds.adaptive!=0u && d>=220. { return; }
    let centre = t.pose.xyz+vec3(0.,bounds.sphere.y*t.pose.w,0.);
    // Wind bend is bounded by 0.038 * 1.2^3 * 1.28, plus lateral
    // motion and 0.004 * 1.2 flutter. Keep both sides of every dither band.
    let gust=bounds.sphere.z*abs(frame.sun_wind.w);
    var envelope=bounds.cylinder;
    if envelope.x>0. {envelope+=gust*vec2(0.097,0.005);}
    let radius=vec3(envelope,bounds.sphere.w)*t.pose.w;
    // Shadow casters outside the camera frustum may still be visible on the road.
    if frame.options.y<0.5 && intersects(frame.light,centre,radius) { append_instance(4u,t,1.); }
    if !intersects(frame.clip,centre,radius) {return;}
    if bounds.adaptive==0u {append_instance(0u,t,1.);return;}
    // Negative fade encodes the complementary side of the previous layer.
    let race=frame.options.x>0.5;
    let a=select(vec2(18.,23.),vec2(7.,10.),race);
    let b=select(vec2(42.,52.),vec2(12.,16.),race);
    let c=select(vec2(86.,102.),vec2(23.,31.),race);
    if d<a.y { append_instance(0u,t,1.-smoothstep(a.x,a.y,d)); }
    if d>=a.x && d<b.y {
        append_instance(1u,t,select(1.-smoothstep(b.x,b.y,d),-(1.-smoothstep(a.x,a.y,d)),d<a.y));
    }
    if d>=b.x && d<c.y {
        append_instance(2u,t,select(1.-smoothstep(c.x,c.y,d),-(1.-smoothstep(b.x,b.y,d)),d<b.y));
    }
    if d>=c.x {
        append_instance(3u,t,select(1.-smoothstep(190.,220.,d),-(1.-smoothstep(c.x,c.y,d)),d<c.y));
    }
}
