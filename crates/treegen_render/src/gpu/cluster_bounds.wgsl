// Build local bounds after generation and any graph deformation. Each
// independent block contains 64 whole triangles, except the final tail.
struct Box { mid:vec4<f32>, extent:vec4<f32> }
@group(0) @binding(0) var<storage,read> mesh:array<f32>;
@group(0) @binding(1) var<storage,read> indices:array<u32>;
@group(0) @binding(2) var<storage,read_write> boxes:array<Box>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) item:vec3<u32>){
    let first=item.x*192u;
    let end=min(arrayLength(&indices),first+192u);
    if first>=end {return;}
    var lo=vec3(1e30);
    var hi=vec3(-1e30);
    for(var i=first;i<end;i++){
        let base=indices[i]*6u; // 24-byte packed vertex, position first
        let p=vec3(mesh[base],mesh[base+1u],mesh[base+2u]);
        lo=min(lo,p);
        hi=max(hi,p);
    }
    boxes[item.x]=Box(vec4((lo+hi)*0.5,0.),vec4((hi-lo)*0.5,0.));
}
