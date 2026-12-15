// Once per atlas. A 16 x 16 texture holds one horizontal interval for
// each of sixteen camera angles and sixteen bands over the tree height.
@group(0) @binding(0) var atlas:texture_2d<f32>;
@group(0) @binding(1) var intervals:texture_storage_2d<rgba8unorm,write>;
var<workgroup> first:atomic<u32>;
var<workgroup> last:atomic<u32>;

@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) id:vec3<u32>, @builtin(local_invocation_index) lane:u32) {
    let size=textureDimensions(atlas).x/4u;
    let origin=vec2(id.x%4u,id.x/4u)*size;
    if lane==0u {
        atomicStore(&first,size);
        atomicStore(&last,0u);
    }
    workgroupBarrier();
    // Cover adjacent rows for bilinear filtering and the 0.004 UV inset.
    let pad=4u;
    let y0=max(id.y*size/16u,pad)-pad;
    let y1=min((id.y+1u)*size/16u+pad,size);
    for (var x=lane;x<size;x+=64u) {
        for (var y=y0;y<y1;y++) {
            if textureLoad(atlas,vec2<i32>(origin+vec2(x,y)),0).a>0. {
                atomicMin(&first,x);
                atomicMax(&last,x+1u);
                break;
            }
        }
    }
    workgroupBarrier();
    if lane==0u {
        let left=atomicLoad(&first);
        let right=atomicLoad(&last);
        var span=vec2(0.);
        if left<right {
            // Round away from the canopy before RG8 quantization.
            let lo=f32(max(left,pad)-pad)/f32(size);
            let hi=f32(min(right+pad,size))/f32(size);
            span=vec2(floor(lo*255.),ceil(hi*255.))/255.;
        }
        textureStore(intervals,vec2<i32>(id.xy),vec4(span,0.,1.));
    }
}
