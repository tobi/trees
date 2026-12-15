// Model-space light integration. See treegen_nodes/src/light.rs.
// X varies fastest, then Z, then Y. The top bit of population marks corners
// needed for sunlight interpolation without another buffer of flags.
struct Vertex {
    x: f32, y: f32, z: f32, color: u32, normal: u32, uv: u32,
}
struct Cell {
    population: atomic<u32>,
    density: f32,
    light: f32,
}
struct Grid {
    neg_lo: array<atomic<u32>, 3>,
    hi: array<atomic<u32>, 3>,
    sum: atomic<u32>,
    pad: u32,
    origin: vec3<f32>,
    scale: f32,
    dim: vec3<u32>,
    count: u32,
    cells: array<Cell>,
}
struct Params {
    wood: u32, vertices: u32, stride: u32, channel: u32,
    direction: vec3<f32>, radius: f32,
    strength: f32, grouping: f32, is_sky: u32, weight: f32,
    dx: i32, dz: i32, distance: f32, pad: u32,
}
@group(0) @binding(0) var<storage, read> mesh: array<Vertex>;
@group(0) @binding(1) var<storage, read_write> g: Grid;
@group(0) @binding(2) var<storage, read_write> values: array<vec4<f32>>;
@group(0) @binding(3) var<uniform> cfg: Params;

const FLAG = 0x80000000u;
const MASK = 0x7fffffffu;
const LANES = 128u;
var<workgroup> low: array<vec3<f32>, 128>;
var<workgroup> high: array<vec3<f32>, 128>;
var<workgroup> partial: array<f32, 128>;

fn position(i: u32) -> vec3<f32> {
    return vec3<f32>(mesh[i].x, mesh[i].y, mesh[i].z);
}

// Monotone encoding for atomicMax over positive and negative coordinates.
// The initial zero bits of a new storage buffer are below all finite keys.
fn key(f: f32) -> u32 {
    let u = bitcast<u32>(f);
    return select(u ^ FLAG, ~u, u >= FLAG);
}

fn decode(u: u32) -> f32 {
    return bitcast<f32>(select(~u, u ^ FLAG, u >= FLAG));
}

@compute @workgroup_size(128)
fn leaf_bounds(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let i = min(cfg.wood + id.x, cfg.vertices - 1u);
    let p = position(i);
    low[lane] = p;
    high[lane] = p;
    for (var n = LANES/2u; n > 0u; n /= 2u) {
        workgroupBarrier();
        if (lane < n) {
            low[lane] = min(low[lane], low[lane+n]);
            high[lane] = max(high[lane], high[lane+n]);
        }
    }
    if (lane == 0u) {
        for (var j = 0u; j < 3u; j++) {
            atomicMax(&g.neg_lo[j],key(-low[0][j]));
            atomicMax(&g.hi[j],key(high[0][j]));
        }
    }
}

@compute @workgroup_size(1)
fn setup() {
    var lo: vec3<f32>;
    var hi: vec3<f32>;
    for (var j = 0u; j < 3u; j++) {
        lo[j] = -decode(atomicLoad(&g.neg_lo[j]));
        hi[j] = decode(atomicLoad(&g.hi[j]));
    }
    let extent = hi - lo;
    let span = max(max(extent.x, extent.z), max(extent.y, 0.01));
    let scale = 1. / (span * cfg.radius * 0.55);
    let dim = vec3<u32>(ceil(extent * scale)) + vec3<u32>(10u);
    g.origin = lo;
    g.scale = scale;
    g.dim = dim;
    g.count = dim.x * dim.y * dim.z;
    atomicStore(&g.sum, 0u);
}

@compute @workgroup_size(128)
fn clear_grid(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < g.count) {
        atomicStore(&g.cells[id.x].population, 0u);
    }
}

fn local_pos(i: u32) -> vec3<f32> {
    return (position(i) - g.origin) * g.scale + vec3<f32>(4.5);
}

fn plane() -> u32 {
    return g.dim.x * g.dim.z;
}

fn index(p: vec3<u32>) -> u32 {
    return p.x + g.dim.x * p.z + plane() * p.y;
}

@compute @workgroup_size(128)
fn scatter(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = cfg.wood + id.x;
    if (i >= cfg.vertices) { return; }
    let p = local_pos(i);
    // Coordinates are positive. Rust rounds half cells up, WGSL round
    // may choose even, which would shift every extremal sample by one.
    let j = index(vec3<u32>(p + vec3<f32>(0.5)));
    atomicAdd(&g.cells[j].population, 1u);
    if (cfg.is_sky == 0u) {
        let base = index(vec3<u32>(p));
        for (var k = 0u; k < 4u; k++) {
            let v = base + (k % 2u) * g.dim.x + (k / 2u) * plane();
            atomicOr(&g.cells[v].population, FLAG);
            atomicOr(&g.cells[v+1u].population, FLAG);
        }
    }
}

fn population(i: u32) -> f32 {
    return f32(atomicLoad(&g.cells[i].population) & MASK);
}

fn binomial(a: f32, b: f32, c: f32, d: f32, e: f32) -> f32 {
    return (a + 4.*b + 6.*c + 4.*d + e) * 0.0625;
}

// Four empty cells surround the canopy, so carrying the 1D convolution
// across a row or plane boundary reads only zeros, as in the CPU pass.
@compute @workgroup_size(128)
fn blur_x(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= g.count) { return; }
    var v = 0.;
    if (i >= 2u && i + 2u < g.count) {
        v = binomial(sqrt(population(i-2u)),sqrt(population(i-1u)),sqrt(population(i)),
            sqrt(population(i+1u)),sqrt(population(i+2u)));
    }
    g.cells[i].density = v;
}

fn rho(i: u32) -> f32 {
    return g.cells[i].density;
}

@compute @workgroup_size(128)
fn blur_z(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= g.count) { return; }
    let s = g.dim.x;
    var v = 0.;
    if (i >= 2u*s && i + 2u*s < g.count) {
        v = binomial(rho(i-2u*s),rho(i-s),rho(i),rho(i+s),rho(i+2u*s));
    }
    g.cells[i].light = v;
}

fn lit(i: u32) -> f32 {
    return g.cells[i].light;
}

@compute @workgroup_size(128)
fn blur_y(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= g.count) { return; }
    let s = plane();
    var v = 0.;
    if (i >= 2u*s && i + 2u*s < g.count) {
        v = binomial(lit(i-2u*s),lit(i-s),lit(i),lit(i+s),lit(i+2u*s));
    }
    g.cells[i].density = v;
}

// Sum the density at vertices using the original histogram. Accumulate
// locally to limit global float CAS operations to one per nonempty block.
@compute @workgroup_size(128)
fn measure(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let i = id.x;
    var v = 0.;
    if (i < g.count) {
        v = population(i) * rho(i);
        g.cells[i].light = 0.;
    }
    partial[lane] = v;
    for (var n = LANES/2u; n > 0u; n /= 2u) {
        workgroupBarrier();
        if (lane < n) {
            partial[lane] += partial[lane+n];
        }
    }
    if (lane == 0u && partial[0] > 0.) {
        var old = atomicLoad(&g.sum);
        loop {
            let next = bitcast<u32>(bitcast<f32>(old) + partial[0]);
            let result = atomicCompareExchangeWeak(&g.sum, old, next);
            if (result.exchanged) { break; }
            old = result.old_value;
        }
    }
}

fn average() -> f32 {
    return max(1e-12,bitcast<f32>(atomicLoad(&g.sum)) / f32(cfg.vertices - cfg.wood));
}

// For each of the 13 sky directions launch one thread per entering ray.
// Rays within a dispatch are disjoint. Each visits its column from top to
// bottom, accumulating optical depth in registers instead of a 3D cache.
@compute @workgroup_size(128)
fn sky(@builtin(global_invocation_id) id: vec3<u32>) {
    let dim = vec3<i32>(g.dim);
    let ax = abs(cfg.dx);
    let az = abs(cfg.dz);
    let top = dim.x * dim.z;
    let side_x = ax * dim.z * (dim.y - 1);
    let side_z = az * dim.x * (dim.y - 1);
    let k = i32(id.x);
    var p: vec3<i32>;
    if (k < top) {
        p = vec3<i32>(k % dim.x, dim.y-1, k / dim.x);
    } else if (k < top + side_x) {
        let j = k - top;
        p = vec3<i32>(select(0,dim.x-ax,cfg.dx > 0) + j % ax, j / (ax*dim.z), (j/ax) % dim.z);
    } else if (k < top + side_x + side_z) {
        let j = k - top - side_x;
        p = vec3<i32>(j % dim.x, j / (az*dim.x), select(0,dim.z-az,cfg.dz > 0) + (j/dim.x) % az);
        // The ray entering through a corner belongs to the X face.
        if (p.x + cfg.dx < 0 || p.x + cfg.dx >= dim.x) { return; }
    } else {
        return;
    }
    let extinction = cfg.strength / average();
    var above = 0.;
    while (all(p >= vec3<i32>(0)) && all(p < dim)) {
        let i = index(vec3<u32>(p));
        let depth = rho(i) * cfg.distance * extinction;
        g.cells[i].light += cfg.weight * exp(-above - 0.5 * depth);
        above += depth;
        p -= vec3<i32>(cfg.dx, 1, cfg.dz);
    }
}

fn row(i: u32, t: f32, use_light: bool) -> f32 {
    if (use_light) {
        return mix(lit(i), lit(i + 1u), t);
    }
    return mix(rho(i), rho(i + 1u), t);
}

fn interpolate(p: vec3<f32>, use_light: bool) -> f32 {
    let f = fract(p);
    let i = index(vec3<u32>(p));
    let j = i + plane();
    let a = mix(row(i, f.x, use_light), row(i + g.dim.x, f.x, use_light), f.z);
    let b = mix(row(j, f.x, use_light), row(j + g.dim.x, f.x, use_light), f.z);
    return mix(a,b,f.y);
}

@compute @workgroup_size(128)
fn sun(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= g.count || (atomicLoad(&g.cells[i].population) & FLAG) == 0u) { return; }
    let dim = vec3<f32>(g.dim);
    let origin = vec3<f32>(vec3<u32>(i % g.dim.x, i / plane(), (i / g.dim.x) % g.dim.z));
    let limit = max(dim.x,max(dim.y,dim.z));
    var occ = 0.;
    for (var dist = 1.5; dist < limit; dist += 1.9) {
        let p = origin + dist * cfg.direction;
        if (any(p < vec3<f32>(0.)) || any(p >= dim - vec3<f32>(1.))) { break; }
        occ += interpolate(p,false);
    }
    let grad = vec3<f32>(rho(i-1u)-rho(i+1u),rho(i-plane())-rho(i+plane()),rho(i-g.dim.x)-rho(i+g.dim.x));
    let avg = average();
    let facing = dot(grad,cfg.direction) / sqrt(dot(grad,grad) + avg*avg*0.014);
    g.cells[i].light = 0.07 + 0.56*exp(-cfg.strength * occ / avg)
        + 0.35 * facing + 0.13 * origin.y / dim.y;
}

@compute @workgroup_size(128)
fn sample_field(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = cfg.wood + id.x;
    if (i >= cfg.vertices) { return; }
    values[i][cfg.channel] = saturate(interpolate(local_pos(i),true));
}

@compute @workgroup_size(128)
fn group_blades(@builtin(global_invocation_id) id: vec3<u32>) {
    let first = cfg.wood + id.x * cfg.stride;
    if (first + cfg.stride > cfg.vertices) { return; }
    var sum = 0.;
    for (var j = 0u; j < cfg.stride; j++) {
        sum += values[first+j][cfg.channel];
    }
    let mean = sum / f32(cfg.stride);
    for (var j = 0u; j < cfg.stride; j++) {
        let prev = values[first+j][cfg.channel];
        values[first+j][cfg.channel] = prev + (mean - prev) * cfg.grouping;
    }
}
