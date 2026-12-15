// Layout matches treegen_core::plan::Recorder. Each angular lane sweeps
// a limb. Explicit blades use four lanes and seeded blades one. Exclusive
// prefix sums assign disjoint vertex and index ranges without atomics.
struct Vertex {
    x: f32, y: f32, z: f32,
    color: u32,
    normal: u32,
    uv: u32,
}

@group(0) @binding(0) var<storage, read> data: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> vertices: array<Vertex>;
@group(0) @binding(2) var<storage, read_write> indices: array<u32>;

const UP = vec3<f32>(0., 1., 0.);

fn unit(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let square = dot(v, v);
    return select(fallback, v * inverseSqrt(max(square, 1e-30)), square > 1e-30);
}

fn emit(k: u32, pos: vec3<f32>, norm: vec3<f32>, colour: vec3<f32>, uv: vec2<f32>) {
    // The final word carries habit, effective height and fall rotation.
    let fx = data[arrayLength(&data) - 1u];
    var p = pos;
    var n = norm;
    var c = saturate(colour);
    if (fx.x == 3.) {
        let rotation = mat2x2<f32>(fx.zw, vec2<f32>(-fx.w, fx.z));
        let xy = rotation * p.xy;
        p = vec3<f32>(xy.x, max(xy.y, 0.001 * fx.y), p.z);
        n = vec3<f32>(rotation * n.xy, n.z);
    } else if (fx.x != 0.) {
        let blade = data[0].w == 2. || k >= u32(data[1].x);
        let frost = fx.x == 1.;
        if (frost || !blade) {
            let q = p / fx.y;
            let grain = sin(67.*q.x + 19.*q.z + sin(47.*q.y)) * cos(36.*q.z + 8.*q.y)
                        + 0.38 * sin(145.*q.z + 39.*q.x);
            let mask = saturate(select(0.68 - q.y*1.23 + 0.57*n.y + 0.72*grain + 0.24*n.z,
                (n.y + select(-0.24, 0.09, blade) + 0.26*grain) * 2.6, frost));
            if (q.y > 0.002) {
                let thickness = mask * select(0.0018, 0.0031, frost) * fx.y;
                p += thickness * vec3<f32>(n.x, max(n.y, 0.), n.z);
            }
            let light = saturate(0.84 + grain*0.13 + 0.22*q.y);
            let tint = select(vec3<f32>(0.22, light*0.48, 0.09),
                vec3<f32>(1., 1., 1.07) * light * select(1.31, 0.94, blade), frost);
            c = mix(c, tint, mask);
        }
    }
    vertices[k] = Vertex(p.x, p.y, p.z, pack4x8unorm(vec4<f32>(c, 1.)),
        pack4x8snorm(vec4<f32>(n, 0.)), pack2x16float(uv));
}

fn tri(i: u32, a: u32, b: u32, c: u32) {
    indices[i] = a;
    indices[i + 1u] = b;
    indices[i + 2u] = c;
}

fn quad(i: u32, a: u32, b: u32, c: u32, d: u32) {
    tri(i, a, b, c);
    tri(i + 3u, a, c, d);
}

// Match glam's any_orthonormal_vector, including the sign of negative zero.
fn radial_axis(t:vec3<f32>) -> vec3<f32> {
    let side = select(1., -1., (bitcast<u32>(t.z) & 0x80000000u) != 0u);
    let a = -1. / (side + t.z);
    return vec3<f32>(t.x*t.y*a, side+t.y*t.y*a, -t.y);
}

// One invocation emits a single angular column, including its UV seam
// duplicate if j == sides. Adjacent lanes read the same path and write
// consecutive vertices. All limb frames are transient register values.
fn sweep(id:u32, lane:u32, tasks:u32) {
    let first = u32(data[2].z);
    let task = vec4<u32>(data[first + id]);
    let off = first + tasks + task.w;
    let limb = data[off];
    let stride = u32(limb.y);
    let j = (id - u32(limb.x)) * 4u + lane;
    if (j >= stride) {return;}
    let sides = stride - 1u;
    let rings = u32(limb.z);
    let init = data[off + 1u];
    var tangent = init.xyz;
    var axis = radial_axis(tangent);
    var height = 0.;
    var point = data[off + 2u];
    var prev = point;
    for (var i=0u; i<rings; i++) {
        let next = data[off + 2u + min(i+1u,rings-1u)];
        let delta = next.xyz - prev.xyz;
        let dir = unit(delta,tangent);
        let den = 1. + dot(tangent,dir);
        if (den > 1e-5) {
            axis -= (dir + tangent) * (dot(axis,dir) / den);
        }
        let other = unit(cross(dir,axis),radial_axis(dir));
        axis = cross(other,dir);
        tangent = dir;
        height += distance(point.xyz,prev.xyz) / init.w;
        let radius = limb.w * point.w;
        let slope = limb.w * (prev.w-next.w) / max(length(delta),1e-6);
        let local = i * stride + j;
        let sample_at = u32(data[2].w) + task.z + local * 2u;
        let shape = data[sample_at];
        let tint = data[sample_at+1u];
        let outward = axis * shape.x + other * shape.y;
        let around = other * shape.x - axis * shape.y;
        let n = outward - around * shape.w + dir * (slope*shape.z);
        let k = task.x + local;
        emit(k,point.xyz + outward * radius * shape.z,unit(n,UP),
             tint.xyz,vec2<f32>(tint.w,height));
        if (i>0u && j>0u) {
            let before = k - stride;
            quad(task.y + 6u * ((i-1u)*sides+j-1u),before-1u,before,k,k-1u);
        }
        prev = point;
        point = next;
    }
    if (j>0u && j<sides-1u) {
        let tip = task.x + (rings-1u)*stride;
        let end = tip + sides;
        tri(task.y + (rings-1u)*sides*6u + (j-1u)*3u,tip,end-j-1u,end-j);
    }
}

// Shrub LOD 2 uses a single quad. Flower petals at all LODs use a triangle.
fn small_leaf(lane: u32, v: u32, i: u32, base: vec3<f32>, tip: vec4<f32>,
              width: vec3<f32>, tint: vec4<f32>) {
    if (tint.w == 2.) {
        switch lane {
            case 0u: {
                emit(v, base, UP, tint.xyz * 0.69, vec2<f32>(0.5, 0.48));
                tri(i, v, v + 1u, v + 2u);
            }
            case 1u: { emit(v + 1u, tip.xyz + width, UP, tint.xyz * 1.31, vec2<f32>(0.53, 0.55)); }
            case 2u: { emit(v + 2u, tip.xyz - width, UP, tint.xyz, vec2<f32>(0.47, 0.55)); }
            default: {}
        }
        return;
    }
    let n = unit(cross(width, tip.xyz - base), UP);
    if (lane == 0u) { quad(i, v, v + 1u, v + 2u, v + 3u); }
    if (data[1].z != 0.) {
        let right = lane == 1u || lane == 2u;
        let top = lane >= 2u;
        let p = select(base, tip.xyz, top) + select(-width, width, right);
        let uv = vec2<f32>(select(0., 1., right), select(0., 1., top));
        emit(v + lane, p, n, tint.xyz * select(0.55, 1.16, top), uv);
    } else {
        let mid = vec3<f32>(mix(base.x, tip.x, 0.49), tip.w, mix(base.z, tip.z, 0.49));
        switch lane {
            case 0u: { emit(v, base, n, tint.xyz * 0.45, vec2<f32>(0.5, 0.)); }
            case 1u: { emit(v + 1u, mid + width, n, tint.xyz * 0.96, vec2<f32>(1., 0.5)); }
            case 2u: { emit(v + 2u, tip.xyz, n, tint.xyz * 1.32, vec2<f32>(0.5, 1.)); }
            default: { emit(v + 3u, mid - width, n, tint.xyz * 0.82, vec2<f32>(0., 0.5)); }
        }
    }
}

// Mulberry32 changes state only by addition. Compute a leaf's six random
// draws by jumping directly to its offset in the original CPU stream.
fn variate(state:u32, draw:u32) -> f32 {
    var t = state + 0x6d2b79f5u * draw;
    t = (t ^ (t >> 15u)) * (t | 1u);
    t ^= t + ((t ^ (t >> 7u)) * (t | 61u));
    return f32(t ^ (t >> 14u)) * (1. / 4294967296.);
}

struct Blade {
    start:vec4<f32>, delta:vec4<f32>, side:vec4<f32>, tint:vec4<f32>
}

fn leaf_pose(id:u32, rows:u32, seeded:bool, textured:bool) -> Blade {
    let palette = 3u + rows * 2u;
    if !seeded {
        let off = palette + id * 4u;
        return Blade(data[off], data[off+1u], data[off+2u], data[off+3u]);
    }
    let summer = data[palette];
    let tips = data[palette+1u];
    let orange = data[palette+2u];
    let selectors = palette + 3u;
    let first = selectors + (u32(data[0].y) + 15u)/16u;
    var off = first + u32(data[selectors + id/16u][(id/4u)%4u]);
    // Each offset points to the shoot containing this quartet's first
    // leaf. A quartet of four single-leaf shoots crosses three boundaries.
    for(var jump=0u; jump<3u; jump++) {
        let range=data[off].xy;
        if id<u32(range.x+range.y) {break;}
        off+=6u+u32(data[off+3u].z);
    }
    let info=data[off];
    let axis=data[off+1u];
    let light=data[off+2u];
    let seed=data[off+3u];
    let tone=data[off+4u];
    let i=id-u32(info.x);
    let state=(u32(seed.x) | (u32(seed.y)<<16u)) + 0x6d2b79f5u*(i*6u);
    let bud=(f32(i)+variate(state,1u))/info.y;
    let t=0.16+0.84*(1.-(1.-bud)*(1.-0.27*bud));
    let k=clamp(t,0.,1.)*seed.z;
    let j=min(u32(k),u32(seed.z)-1u);
    let base=mix(data[off+5u+j].xyz,data[off+6u+j].xyz,k-f32(j));
    let angle=info.z+f32(i)*2.3999631;
    let d=vec3(cos(angle),0.,sin(angle)) + axis.xyz*(0.26+0.33*t)
        + UP*((2.*variate(state,2u)-1.)*0.79+0.23-orange.w);
    let len=info.w*(1.+(2.*variate(state,3u)-1.)*0.29)*(1.08-0.17*t*t)*seed.w;
    let age=variate(state,4u);
    let variation=2.*variate(state,5u)-1.;
    let youth=saturate((age*age*0.60+t*t*0.25)*tone.y*tone.x);
    let autumn=summer.w+tone.z*(age+light.w-1.);
    let c=mix(mix(summer.xyz,tips.xyz,youth),orange.xyz,autumn)
        * light.xyz*(0.81+0.24*t+tips.w*variation*0.35);
    let delta=unit(d,UP)*len;
    let dir=unit(delta,UP);
    let side=unit(cross(dir,UP),vec3(1.,0.,0.));
    let half_angle=(2.*variate(state,6u)-1.)*0.375;
    let q=sin(half_angle)*dir;
    let w=cos(half_angle);
    let rolled=side*(w*w-dot(q,q))+q*(dot(side,q)*2.)+cross(q,side)*(2.*w);
    return Blade(vec4(base,len*axis.w), vec4(delta,len*0.61*select(1.,0.66,textured)),
                vec4(rolled,0.),vec4(max(c,vec3(0.)),0.));
}

fn leaf(id: u32, lane: u32, seeded:bool) {
    let rows = u32(data[0].z);
    let fan = data[0].w != 0.;
    let textured=(u32(data[1].z)&1u)!=0u;
    let pose=leaf_pose(id,rows,seeded,textured);
    let start=pose.start;
    let delta=pose.delta;
    let side=pose.side;
    let tint=pose.tint;
    // Petals can occur between ordinary leaves, so retain their original
    // order using the number of preceding petals in this record.
    let petals = u32(side.w);
    let v = u32(data[1].x) + (id - petals) * select(rows * 3u, 4u, fan) + petals * 3u;
    let i = u32(data[1].y) + (id - petals) * select((rows - 1u) * 12u, 6u, fan) + petals * 3u;
    if (tint.w != 0.) {
        small_leaf(lane, v, i, start.xyz, delta, side.xyz, tint);
        return;
    }
    let dir = unit(delta.xyz, UP);
    let normal = unit(cross(side.xyz, dir), UP);
    let len = max(length(delta.xyz), 1e-5);
    let hand = side.y * 0.9 + dir.x * 0.27;
    let roll = select(0., data[2].y + 0.39 * hand, textured);
    let arc = select(0., len * (data[2].x + 0.075 * hand), textured);
    for (var row = lane; row < rows; row += select(4u, 1u, seeded)) {
        let margin = data[3u + row * 2u];
        let vein = data[4u + row * 2u];
        let t = margin.w;
        let w = start.w * vein.w;
        let mid = start.xyz + delta.xyz * t + UP * (delta.w * t * (1. - t))
                    - normal * (arc * t * t * t);
        let tangent = unit(delta.xyz + UP * (delta.w * (1. - 2. * t))
                           - normal * (3. * arc * t * t), dir);
        let up = unit(cross(side.xyz + normal * (roll * t), tangent), normal);
        let across = cross(tangent, up);
        let cup = data[1].w * (1.4 - t) + 0.055;
        let depth = up * (w * cup);
        let grad = across * (1.45 * cup) - tangent * (roll * w / len);
        let edge = tint.xyz * margin.xyz;
        let k = v + row * 3u;
        emit(k, mid - across * w - depth, unit(up - grad, up), edge, vec2<f32>(0., t));
        emit(k + 1u, mid, up, tint.xyz * vein.xyz, vec2<f32>(0.5, t));
        emit(k + 2u, mid + across * w - depth, unit(up + grad, up), edge, vec2<f32>(1., t));
        if (row > 0u) {
            let at = i + (row - 1u) * 12u;
            quad(at, k - 3u, k - 2u, k + 1u, k);
            quad(at + 6u, k - 2u, k - 1u, k + 2u, k + 1u);
        }
    }
}

fn grass(id: u32, lane: u32) {
    let rows = u32(data[0].z);
    let count = u32(data[1].z);
    let up = data[2].xyz;
    let bend = data[2].w;
    let off = 3u + id * 4u;
    let root = data[off];
    let shape = data[off + 1u];
    let tint = data[off + 2u];
    let tip = data[off + 3u];
    let stride = 2u * rows + 1u;
    let size = (2u * rows - 1u) * 3u;
    if (id >= count) {
        // One triangular stalk and two crossed, tapered plumes.
        let v = count * stride + (id - count) * 11u;
        let i = count * size + (id - count) * 15u;
        let top = root.xyz + shape.xyz;
        let dir = tint.xyz;
        let side = cross(dir, UP);
        if (lane == 0u) {
            emit(v, root.xyz - side * root.w, dir, data[1].xyw, vec2<f32>(0., 0.));
            emit(v + 1u, root.xyz + side * root.w, dir, data[1].xyw, vec2<f32>(1., 0.));
            emit(v + 2u, top, dir, tip.xyz, vec2<f32>(0.5, 0.8));
            tri(i, v, v + 1u, v + 2u);
        } else if (lane <= 2u) {
            let plane = select(dir, side, lane == 2u);
            let axis = shape.xyz * 0.21 + dir * (0.06 * tint.w * bend);
            let mid = top + axis * 0.46;
            let wing = plane * tint.w * 0.022;
            let n = unit(cross(plane, axis), UP);
            let k = v + 3u + (lane - 1u) * 4u;
            emit(k, top, n, tip.xyz * 0.7, vec2<f32>(0.5, 0.8));
            emit(k + 1u, mid + wing, n, tip.xyz, vec2<f32>(1., 0.9));
            emit(k + 2u, top + axis, n, tip.xyz * 1.23, vec2<f32>(0.5, 1.));
            emit(k + 3u, mid - wing, n, tip.xyz, vec2<f32>(0., 0.9));
            quad(i + 3u + (lane - 1u) * 6u, k, k + 1u, k + 2u, k + 3u);
        }
        return;
    }
    let dir = vec3<f32>(shape.x, 0., shape.y);
    let side = cross(dir, UP);
    let extent = dir * tip.w;
    for (var j = lane; j <= rows; j += 4u) {
        let t = f32(j) / f32(rows);
        let center = root.xyz + up * (shape.z * t - shape.w * t * t)
                     + extent * (t * (1. - bend) + bend * t * t);
        let tangent = up * (shape.z - 2. * shape.w * t) + extent * (1. - bend + 2. * bend * t);
        let across = unit(side + dir * (tint.w * t), side);
        let n = unit(cross(across, tangent), UP);
        let c = mix(tint.xyz, tip.xyz, t * t) * (0.34 + 0.82 * t);
        let k = id * stride + 2u * j;
        if (j == rows) {
            emit(k, center, n, c, vec2<f32>(0.5, 1.));
            tri(id * size + (j - 1u) * 6u, k - 2u, k - 1u, k);
        } else {
            let edge = across * root.w * (1. - 0.76 * t * t);
            emit(k, center - edge, unit(n - across * 0.28, UP), c * 0.91, vec2<f32>(0., t));
            emit(k + 1u, center + edge, unit(n + across * 0.28, UP), c, vec2<f32>(1., t));
            if (j > 0u) {
                quad(id * size + (j - 1u) * 6u, k - 2u, k - 1u, k + 1u, k);
            }
        }
    }
}

@compute @workgroup_size(128)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = gid.x / 4u;
    let lane = gid.x % 4u;
    let tasks = u32(data[0].x);
    if (id < tasks) {
        sweep(id, lane, tasks);
    } else if (data[0].w == 2.) {
        if (id < u32(data[0].y)) { grass(id, lane); }
    } else {
        let seeded=data[1].z>=2.;
        let blade=select(id-tasks, gid.x-4u*tasks, seeded);
        if (blade < u32(data[0].y)) {leaf(blade,select(lane,0u,seeded),seeded);}
    }
}
