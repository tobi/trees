// Shared vertex and material logic for animated mesh, atlas and shadow passes.
struct Model {
    height:f32, wood_vertices:u32, span:f32, mid:f32,
    wood_roughness:f32, leaf_roughness:f32, transmission:f32, unlit:u32,
}
@group(0) @binding(0) var<uniform> model:Model;
@group(0) @binding(1) var bark:texture_2d<f32>;
@group(0) @binding(2) var blade:texture_2d<f32>;
@group(0) @binding(3) var surface_sampler:sampler;
@group(2) @binding(0) var shade:texture_depth_2d;
@group(2) @binding(1) var shadow_sampler:sampler_comparison;

struct Mesh {
    @location(0) pos:vec3<f32>,
    @location(1) color:vec4<f32>,
    @location(2) normal:vec4<f32>,
    @location(3) uv:vec2<f32>,
    @builtin(vertex_index) index:u32,
}
struct Tree {
    @location(4) pose:vec4<f32>,
    @location(5) axis:vec4<f32>,
}
struct Fragment {
    @builtin(position) clip:vec4<f32>,
    @location(0) color:vec3<f32>,
    @location(1) normal:vec3<f32>,
    @location(2) uv:vec2<f32>,
    @location(3) world:vec3<f32>,
    @location(4) @interpolate(flat) leaf:u32,
    @location(5) @interpolate(flat) fade:f32,
    @location(6) finish:vec2<f32>,
}
fn turn(v:vec3<f32>, axis:vec2<f32>)->vec3<f32>{
    return vec3(v.x*axis.x+v.z*axis.y,v.y,v.z*axis.x-v.x*axis.y);
}
fn sway(m:Mesh,t:Tree)->vec3<f32>{
    let h=max(0.005,model.height);
    let k=clamp(m.pos.y/h,0.,1.2);
    let phase=frame.eye_time.w*1.45+dot(t.pose.xz,vec2(0.16,0.10));
    let bend=0.038*k*k*(t.axis.w+0.28*sin(2.41*phase+2.3*m.pos.z/h));
    var flutter=0.;
    if m.index>=model.wood_vertices {
        flutter=0.004*m.uv.y*sin(8.3*phase + dot(m.pos,vec3(41.,23.,63.))/h);
    }
    return (t.pose.xyz + t.pose.w*(turn(m.pos,t.axis.xy)
        + vec3(bend+flutter,flutter,bend*0.36)*k*h*frame.sun_wind.w));
}
fn attributes(m:Mesh,t:Tree,wp:vec3<f32>,clip:vec4<f32>)->Fragment{
    let normal=turn(m.normal.xyz,t.axis.xy);
    return Fragment(clip,m.color.rgb,normal,m.uv,wp,u32(m.index>=model.wood_vertices),t.axis.z,vec2(m.color.a,m.normal.w));
}
@vertex fn geometry(m:Mesh,t:Tree)->Fragment{
    let w=sway(m,t);
    return attributes(m,t,w,frame.clip*vec4(w,1.));
}
struct ShadowFragment {
    @builtin(position) clip:vec4<f32>,
    @location(0) uv:vec2<f32>,
    @location(1) @interpolate(flat) leaf:u32,
}
@vertex fn caster(m:Mesh,t:Tree)->ShadowFragment{
    var w=t.pose.xyz + t.pose.w*turn(m.pos,t.axis.xy);
    if frame.options.x<0.5 { w=sway(m,t); }
    w+=vec3(frame.options.z,0.,frame.options.w);
    return ShadowFragment(frame.light*vec4(w,1.),m.uv,u32(m.index>=model.wood_vertices));
}
fn tile(i:u32)->vec2<f32>{return vec2(f32(i%4u),f32(i/4u));}
@vertex fn bake(m:Mesh,@builtin(instance_index) i:u32)->Fragment{
    let a = f32(i)*0.392699082;
    let cs=vec2(cos(a),-sin(a));
    let q=turn(m.pos-vec3(0.,model.mid,0.),cs)/model.span;
    let uv=(tile(i)+vec2(q.x+0.5,0.5-q.y))/vec2(4.,4.);
    let clip=vec4(uv*vec2(2.,-2.)+vec2(-1.,1.),0.5+q.z*0.95,1.);
    return Fragment(clip,m.color.rgb,m.normal.xyz,m.uv,m.pos,u32(m.index>=model.wood_vertices),1.,vec2(m.color.a,m.normal.w));
}
fn surface(f:Fragment)->vec3<f32>{
    let gradx=dpdx(f.uv);
    let grady=dpdy(f.uv);
    coverage(f);
    var sample:vec4<f32>;
    if f.leaf!=0u {
        sample=textureSampleGrad(blade,surface_sampler,clamp(f.uv,vec2(0.002),vec2(0.998)),gradx,grady);
        if sample.a<0.43 {discard;}
    } else {
        sample=textureSampleGrad(bark,surface_sampler,f.uv,gradx,grady);
    }
    return f.color*sample.rgb;
}
fn lighting(n:vec3<f32>,sun:vec3<f32>,leaf:u32,lit:f32)->vec3<f32>{
    let nl=dot(n,sun);
    let diffuse=select(max(nl,0.),max(nl,-0.53*nl*model.transmission),leaf!=0u);
    let sky=0.41+0.15*n.y;
    return vec3(0.91,0.98,1.06)*sky+vec3(1.05,1.,0.87)*(lit*(0.17+1.25*diffuse));
}
fn visibility(p:vec3<f32>)->f32{
    let pos=frame.light*vec4(p,1.);
    let uv=pos.xy*vec2(0.5,-0.5)+0.5;
    let inside=smoothstep(0.,0.035,min(min(uv.x,uv.y),min(1.-uv.x,1.-uv.y)));
    if inside==0. {return 1.;}
    let depth=textureSampleCompareLevel(shade,shadow_sampler,uv,pos.z+0.00065);
    return mix(1.,depth,inside);
}
fn coverage(f:Fragment){
    if f.fade<1. {
        let noise=fract(52.982*fract(dot(f.clip.xy,vec2(0.06711056,0.00583715))));
        if select(noise>=f.fade,noise<(-f.fade),f.fade<0.){discard;}
    }
}
fn fog(col:vec3<f32>,p:vec3<f32>)->vec4<f32>{
    let mist=clamp((length(p-frame.eye_time.xyz)-68.)/146.,0.,1.)*min(abs(frame.ground.w),1.);
    return vec4(mix(col,vec3(0.434,0.621,0.787),mist),1.);
}
fn shade_surface(f:Fragment,col:vec3<f32>)->vec4<f32>{
    if model.unlit!=0u {return fog(col,f.world);}
    let sun=frame.sun_wind.xyz;
    let n=normalize(f.normal);
    let lit=visibility(f.world+0.018*n);
    let default_rough=select(model.wood_roughness,model.leaf_roughness,f.leaf!=0u);
    let rough=select(f.finish.x*(255./254.),default_rough,f.finish.x>0.998);
    let metal=f.finish.y;
    let half_dir=normalize(sun+normalize(frame.eye_time.xyz-f.world));
    let glint=pow(max(dot(n,half_dir),0.),mix(96.,6.,rough))*lit*(1.-rough)*mix(0.12,1.2,metal);
    return fog(col*lighting(n,sun,f.leaf,lit)*(1.-0.48*metal)+mix(vec3(1.),col,metal)*glint,f.world);
}
@fragment fn foliage(f:Fragment)->@location(0) vec4<f32>{
    return shade_surface(f,surface(f));
}
// The common path uses separate draw ranges. Specialize away the unused
// texture, leaf discard and material branches in each fragment pipeline.
@fragment fn bark_only(f:Fragment)->@location(0) vec4<f32>{
    let texel=textureSample(bark,surface_sampler,f.uv);
    coverage(f);
    var g=f;
    g.leaf=0u;
    return shade_surface(g,texel.rgb*f.color);
}
@fragment fn leaf_only(f:Fragment)->@location(0) vec4<f32>{
    let dx=dpdx(f.uv);
    let dy=dpdy(f.uv);
    coverage(f);
    let texel=textureSampleGrad(blade,surface_sampler,clamp(f.uv,vec2(0.002),vec2(0.998)),dx,dy);
    if texel.a<0.43 {discard;}
    var g=f;
    g.leaf=1u;
    return shade_surface(g,texel.rgb*f.color);
}
@fragment fn shadow(f:ShadowFragment){
    let gx=dpdx(f.uv);
    let gy=dpdy(f.uv);
    if f.leaf!=0u && textureSampleGrad(blade,surface_sampler,f.uv,gx,gy).a<0.43 {discard;}
}
@fragment fn paint(f:Fragment)->@location(0) vec4<f32>{
    let col=surface(f);
    if model.unlit!=0u {return vec4(col,1.);}
    return vec4(col*lighting(normalize(f.normal),normalize(vec3(-0.5,1.,0.35)),f.leaf,0.85),1.);
}
@vertex fn billboard(t:Tree,@builtin(vertex_index) vertex:u32)->Fragment{
    let band=vertex/4u;
    let cell=array<vec2<f32>,4>(vec2(0.,0.),vec2(1.,0.),vec2(1.,1.),vec2(0.,1.))[vertex%4u];
    let delta=frame.eye_time.xyz-t.pose.xyz;
    let front=normalize(vec3(delta.x,0.,delta.z));
    let right=vec3(front.z,0.,-front.x);
    let local=turn(front,t.axis.xy*vec2(1.,-1.));
    let view=u32(round(atan2(local.x,local.z)*2.54647909)+16.)%16u;
    let range=textureLoad(bark,vec2<i32>(i32(view),i32(band)),0).rg;
    let corner=vec2(mix(range.x,range.y,cell.x),(f32(band)+cell.y)/16.);
    var p=t.pose.xyz+t.pose.w*(right*((corner.x-0.5)*model.span)
        +vec3(0.,model.mid+(0.5-corner.y)*model.span,0.));
    let phase=frame.eye_time.w*1.45+dot(t.pose.xz,vec2(0.16,0.10));
    let tilt=0.038*frame.sun_wind.w*(t.axis.w+0.28*sin(2.41*phase));
    p+=vec3(1.,0.,0.36)*tilt*(p.y-t.pose.y);
    let uv=(tile(view)+mix(vec2(0.004),vec2(0.996),corner))/vec2(4.,4.);
    return Fragment(frame.clip*vec4(p,1.),vec3(1.),front,uv,p,1u,t.axis.z,vec2(1.,0.));
}
@fragment fn distant(f:Fragment)->@location(0) vec4<f32>{
    coverage(f);
    let rgba=textureSampleLevel(blade,surface_sampler,f.uv,0.);
    if rgba.a<0.35 {discard;}
    return fog(rgba.rgb,f.world);
}
struct Ground {@builtin(position) clip:vec4<f32>, @location(0) world:vec3<f32>}
@vertex fn floor_vertex(@builtin(vertex_index) vertex:u32)->Ground{
    let corner=array<vec2<f32>,4>(vec2(-1.,-1.),vec2(1.,-1.),vec2(-1.,1.),vec2(1.,1.))[vertex];
    let xz=frame.ground.xy+frame.ground.z*corner*1.6;
    let y=select(0.003,0.016,frame.ground.w>0.5);
    let p=vec3(xz.x,y,xz.y);
    return Ground(frame.clip*vec4(p,1.),p);
}
@fragment fn receiver(f:Ground)->@location(0) vec4<f32>{
    return vec4(0.025,0.037,0.05,(1.-visibility(f.world))*0.51);
}

// The vehicle and the circuit share a world-space centre and radius.
// A derivative filter preserves the coverage of the 15 cm painted lines
// as they narrow to fractions of a pixel in the distance.
@vertex fn circuit_vertex(@builtin(vertex_index) vertex:u32)->Ground{
    let side=vec2(f32(vertex&1u), f32(vertex>>1u))*2.-vec2(1.);
    let xz=frame.eye_time.xz+side*260.;
    let p=vec3(xz.x,0.,xz.y);
    return Ground(frame.clip*vec4(p,1.),p);
}
@fragment fn road(f:Ground)->@location(0) vec4<f32>{
    let d=abs(length(f.world.xz)-abs(frame.ground.w));
    let footprint=max(fwidth(d),0.00001);
    let edge=saturate((d-5.5)/footprint+0.5);
    let paint=saturate((d-5.025)/footprint+0.5)-saturate((d-5.175)/footprint+0.5);
    let asphalt=vec3(0.091,0.095,0.105);
    let grass=vec3(0.168,0.319,0.1);
    let base=mix(mix(asphalt,grass,edge),vec3(1.),paint);
    var lit=1.;
    if frame.ground.w>0. {lit=visibility(f.world+vec3(0.,0.016,0.));}
    return fog(mix(base,vec3(0.025,0.037,0.05),(1.-lit)*0.51),f.world);
}
