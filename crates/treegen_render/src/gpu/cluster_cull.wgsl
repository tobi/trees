// Two bounded spill slots for Fine meshes crossing the edge of the view.
// Blocks share original vertices and materials. Draw arguments and indices
// live in one allocation, so no GPU count ever has to return to the CPU.
struct Box { mid:vec4<f32>, extent:vec4<f32> }
struct Instance { pose:vec4<f32>, axis:vec4<f32> }
struct Draw { indices:atomic<u32>, instances:atomic<u32>, first:u32, base:i32, offset:u32 }
struct Result { draws:array<Draw,2>, indices:array<u32> }
@group(0) @binding(0) var<storage,read> source:array<u32>;
@group(0) @binding(1) var<storage,read> boxes:array<Box>;
@group(0) @binding(2) var<storage,read> poses:array<Instance>;
@group(0) @binding(3) var<storage,read_write> output:Result;
@group(0) @binding(4) var<uniform> material:vec4<f32>;
fn in_view(transform:mat4x4<f32>,center:vec3<f32>,radius:vec3<f32>)->bool{
    let v=transform*vec4(center,1.);
    let r=transpose(transform);
    return v.w+v.x>=-dot(abs((r[3]+r[0]).xyz),radius)
        && v.w-v.x>=-dot(abs((r[3]-r[0]).xyz),radius)
        && v.w+v.y>=-dot(abs((r[3]+r[1]).xyz),radius)
        && v.w-v.y>=-dot(abs((r[3]-r[1]).xyz),radius)
        && v.w-v.z>=-dot(abs((r[3]-r[2]).xyz),radius)
        && v.z>=-dot(abs(r[2].xyz),radius);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) item:vec3<u32>){
    let slot=item.y;
    if item.x>=arrayLength(&boxes) {return;}
    let t=poses[arrayLength(&poses)-2u+slot];
    if t.pose.w<=0. {return;}
    let count=arrayLength(&source);
    let box=boxes[item.x];
    let cs=t.axis.xy;
    let s=t.pose.w;
    let mid=box.mid.xyz;
    let center=t.pose.xyz+s*vec3(dot(mid.xz,cs),mid.y,dot(mid.zx,cs*vec2(1.,-1.)));
    let size=box.extent.xyz;
    let r=vec3(dot(size.xz,abs(cs)),size.y,dot(size.zx,abs(cs)));
    // Bound exactly the wind envelope in draw.wgsl, including flutter.
    let h=material.x;
    let k=clamp((mid.y+size.y)/h,0.,1.2);
    let bend=0.038*1.28*k*k;
    let wind=k*h*abs(frame.sun_wind.w)*vec3(bend+0.004,0.004,bend*0.36);
    if !in_view(frame.clip,center,s*(r+wind)+vec3(0.0005)) {return;}
    let first=item.x*192u;
    let n=min(count-first,192u);
    let base=atomicAdd(&output.draws[slot].indices,n);
    if base==0u {atomicStore(&output.draws[slot].instances,1u);}
    let dst=slot*count+base;
    for(var j=0u;j<n;j++){
        output.indices[dst+j]=source[first+j];
    }
}
