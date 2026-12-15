// graph_paint, graph_section and graph_blade are generated
// from treegen_nodes' typed registers. No recipe text is inserted as code.
struct PackedPoint {
    x:f32, y:f32, z:f32, col:u32, norm:u32, uv:u32,
}
struct Layer {wood:u32, total:u32, stride:u32, fields:u32}
@group(0) @binding(0) var<storage, read_write> points:array<PackedPoint>;
@group(0) @binding(1) var<storage, read_write> tallest:atomic<u32>;
@group(0) @binding(2) var<uniform> layer:Layer;
@group(0) @binding(3) var<storage, read> illumination:array<vec4<f32>>;

fn position_of(p:PackedPoint)->vec3<f32>{
    return vec3(p.x,p.y,p.z);
}
fn graph_span()->f32{
    return max(0.001,bitcast<f32>(atomicLoad(&tallest)));
}

// Reduce height before any deformation. Nonnegative float bits sort in
// unsigned order. Only one global atomic per workgroup.
var<workgroup> highest:atomic<u32>;
@compute @workgroup_size(128)
fn measure(@builtin(global_invocation_id) id:vec3<u32>, @builtin(local_invocation_index) lane:u32) {
    if id.x<layer.total {atomicMax(&highest,bitcast<u32>(max(points[id.x].y,0.)));}
    workgroupBarrier();
    if lane==0u {atomicMax(&tallest,atomicLoad(&highest));}
}

// Each invocation owns one complete blade, including the unmodified pivot.
@compute @workgroup_size(64)
fn scale_blades(@builtin(global_invocation_id) id:vec3<u32>) {
    let first=layer.wood+id.x*layer.stride;
    if first>=layer.total {return;}
    let base=position_of(points[first+1u]);
    let factor=clamp(graph_blade(saturate(base.y/graph_span())),0.1,4.);
    if factor==1. {return;}
    for(var i=first;i<first+layer.stride;i++){
        let p=base+factor*(position_of(points[i])-base);
        points[i].x=p.x;
        points[i].y=p.y;
        points[i].z=p.z;
    }
}

@compute @workgroup_size(128)
fn apply_graph(@builtin(global_invocation_id) id:vec3<u32>){
    let i=id.x;
    if i>=layer.total {return;}
    let point=points[i];
    let p=position_of(point);
    let n=unpack4x8snorm(point.norm).xyz;
    let blade=i>=layer.wood;
    let base=unpack4x8unorm(point.col).rgb;
    let tex=unpack2x16float(point.uv);
    let span=graph_span();
    var light=vec4(1.);
    if blade && layer.fields!=0u { light=illumination[i]; }
    let result=graph_paint(base,blade,saturate(p.y/span),length(p.xz)/span,tex,n,light);
    let eps=span*0.0002;
    let s=graph_section(p,span);
    let above=graph_section(p+vec3(0.,eps,0.),span);
    let r=mat2x2<f32>(s.zw,vec2(-s.w,s.z));
    let slope=(above.xy-s.xy)/eps;
    let xz=r*n.xz/dot(s.zw,s.zw);
    let normal=vec3(xz.x,n.y-dot(xz,slope),xz.y);
    let unit_normal=normal*inverseSqrt(max(1e-18,dot(normal,normal)));
    // The two spare channels hold surface finish. Reserve alpha 255 for
    // the recipe's default roughness. Fully blended graphs stay on PBR.
    let rough=select(saturate(result.rough)*(254./255.),1.,result.rough<0.);
    points[i]=PackedPoint(s.x,p.y,s.y,pack4x8unorm(vec4(result.rgb,rough)),
       pack4x8snorm(vec4(unit_normal,result.metal)),point.uv);
}
