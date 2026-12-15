// Nine alpha histograms, followed by the 256² RGBA8 tile and its mips.
// The output is already sRGB-encoded. A GPU copy makes the finished tile
// available to the material without mapping or reading it back on the CPU.
struct Tile {
    bins: array<atomic<u32>, 2304>,
    pixels: array<u32>,
}

@group(0) @binding(0) var<storage, read> paths: array<u32>;
@group(0) @binding(1) var<storage, read_write> tile: Tile;
@group(0) @binding(2) var<uniform> level: vec4u;

const MASK = 110u; // ceil(0.43 * 255)
const SIZE = 256u;

fn parameter(k: u32) -> f32 {
    return bitcast<f32>(paths[k]);
}

fn rgba(rgb: vec3u, alpha: u32) -> u32 {
    return rgb.x | (rgb.y << 8u) | (rgb.z << 16u) | (alpha << 24u);
}

fn channels(pixel: u32) -> vec4u {
    return (vec4u(pixel) >> vec4u(0u, 8u, 16u, 24u)) & vec4u(255u);
}

fn hash(key: u32) -> f32 {
    var n = (key ^ (key >> 16u)) * 0x7feb352du;
    n = (n ^ (n >> 15u)) * 0x846ca68bu;
    return f32((n ^ (n >> 16u)) >> 8u) / 8388608.0 - 1.0;
}

fn hermite(x: f32) -> f32 {
    let t = saturate(x);
    return t * t * (3.0 - 2.0 * t);
}

fn bicubic(p: vec2f, row0: vec2f, row1: vec2f) -> f32 {
    let f = fract(p);
    let k = f*f*(vec2f(3.0)-2.0*f);
    let a = row0.x * (1.0-k.x) + row0.y * k.x;
    let b = row1.x * (1.0-k.x) + row1.y * k.x;
    return a * (1.0-k.y) + b * k.y;
}

// Periodic coordinates, including the negative samples introduced by grain warp.
fn wrap_cell(p: i32, n: i32) -> u32 {
    return u32((p % n + n) % n);
}

fn lattice(i: u32, j: u32) -> f32 {
    return hash((i * 0x8da6b343u) ^ (j * 0xd8163841u) ^ 0x6d2b79f5u);
}

fn periodic(uv: vec2f, w: i32, h: i32) -> f32 {
    let p = uv * vec2f(f32(w), f32(h));
    let cell = vec2i(floor(p));
    let i = wrap_cell(cell.x, w);
    let j = wrap_cell(cell.y, h);
    let ii = (i+1u) % u32(w);
    let jj = (j+1u) % u32(h);
    return bicubic(p, vec2f(lattice(i,j),lattice(ii,j)), vec2f(lattice(i,jj),lattice(ii,jj)));
}

fn period(n: f32) -> i32 {
    return i32(clamp(floor(n * parameter(5u) + 0.5), 2.0, 80.0));
}

fn groove(t: f32, width: f32) -> f32 {
    return hermite(1.0 - abs(t - round(t)) / width);
}

// Same periodic lattice, groove patterns and sRGB transfer as bark.rs.
fn bark(uv: vec2f) -> u32 {
    let drift = periodic(uv, 5, 5);
    let grain = periodic(uv, 17, 14);
    let chip = periodic(uv, 43, 59);
    let grit = periodic(uv, 107, 127);
    let x = uv.x + 0.023*drift + 0.011*grain + 0.004*chip + 0.0015*grit;
    let y = uv.y + 0.008*grain + 0.003*chip + 0.001*grit;
    let q = vec2f(x,y);
    let fibre = periodic(q, 73, 13);
    let face = periodic(q, period(21.0), period(9.0));
    let across = x * f32(period(15.0));
    let along = y * f32(period(19.0));
    let crack = groove(across + 0.22*face, 0.19);
    let split = groove(across*2.0 + 0.5*grain, 0.16) * hermite(0.35+chip);
    let pores = groove(y*f32(period(48.0)), 0.27) * hermite(0.09 + 1.8*periodic(q,11,48));
    var pattern: f32;
    switch u32(parameter(1u)) {
        case 0u: { pattern = 0.76*crack + 0.41*split + 0.20*(0.5-fibre) - 0.16*face; }
        case 1u: { pattern = 0.40*crack + 0.34*split + 0.31*(0.64-fibre); }
        case 2u: {
            let offset = lattice(wrap_cell(i32(floor(across)),period(15.0)),17u);
            let fractures = groove(along + offset + 0.21*face, 0.20);
            pattern = 0.63*max(crack,fractures) + 0.25*split - 0.22*face;
        }
        case 3u: {
            let cuts = max(groove(across+along,0.22),groove(across-along,0.22));
            pattern = 0.58*cuts + 0.22*split - 0.11*face;
        }
        case 4u: { pattern = 0.84*pores + 0.38*groove(along,0.15)*hermite(chip+0.38); }
        case 5u: { pattern = 0.65*pores + 0.12*grain; }
        case 6u: { pattern = 0.63*groove(along,0.2) + 0.27*pores; }
        case 7u: { pattern = 0.37*hermite(5.0*(face+0.31*chip-0.14)) + 0.16*grain; }
        case 8u: { pattern = 0.13*drift + 0.13*face + 0.22*pores; }
        default: { pattern = 0.23*crack + 0.13*split - 0.19*fibre; }
    }
    let wear = (0.07 + 0.13*parameter(4u))*grit + 0.10*chip + 0.10*grain;
    let shade = 0.12 + wear + (0.45 + 0.55*parameter(3u))*pattern;
    let tint = 0.05*drift + 0.04*fibre;
    let amount = clamp(vec3f(shade)+vec3f(-tint,0.0,tint),vec3f(0.0),vec3f(0.93));
    let rgb = 255.0 * (vec3f(1.0) - parameter(2u)*amount);
    return rgba(vec3u(rgb+vec3f(0.5)),255u);
}

// Scan the boundary edges of this eight-row band. Each pixel maintains a 4x4
// bitset. Within a contour, crossings flip parity to the left of each edge.
// Union of contours handles the overlaps between needles, lobes and stems.
fn coverage(p: vec2u) -> u32 {
    let band = 8u + (p.y/8u)*2u;
    let end = paths[band+1u];
    var contour = 0u;
    var bits = 0u;
    var occupied = 0u;
    for (var i = paths[band]; i < end; i += 5u) {
        if paths[i] != contour {
            occupied |= bits;
            bits = 0u;
            contour = paths[i];
        }
        let x0 = parameter(i+1u);
        let y0 = parameter(i+2u);
        let slope = parameter(i+3u);
        let range = paths[i+4u];
        for (var sub = 0u; sub < 4u; sub += 1u) {
            let y = p.y * 4u + sub;
            if y >= (range & 65535u) && y < (range >> 16u) {
                let x = x0 + (f32(y)+0.5-y0)*slope;
                let count = u32(clamp(floor(x+0.5)-f32(p.x*4u), 0.0, 4.0));
                bits ^= ((1u << count)-1u) << (4u*sub);
            }
        }
    }
    return (countOneBits(occupied|bits)*255u+8u)/16u;
}

fn veins(p: vec2u) -> vec2f {
    let block = 8u + 32u*2u + (p.x/8u + 32u*(p.y/8u))*2u;
    let end = paths[block+1u];
    var relief = vec2f(0.0);
    for (var i = paths[block]; i < end; i += 1u) {
        let k = paths[i];
        let local = vec2f(p) + vec2f(0.5) - vec2f(parameter(k),parameter(k+1u));
        let d = vec2f(parameter(k+2u),parameter(k+3u));
        let t = saturate(dot(local,d) * parameter(k+4u));
        let radius = parameter(k+5u) + t*parameter(k+6u);
        let dist = length(local-d*t);
        let core = clamp(radius+0.48-dist,0.0,min(2.0*radius,1.0));
        let shade = max(0.0,1.0-dist/(2.3*radius+0.6));
        relief = max(relief,vec2f(core,shade)*parameter(k+7u));
    }
    return relief * parameter(1u);
}

fn mottle(p: vec2f) -> f32 {
    let k = u32(p.x)+373u*u32(p.y);
    return bicubic(p,vec2f(hash(k),hash(k+1u)),vec2f(hash(k+373u),hash(k+374u)));
}

fn foliage(p: vec2u, alpha: u32) -> u32 {
    let large = mottle(vec2f(p)/41.0);
    let grain = mottle(vec2f(p)/8.0);
    let speckle = hash(p.x + SIZE*p.y);
    let vein = veins(p);
    let lum = 225.0 + 13.0*large + 10.0*grain + 6.0*speckle + 84.0*vein.x - 42.0*vein.y;
    let warmth = 3.5*grain + 3.0*large + 3.0*vein.x;
    let rgb = vec3f(lum+warmth,lum,lum-warmth-13.0*vein.x);
    return rgba(vec3u(clamp(rgb,vec3f(0.0),vec3f(255.0))),alpha);
}

@compute @workgroup_size(8,8)
fn base(@builtin(global_invocation_id) id: vec3u) {
    let k = id.y*SIZE+id.x;
    if paths[0] == 1u {
        let a = coverage(id.xy);
        tile.pixels[k] = foliage(id.xy,a);
        // Stripe the level-zero count by column to reduce contention.
        if a >= MASK { atomicAdd(&tile.bins[id.x],1u); }
    } else if paths[0] == 0u {
        tile.pixels[k] = bark((vec2f(id.xy)+vec2f(0.5))/f32(SIZE));
    } else {
        tile.pixels[k] = 0xffffffffu;
    }
}

// Filter in approximate linear light with straight alpha. Do not scale
// coverage until the whole raw chain has been produced.
@compute @workgroup_size(8,8)
fn reduce(@builtin(global_invocation_id) id: vec3u) {
    let n = level.x;
    if id.x >= n || id.y >= n { return; }
    let stride = max(n*2u,64u);
    let k = level.z + 2u*(id.y*stride+id.x);
    let a = channels(tile.pixels[k]);
    let b = channels(tile.pixels[k+1u]);
    let c = channels(tile.pixels[k+stride]);
    let d = channels(tile.pixels[k+stride+1u]);
    let total = a.w+b.w+c.w+d.w;
    var w = vec4u(a.w,b.w,c.w,d.w);
    if total == 0u { w = vec4u(1u); }
    let sum = a.xyz*a.xyz*w.x + b.xyz*b.xyz*w.y + c.xyz*c.xyz*w.z + d.xyz*d.xyz*w.w;
    let rgb = vec3u(sqrt(vec3f(sum)/f32(select(total,4u,total==0u)))+vec3f(0.5));
    let alpha = (total+2u)/4u;
    tile.pixels[level.y + id.y*max(n,64u)+id.x] = rgba(rgb,alpha);
    if paths[0] == 1u && alpha != 0u {
        atomicAdd(&tile.bins[level.w*256u+alpha],1u);
    }
}

// One invocation per mip finds the nearest threshold for the target covered
// area. Bin zero is unused in each reduced level and holds the result.
@compute @workgroup_size(8)
fn thresholds(@builtin(global_invocation_id) id: vec3u) {
    let mip = id.x+1u;
    let side = SIZE >> mip;
    var area = 0u;
    for (var i = 0u; i < 256u; i += 1u) {
        area += atomicLoad(&tile.bins[i]);
    }
    let wanted = max(1u,(area*side*side + 32768u)/65536u);
    var total = 0u;
    var result = MASK;
    for (var i = 255u; i > 0u; i -= 1u) {
        let size = atomicLoad(&tile.bins[mip*256u+i]);
        total += size;
        if total >= wanted {
            let skip = total-wanted > wanted-(total-size) && total!=size;
            result = select(i,i+1u,skip);
            break;
        }
    }
    atomicStore(&tile.bins[mip*256u],result);
}

@compute @workgroup_size(8,8)
fn correct(@builtin(global_invocation_id) id: vec3u) {
    var offset = SIZE*SIZE;
    for (var mip = 1u; mip <= 8u; mip += 1u) {
        let n = SIZE >> mip;
        if id.x >= n || id.y >= n { break; }
        let stride = max(n,64u);
        let k = offset+stride*id.y+id.x;
        let texel = tile.pixels[k];
        let a = texel >> 24u;
        if a != 0u && a != 255u {
            let threshold = atomicLoad(&tile.bins[mip*256u]);
            var alpha = 0u;
            if a < threshold {
                alpha = u32(f32(a)*(f32(MASK)/f32(threshold)));
            } else {
                let factor = f32(255u-MASK)/f32(max(1u,255u-threshold));
                alpha = u32(f32(MASK) + f32(a-threshold)*factor + 0.5);
            }
            tile.pixels[k] = (texel & 0x00ffffffu) | (alpha << 24u);
        }
        offset += stride*n;
    }
}
