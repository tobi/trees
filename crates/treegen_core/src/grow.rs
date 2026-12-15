use super::*;
use bevy_math::Vec4;
use std::f32::consts::{PI, TAU};
const UP: Vec3 = Vec3::Y;
pub(super) const GOLD: f32 = 2.3999631;
pub(super) fn radial(a: f32) -> Vec3 {
    Vec3::new(a.cos(), 0., a.sin())
}
// Mulberry32, using wrapping arithmetic just like Math.imul in rules.js.
pub(super) struct Random(pub(super) u32);
impl Random {
    pub(super) fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6d2b79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        (t ^ (t >> 14)) as f32 / 4294967296.
    }
    // A spray consumes five variates per leaf here and one for blade roll.
    // Mulberry32 only advances by addition, so jumping is exact.
    pub(super) fn skip_blades(&mut self, count: usize) {
        self.0 = self
            .0
            .wrapping_add((count as u32).wrapping_mul(6).wrapping_mul(0x6d2b79f5));
    }
    pub(super) fn jitter(&mut self) -> f32 {
        2. * self.next() - 1.
    }
}
fn tiers(seed: u32, n: usize) -> Vec<(f32, f32)> {
    let mut r = Random(seed.wrapping_add(2639));
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let start = out.len();
        let count = (n - start).min(4 + (r.next() * 3.) as usize);
        let phase = TAU * r.next();
        for i in 0..count {
            let f = (i as f32 + 0.5) / count as f32;
            out.push((
                (start as f32 + count as f32 * (0.38 + 0.19 * f + 0.09 * r.next())) / n as f32,
                phase + i as f32 * TAU / count as f32,
            ));
        }
    }
    out
}
fn color(p: &Value, key: &str) -> Vec3 {
    let [r, g, b] = rgb(p, key);
    let c = Color::srgb_u8(r, g, b).to_linear();
    Vec3::new(c.red, c.green, c.blue)
}
impl Surface {
    fn vertex(&mut self, v: Vec3, n: Vec3, c: Vec3, u: f32, t: f32) {
        self.positions.push(v.to_array());
        self.normals.push(n.normalize_or(UP).to_array());
        self.colors
            .push(c.clamp(Vec3::ZERO, Vec3::ONE).extend(1.).to_array());
        self.uv.push([u, t]);
    }
    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.indices.extend([a, b, c, a, c, d])
    }
}
fn at(path: &[Vec3], t: f32) -> Vec3 {
    let x = t.clamp(0., 1.) * (path.len() - 1) as f32;
    let i = (x as usize).min(path.len() - 2);
    path[i].lerp(path[i + 1], x - i as f32)
}
fn taper(t: f32, level: u8, tip: f32) -> f32 {
    let collar = if level == 1 || level == 2 {
        1. + 0.28 * (-15. * t).exp()
    } else {
        1.
    };
    collar * (tip + (1. - tip) * (1. - t).powf(if level == 0 { 0.76 } else { 0.86 }))
}
// The shape, UV layout, and colour ramps are constant across a specimen.
// Keep JSON parsing, colour conversion and profile trigonometry out of spray().
struct BladeRow {
    t: f32,
    span: f32,
    lobe: f32,
    margin: Vec4,
    vein: Vec4,
}

struct LeafProfile {
    textured: bool,
    fold: f32,
    curl: f32,
    twist: f32,
    count_scale: f32,
    size_scale: f32,
    width: f32,
    variation: f32,
    droop: f32,
    autumn: f32,
    orange: Vec3,
    lean: f32,
    canopy_radius: f32,
    rows: Vec<BladeRow>,
    uv: Vec<[f32; 2]>,
    indices: Vec<u32>,
}
impl LeafProfile {
    fn new(p: &Value, shape: &str, lod: usize) -> Self {
        let tile = crate::leaf::Leaf::from_recipe(p);
        let textured = tile.is_some();
        let width = num(
            p,
            "leafWidth",
            tile.map_or_else(
                || match shape {
                    "needle" | "pine" | "scale" => 0.105,
                    "lance" | "sword" | "frond" => 0.16,
                    "maple" | "round" | "fan" => 0.54,
                    _ => 0.33,
                },
                |tile| tile.half_width(),
            ),
        )
        .clamp(0.01, 1.5);
        let segments = if !textured && lod == 0 && matches!(shape, "oak" | "maple" | "star") {
            8
        } else {
            [4, 2, 2][lod]
        };
        let veins = num(p, "veins", 0.65).clamp(0., 1.);
        let transmission = num(p, "transmission", 1.).clamp(0., 2.);
        // Young tips pick up warm transmitted light. Needles retain a cooler,
        // waxier tint and less prominent midribs than broad leaves.
        let tip_tint = match shape {
            "needle" | "pine" | "scale" => Vec3::new(1.02, 1.10, 1.12),
            "oak" | "maple" | "star" => Vec3::new(1.21, 1.09, 0.96),
            _ => Vec3::new(1.10, 1.07, 1.0),
        };
        let mut rows = Vec::with_capacity(segments + 1);
        let mut uv = Vec::with_capacity(3 * (segments + 1));
        let mut indices = Vec::with_capacity(12 * segments);
        for i in 0..=segments {
            let t = i as f32 / segments as f32;
            let lobe = if textured {
                1.
            } else {
                match shape {
                    "oak" => 1. + 0.24 * (t * PI * 7.).sin(),
                    "maple" | "star" => {
                        if i % 2 == 1 {
                            1.28
                        } else {
                            0.64
                        }
                    }
                    _ => 1.,
                }
            };
            let tint = Vec3::new(0.62, 0.71, 0.78).lerp(tip_tint, t);
            let margin = tint * (0.92 + transmission * 0.065 * t);
            // The centre vein and margin detail live in the texture for
            // mapped leaves. A wide bright centre stripe would obscure both.
            let vein = tint
                * if textured {
                    1.04
                } else {
                    1.03 + veins * (0.48 - 0.2 * t)
                };
            rows.push(BladeRow {
                t,
                span: if textured {
                    1.
                } else {
                    (PI * t).sin().max(0.012).powf(0.68)
                },
                lobe,
                margin: margin.extend(1.),
                vein: vein.extend(1.),
            });
            uv.extend([[0., t], [0.5, t], [1., t]]);
            if i > 0 {
                let k = (3 * i) as u32;
                indices.extend([
                    k - 3,
                    k - 2,
                    k + 1,
                    k - 3,
                    k + 1,
                    k,
                    k - 2,
                    k - 1,
                    k + 2,
                    k - 2,
                    k + 2,
                    k + 1,
                ]);
            }
        }
        // A shorter, denser flush of small leaves reads better than a
        // handful of oversized polygons. Conifer cards represent whole shoots.
        let broad = textured && !matches!(shape, "needle" | "pine" | "scale");
        let (count_scale, size_scale) = if broad {
            ([1.58, 1.42, 1.0][lod], [0.81, 0.89, 1.09][lod])
        } else if textured {
            (1., 0.96)
        } else {
            (1., 1.)
        };
        Self {
            textured,
            fold: num(p, "leafFold", 0.07).clamp(-0.4, 0.5),
            curl: num(p, "leafCurl", 0.06).clamp(-0.5, 0.5),
            twist: num(p, "leafTwist", 0.).clamp(-1., 1.),
            count_scale,
            size_scale,
            width,
            variation: num(p, "variation", 0.6).clamp(0., 1.),
            lean: num(p, "lean", 0.),
            canopy_radius: num(p, "spread", 0.48).max(0.02),
            droop: num(p, "droop", 0.1),
            autumn: num(p, "autumn", 0.).clamp(0., 1.),
            orange: color(p, "autumnColour"),
            rows,
            uv,
            indices,
        }
    }
}

// Limbs at the same branch level typically have identical topology and
// bark patterns. A replacement outline is built only for a different
// centreline resolution, e.g. a broken branch or a freehand stroke.
struct Tube {
    radii: Vec<f32>,
    vertices: Vec<RingPoint>,
}
#[derive(Clone, Copy)]
struct RingPoint {
    u: f32,
    cos: f32,
    sin: f32,
    relief: f32,
    slope: f32,
    colour: Vec3,
}
impl Tube {
    fn new(p: &Value, bark: Vec3, level: u8, len: usize, sides: usize) -> Self {
        let tip = num(p, "tipRadius", 0.027).clamp(0.005, 1.);
        let ridges = num(p, "ridges", 1.).clamp(0., 2.);
        let flare = num(p, "flare", 0.6).clamp(0., 2.);
        let irregularity = num(p, "irregularity", 0.5).clamp(0., 1.);
        let kind = p["barkType"].as_str().unwrap_or("smooth");
        let weathering = num(p, "weathering", 0.38).clamp(0., 1.);
        let scale = num(p, "barkScale", 1.).clamp(0.2, 4.);
        let mut radii = Vec::with_capacity(len);
        let mut vertices = Vec::with_capacity(len * (sides + 1));
        for i in 0..len {
            let t = i as f32 / (len - 1) as f32;
            // The lower trunk broadens in a few buttresses. Constrain relief
            // frequencies to what the ring can represent, especially on twigs.
            let foot = if level == 0 {
                flare * (-17. * t).exp()
            } else {
                0.
            };
            let collar = if matches!(level, 1 | 2) {
                0.12 * (-((t - 0.075) * 15.).powi(2)).exp()
            } else {
                0.
            };
            radii.push(taper(t, level, tip) * (1. + foot + collar));
            let strength = ((sides as f32 - 4.) / 15.).clamp(0., 1.);
            let base = vertices.len();
            for j in 0..sides {
                let u = j as f32 / sides as f32;
                let a = TAU * u;
                let groove = (a * 7. + 3. * t).sin() * ridges;
                let oval = (2. * a + 2.2 * t).cos() * 0.056 + (3. * a - 6. * t).sin() * 0.042;
                let buttress = (5. * a + 2. * t + 0.52 * (3. * a).sin()).cos();
                let relief = 1.
                    + strength * (0.035 * groove + irregularity * oval + 0.138 * foot * buttress);
                // Texture is periodic across the UV seam. Sparse trunk rings
                // use longitudinal grain for fissures and cross-grain for scars.
                let grain = (t * 12. * scale + a * 3.).sin();
                let fleck = (t * 55. * scale + a * 3.).sin();
                let contrast = match kind {
                    "paper" | "lenticel" | "ringed" | "scroll" => {
                        0.08 * groove - 0.42 * (fleck - 0.45).max(0.)
                    }
                    "furrowed" | "fibrous" | "stringybark" | "ironbark" => {
                        0.23 * groove + 0.11 * grain - 0.14 * grain.min(0.).abs()
                    }
                    "block" | "cork" | "plate" | "scaly" | "diamond" => {
                        0.16 * groove + 0.21 * grain * fleck
                    }
                    "smooth" | "satin" => 0.07 * groove,
                    _ => 0.15 * groove + 0.08 * grain,
                };
                // Darken the foot of the trunk and the collars of woody forks.
                let collar = (t * 5.).min(1.);
                let light = if level == 0 {
                    0.58 + 0.42 * collar
                } else if level < 3 {
                    0.78 + 0.22 * collar
                } else {
                    1.
                };
                let tone = 0.94 + contrast + 0.17 * weathering * fleck;
                let hue = Vec3::new(1. + 0.055 * grain, 1., 1. - 0.07 * grain);
                vertices.push(RingPoint {
                    u,
                    cos: a.cos(),
                    sin: a.sin(),
                    relief,
                    slope: 0.,
                    colour: bark * hue * (light * tone),
                });
            }
            // Angular derivative d(log r)/dθ tilts the normal into furrows.
            // Copy the first sample exactly at U=1 for a seamless normal field.
            for j in 0..sides {
                let before = vertices[base + (j + sides - 1) % sides].relief;
                let after = vertices[base + (j + 1) % sides].relief;
                let v = &mut vertices[base + j];
                v.slope = (after - before) * sides as f32 / (2. * TAU * v.relief);
            }
            vertices.push(RingPoint {
                u: 1.,
                ..vertices[base]
            });
        }
        Self { radii, vertices }
    }

    // Catmull-Rom, with the original samples retained at exact knot locations.
    // Child limbs attach to linear chords. Bound the offset from that chord
    // by the wood radius so a tight turn cannot open a gap at an attachment.
    fn point(&self, line: &[Vec3], radius: f32, i: usize, steps: usize) -> Vec3 {
        let k = i / steps;
        let sub = i % steps;
        if sub == 0 {
            return line[k];
        }
        let t = sub as f32 / steps as f32;
        let a = line[k];
        let b = line[k + 1];
        let chord = b - a;
        let left = if k == 0 { chord } else { a - line[k - 1] };
        let right = line.get(k + 2).map_or(chord, |c| *c - b);
        let offset = ((left - chord) * (1. - t) + (chord - right) * t) * (0.5 * t * (1. - t));
        a.lerp(b, t) + offset.clamp_length_max(0.3 * radius * self.radii[i])
    }
}
struct Builder<'a> {
    p: &'a Value,
    m: Model,
    plan: Option<&'a mut plan::Recorder>,
    profile: LeafProfile,
    tubes: [Option<Tube>; 5],
    leaf: Vec3,
    tips: Vec3,
    bark: Vec3,
    shape: &'a str,
    lod: usize,
    h: f32,
    reference: f32,
    size: f32,
    density: f32,
    r: Random,
    leaves: Random,
}
impl Builder<'_> {
    fn limb(&mut self, line: &[Vec3], radius: f32, level: u8) {
        // Spend extra rings where curvature and silhouette are visible.
        // Hundreds of terminal twigs share a short, unsubdivided sweep.
        let sides =
            [[40, 20, 12, 6, 18], [24, 13, 8, 4, 10], [7, 3, 3, 3, 5]][self.lod][level as usize];
        let steps = match level {
            0 | 4 => [3, 2, 1][self.lod],
            1 => [2, 2, 1][self.lod],
            _ => 1,
        };
        let rings = (line.len() - 1) * steps + 1;
        let stride = sides + 1;
        let s = &mut self.m.wood;
        let slot = &mut self.tubes[level as usize];
        if slot.as_ref().is_some_and(|tube| tube.radii.len() != rings) {
            *slot = None;
        }
        let template =
            slot.get_or_insert_with(|| Tube::new(self.p, self.bark, level, rings, sides));
        let tangent = (line[1] - line[0]).normalize_or(UP);
        if let Some(plan) = &mut self.plan {
            let pattern = plan.pattern(
                level,
                rings,
                template.vertices.iter().map(|v| {
                    [
                        [v.cos, v.sin, v.relief, v.slope],
                        v.colour.extend(v.u).to_array(),
                    ]
                }),
            );
            // Keep Catmull-Rom interpolation on the CPU so that uploaded knots
            // match the chords used for branch and foliage attachments exactly.
            // The GPU parallel-transports the radial axis as it sweeps the limb.
            plan.sweep(
                tangent,
                radius,
                stride as u32,
                pattern,
                (0..rings).map(|i| {
                    template
                        .point(line, radius, i, steps)
                        .extend(template.radii[i])
                        .to_array()
                }),
            );
            return;
        }
        let mut tangent = tangent;
        let mut axis = tangent.any_orthonormal_vector();
        let mut previous = line[0];
        let mut point = line[0];
        let circumference = (radius * TAU).max(0.001);
        let mut height = 0.;
        for i in 0..rings {
            let before = i.saturating_sub(1);
            let after = (i + 1).min(rings - 1);
            let next = template.point(line, radius, after, steps);
            let delta = next - previous;
            let dir = delta.normalize_or(tangent);
            // Parallel transport avoids rolling the grain through successive
            // bends, even where the tangent aligns with the old radial axis.
            let denominator = 1. + tangent.dot(dir);
            if denominator > 1e-5 {
                axis -= (dir + tangent) * (axis.dot(dir) / denominator);
            }
            let cross = dir.cross(axis).normalize_or(dir.any_orthonormal_vector());
            axis = cross.cross(dir);
            tangent = dir;
            height += point.distance(previous) / circumference;
            let rad = radius * template.radii[i];
            let slope = radius * (template.radii[before] - template.radii[after])
                / delta.length().max(1e-6);
            let offset = i * stride;
            for (j, v) in template.vertices[offset..offset + stride]
                .iter()
                .enumerate()
            {
                let outward = axis * v.cos + cross * v.sin;
                let around = cross * v.cos - axis * v.sin;
                let normal = outward - around * v.slope + dir * (slope * v.relief);
                let k = s.positions.len() as u32;
                s.vertex(
                    point + outward * rad * v.relief,
                    normal,
                    v.colour,
                    v.u,
                    height,
                );
                if i > 0 && j > 0 {
                    let prev = k - stride as u32;
                    s.quad(prev - 1, prev, k, k - 1);
                }
            }
            previous = point;
            point = next;
        }
        let end = s.positions.len() as u32 - 1;
        for j in 1..sides as u32 - 1 {
            s.indices.extend([end - sides as u32, end - j - 1, end - j]);
        }
    }
    fn curve_point(start: Vec3, delta: Vec3, arc: Vec3, noise: f32, phase: f32, t: f32) -> Vec3 {
        start
            + delta * t
            + (arc + radial(phase + t * 8.) * noise + radial(phase + t * 21.) * noise * 0.24)
                * (PI * t).sin()
    }
    fn curve(&mut self, start: Vec3, delta: Vec3, arc: Vec3, noise: f32, n: usize) -> Vec<Vec3> {
        let phase = TAU * self.r.next();
        (0..=n)
            .map(|i| Self::curve_point(start, delta, arc, noise, phase, i as f32 / n as f32))
            .collect()
    }
    fn twig(&mut self, start: Vec3, delta: Vec3, length: f32) -> [Vec3; 4] {
        // Every terminal twig has three segments. Keep this short curve on the stack.
        let phase = TAU * self.r.next();
        std::array::from_fn(|i| {
            Self::curve_point(
                start,
                delta,
                UP * length * 0.08,
                length * 0.036,
                phase,
                i as f32 / 3.,
            )
        })
    }
    fn blade(&mut self, start: Vec3, d: Vec3, width: f32, c: Vec3, fold: f32) {
        let s = &mut self.m.foliage;
        let dir = d.normalize_or(UP);
        let side = dir.cross(UP).normalize_or(Vec3::X);
        let side = Quat::from_axis_angle(dir, self.leaves.jitter() * 0.75) * side;
        let normal = side.cross(dir).normalize_or(UP);
        let base = s.positions.len() as u32;
        let c = c.extend(1.).max(Vec4::ZERO);
        let length = d.length().max(0.00001);
        // Bend the centreline under gravity and rotate the two blade
        // margins about it. Keep the petiole on the shoot as it twists.
        let handedness = side.y * 0.9 + dir.x * 0.27;
        let p = &self.profile;
        let rise = if p.textured { fold * 0.66 } else { fold };
        if let Some(plan) = &mut self.plan {
            plan.blade(start, d, side, c.truncate(), width, rise);
            return;
        }
        let roll = if p.textured {
            p.twist + 0.39 * handedness
        } else {
            0.
        };
        let arc = if p.textured {
            length * (p.curl + 0.075 * handedness)
        } else {
            0.
        };
        let crease = if p.textured { p.fold * 1.65 } else { 0.22 };
        for row in &p.rows {
            let t = row.t;
            let edge = (c * row.margin).min(Vec4::ONE).to_array();
            let vein = (c * row.vein).min(Vec4::ONE).to_array();
            let w = width * row.span * row.lobe;
            let mid = start + d * t + UP * (rise * t * (1. - t)) - normal * (arc * t * t * t);
            let tangent =
                (d + UP * (rise * (1. - 2. * t)) - normal * (3. * arc * t * t)).normalize_or(dir);
            let cross = side + normal * (roll * t);
            let up = cross.cross(tangent).normalize_or(normal);
            let across = tangent.cross(up);
            let cupping = crease * (1.4 - t) + 0.055;
            let lateral = across * w;
            let depth = up * (w * cupping);
            s.positions.extend_from_slice(&[
                (mid - lateral - depth).to_array(),
                mid.to_array(),
                (mid + lateral - depth).to_array(),
            ]);
            // Normals change along the fold and from base to apex. Account
            // for the changing tangent at each edge of the twisted surface.
            let twist = tangent * (roll * w / length);
            let grad = across * (1.45 * cupping) - twist;
            s.normals.extend_from_slice(&[
                (up - grad).normalize_or(up).to_array(),
                up.to_array(),
                (up + grad).normalize_or(up).to_array(),
            ]);
            s.colors.extend_from_slice(&[edge, vein, edge]);
        }
        s.uv.extend_from_slice(&self.profile.uv);
        s.indices
            .extend(self.profile.indices.iter().map(|&index| base + index));
    }
    fn blade_count(&self, n: f32) -> usize {
        ((n * self.density * self.profile.count_scale * [1., 0.52, 0.21][self.lod]) as usize)
            .min(160)
    }
    fn spray(&mut self, line: &[Vec3], n: f32, scale: f32) {
        let count = self.blade_count(n);
        let width = self.profile.width;
        let amount = self.profile.variation;
        let fall = self.profile.autumn;
        let orange = self.profile.orange;
        let phase = self.leaves.next() * TAU;
        if count == 0 {
            return;
        }
        // Estimate sky exposure once per shoot. The interior and lower
        // canopy receive cooler indirect light. No extra random draws or
        // per-vertex neighbour searches are needed.
        let pos = line[line.len() - 1] / self.h;
        let x = pos.x - self.profile.lean * pos.y;
        let lateral = (x * x + pos.z * pos.z).sqrt() / self.profile.canopy_radius;
        let exposure = (lateral * 0.52 + pos.y * 0.67).clamp(0., 1.);
        let light = Vec3::new(0.43, 0.56, 0.64).lerp(Vec3::new(1.16, 1.13, 1.06), exposure);
        let axis = (line[line.len() - 1] - line[0]).normalize_or(UP);
        let fresh = 0.86 + 0.13 * (phase * 3.).cos();
        let tip_amount = 0.43 + exposure * 0.55;
        let seasonal_spread = fall * (1. - fall) * amount;
        if let Some(plan) = &mut self.plan
            && plan.uses_shoots()
        {
            let length = self.size * scale * self.profile.size_scale;
            let lod_scale = [1., 1.35, 1.94][self.lod];
            let seed = self.leaves.0;
            plan.shoot(
                line,
                count,
                [
                    [0., count as f32, phase, length],
                    axis.extend(width).to_array(),
                    light.extend(exposure).to_array(),
                    [
                        (seed & 65535) as f32,
                        (seed >> 16) as f32,
                        (line.len() - 1) as f32,
                        lod_scale,
                    ],
                    [fresh, tip_amount, seasonal_spread, 0.],
                ],
            );
            self.leaves.skip_blades(count);
            return;
        }
        for i in 0..count {
            // Distribute alternate leaves along the shoot, with jitter
            // within each interval and a small cluster at the growing tip.
            let bud = (i as f32 + self.leaves.next()) / count as f32;
            let t = 0.16 + 0.84 * (1. - (1. - bud) * (1. - 0.27 * bud));
            let pos = at(line, t);
            let a = phase + i as f32 * GOLD;
            let d = radial(a)
                + axis * (0.26 + 0.33 * t)
                + UP * (self.leaves.jitter() * 0.79 + 0.23 - self.profile.droop);
            let len = self.size
                * scale
                * self.profile.size_scale
                * (1. + self.leaves.jitter() * 0.29)
                * (1.08 - 0.17 * t * t)
                * [1., 1.35, 1.94][self.lod];
            let age = self.leaves.next();
            let variation = self.leaves.jitter();
            let youth = ((age * age * 0.60 + t * t * 0.25) * tip_amount * fresh).clamp(0., 1.);
            // Leaves change colour in groups, while the slider endpoints
            // retain exactly the summer and autumn base palettes.
            let autumn = fall + seasonal_spread * (age + exposure - 1.);
            let c = self.leaf.lerp(self.tips, youth).lerp(orange, autumn)
                * light
                * (0.81 + 0.24 * t + amount * variation * 0.35);
            self.blade(pos, d.normalize_or(UP) * len, len * width, c, len * 0.61);
        }
    }
    fn tree(&mut self, seed: u32) {
        let p = self.p;
        let h = self.h;
        let conifer = matches!(self.shape, "needle" | "pine" | "scale");
        let palm = matches!(self.shape, "frond" | "fan");
        let radius = num(p, "radius", h * 0.025).max(0.0001);
        let bend = num(p, "bend", 0.4) * h * 0.065;
        let steps = [24, 16, 10][self.lod];
        let trunk = self.curve(
            Vec3::ZERO,
            UP * h + Vec3::X * h * num(p, "lean", 0.) + Vec3::Z * h * num(p, "leanZ", 0.),
            Vec3::Z * bend,
            bend,
            steps,
        );
        self.limb(&trunk, radius, 0);
        let roots = (num(p, "surfaceRoots", 0.).clamp(0., 1.) * 14.).ceil() as usize;
        let original_stream = self.r.0;
        self.r.0 = seed ^ 0x4f1bbcdd;
        for i in 0..roots {
            let dir = radial(GOLD * i as f32 + self.r.jitter() * 0.29);
            let line = self.curve(
                trunk[1],
                dir * radius * 5. - UP * trunk[1].y,
                -UP * radius * 0.36,
                radius * 0.24,
                7,
            );
            self.limb(&line, radius * 0.55, 1);
        }
        self.r.0 = original_stream;
        let n = num(p, "branches", 16.).clamp(0., 120.) as usize;
        let nf = num(p, "forks", 6.).clamp(0., 18.) as usize;
        let twist = num(p, "twist", 0.5);
        let start = num(p, "start", 0.23);
        let lift = num(p, "lift", 0.45);
        let droop = num(p, "droop", 0.1);
        // Height response from src/height.js, applied only to natural growth.
        let reference = self.reference;
        let ratio = if p["heightMode"] == "natural" {
            h / reference.max(0.005)
        } else {
            1.
        };
        let exponent = if palm { 0.18 } else { 0.51 };
        let lateral = ratio.powf(exponent - 1.).min(1.65);
        self.size *= (1. / ratio).min(if palm { 2.5 } else { 5. });
        let capacity = (3600. / (n * nf * 4).max(1) as f32).clamp(1., 3.4);
        let spacing = ratio.powf(0.78).clamp(0.18, capacity.sqrt().min(1.8));
        self.density *= spacing;
        let buds = (ratio.powf(0.6) - 1.)
            .min(capacity / spacing - 1.)
            .clamp(0., 1.);
        let n = if palm {
            n
        } else {
            ((1. + buds) * n as f32).round().min(120.) as usize
        };
        let habit = p["habit"].as_str().unwrap_or_default();
        let spread = num(p, "spread", 0.48);
        // Palms place pairs directly. Other trees can expand entire shoots
        // on the device, including irregular shoots from a custom sketch.
        if !palm && let Some(plan) = &mut self.plan {
            plan.begin_shoots(
                [
                    self.leaf.extend(self.profile.autumn).to_array(),
                    self.tips.extend(self.profile.variation).to_array(),
                    self.profile.orange.extend(self.profile.droop).to_array(),
                ],
                n * (1 + 5 * nf) + 1,
                self.profile.width,
            );
        }
        // Reserve the undamaged crown in a single allocation per buffer.
        // Broken limbs and custom branch sketches have irregular topology.
        if !matches!(habit, "dead" | "charred" | "lightning" | "storm") {
            let blades = if palm {
                if self.density > 0. { n * 82 } else { 0 }
            } else {
                let fork_count = self.blade_count(if conifer { 38. } else { 23. });
                let twig_count = self.blade_count(16.);
                n * (self.blade_count(26.) + nf * (fork_count + 4 * twig_count))
                    + self.blade_count(42.)
            };
            if let Some(plan) = &mut self.plan {
                plan.reserve(blades);
            } else {
                let vertices = blades * self.profile.uv.len();
                let foliage = &mut self.m.foliage;
                foliage.positions.reserve(vertices);
                foliage.normals.reserve(vertices);
                foliage.colors.reserve(vertices);
                foliage.uv.reserve(vertices);
                foliage.indices.reserve(blades * self.profile.indices.len());
            }
        }
        let angles = if conifer { tiers(seed, n) } else { Vec::new() };
        let phase = self.r.next() * TAU;
        for i in 0..n {
            let (u, a) = if conifer {
                angles[i]
            } else {
                (
                    (i as f32 + 0.5) / n as f32,
                    phase + i as f32 * GOLD + self.r.jitter() * twist * 0.65,
                )
            };
            let t = if palm {
                0.96 + 0.04 * u
            } else {
                start + (1. - start) * u
            };
            let base = at(&trunk, t);
            let dir = radial(a);
            let side = dir.cross(UP);
            let envelope = if palm {
                1. - 0.65 * u
            } else if conifer {
                (1. - u).powf(0.77)
            } else {
                (0.74 + 0.31 * (PI * u).sin()) * (1. - u).powf(0.32)
            };
            let reach = lateral * h * spread * envelope * (0.83 + self.r.jitter() * 0.2);
            let rise = if palm {
                reach * (u * 1.9 - 0.79)
            } else if conifer {
                reach * (lift - 0.15)
            } else {
                (h - base.y) * (lift * (0.26 + 0.92 * u) + 0.1 * self.r.next())
            };
            let delta = dir * reach + UP * rise;
            let arc = side * self.r.jitter() * twist + UP * (droop - 0.09);
            let limb = self.curve(
                base,
                delta,
                arc * reach * 0.32,
                reach * twist * 0.092,
                steps / 2,
            );
            let rad = (radius * taper(t, 0, 0.027) * 0.54).max(radius * 0.036);
            let broken = match habit {
                "dead" => Random(seed.wrapping_add(i as u32)).next() < 0.51,
                "charred" => Random(seed.wrapping_add(i as u32)).next() < 0.75,
                "lightning" => u > 0.74 || a.sin() > 0.51,
                "storm" => a.cos() > 0.22 || u > 0.91,
                _ => false,
            };
            if broken {
                self.limb(&limb[..limb.len() / 2], rad, 1);
                continue;
            }
            self.limb(&limb, rad, 1);
            if palm {
                for j in 1..42 {
                    let f = j as f32 / 42.;
                    let origin = at(&limb, f);
                    let length = reach * (1. - f * 0.74) * 0.28;
                    for sign in [-1., 1.] {
                        let col = self
                            .leaf
                            .lerp(self.tips, f * 0.42)
                            .lerp(self.profile.orange, self.profile.autumn);
                        if self.density > 0. {
                            self.blade(
                                origin,
                                (side * sign + dir * 0.56 - UP * droop) * length,
                                length * 0.098,
                                col,
                                length * 0.65,
                            );
                        }
                    }
                }
                continue;
            }
            self.spray(&limb, 26., 1.1);
            for j in 0..nf {
                let v = 0.19 + 0.8 * (j as f32 + self.r.next()) / nf as f32;
                let origin = at(&limb, v);
                let sign = if j % 2 == 0 { 1. } else { -1. };
                let len = reach * (0.24 + self.r.next() * 0.27) * (1. - 0.51 * v);
                let axis = side * sign
                    + dir * (0.27 + 0.61 * v)
                    + UP * (if conifer {
                        0.14
                    } else {
                        0.5 + lift + self.r.next() * 0.68
                    } - droop);
                let fork = self.curve(
                    origin,
                    axis * len,
                    UP * len * droop * 0.48,
                    len * 0.13,
                    steps / 3,
                );
                let base_rad = rad * taper(v, 1, 0.027) * 0.54;
                self.limb(&fork, base_rad, 2);
                self.spray(&fork, if conifer { 38. } else { 23. }, 1.15);
                for k in 0..4 {
                    let f = 0.33 + 0.19 * k as f32;
                    let delta = (axis * 0.33
                        + dir * (if k % 2 == 0 { -0.64 } else { 0.64 })
                        + UP * self.r.jitter() * 0.49)
                        * len
                        * 0.66;
                    let twig = self.twig(at(&fork, f), delta, len);
                    if self.lod < 2 {
                        self.limb(&twig, base_rad * 0.26, 3);
                    }
                    self.spray(&twig, 16., 1.);
                }
            }
        }
        if !palm {
            self.spray(&trunk[steps - 2..], 42., 1.);
        }
        // Studio strokes store offsets in multiples of the adult height.
        if let Some(brushes) = p["branchSketch"]["branches"].as_array() {
            let mut paths = std::collections::HashMap::from([(0, trunk.clone())]);
            for stroke in brushes.iter().take(96) {
                let parent = stroke["parent"].as_u64().unwrap_or(0);
                let origin = at(paths.get(&parent).unwrap_or(&trunk), num(stroke, "t", 0.5));
                let mut path = vec![origin];
                if let Some(points) = stroke["points"].as_array() {
                    for point in points.iter().take(32) {
                        let v =
                            Vec3::from_array([0, 1, 2].map(|i| {
                                point[i].as_f64().unwrap_or_default().clamp(-4., 4.) as f32
                            }));
                        let mut next = origin + v * h;
                        next.y = next.y.max(h * 0.0001);
                        if next.distance(*path.last().unwrap()) > h * 0.00001 {
                            path.push(next);
                        }
                    }
                }
                if path.len() < 2 {
                    continue;
                }
                let rad = radius * 0.28 * num(stroke, "width", 1.).clamp(0.2, 3.);
                self.limb(&path, rad, 1);
                let leaves = num(stroke, "foliage", 1.).clamp(0., 2.);
                self.spray(&path, 40. * leaves, 1.);
                let count = num(stroke, "shoots", 6.).clamp(0., 16.) as usize;
                for i in 0..count {
                    let f = 0.19 + 0.79 * (i as f32 + 0.5) / count as f32;
                    let delta = (radial(i as f32 * GOLD) + UP * 0.68)
                        * h
                        * 0.08
                        * num(stroke, "reach", 1.).clamp(0.2, 2.);
                    let shoot = self.curve(at(&path, f), delta, UP * h * 0.01, h * 0.005, 6);
                    self.limb(&shoot, rad * (1. - f) * 0.45, 2);
                    self.spray(&shoot, 32. * leaves, 1.);
                }
                paths.insert(stroke["id"].as_u64().unwrap_or(paths.len() as u64), path);
            }
        }
    }
    fn rock(&mut self) {
        let h = self.h;
        let dims = Vec3::new(num(self.p, "width", 1.), 1., num(self.p, "depth", 1.)) * h * 0.5;
        let n = [32, 16, 8][self.lod];
        let s = &mut self.m.wood;
        let phase = self.r.next() * TAU;
        let round = num(self.p, "roundness", 0.6).clamp(0.1, 1.);
        let matrix = color(self.p, "matrix");
        let mineral = color(self.p, "mineral");
        for i in 0..=n / 2 {
            let v = i as f32 / (n / 2) as f32;
            let a = (v - 0.5) * PI;
            for j in 0..=n {
                let u = j as f32 / n as f32;
                let normal = radial(TAU * u) * a.cos() + UP * a.sin();
                let noise =
                    (normal.x * 7. + normal.z * 5. + phase).cos() * (normal.y * 11. + phase).sin();
                let pos = normal.signum() * normal.abs().powf(round) * dims * (1. + 0.16 * noise);
                let c = matrix.lerp(mineral, 0.18 + 0.15 * noise);
                let k = s.positions.len() as u32;
                s.vertex(pos + UP * h * 0.45, normal, c, u, v);
                if i > 0 && j > 0 {
                    s.quad(k - n - 2, k - 1, k, k - n - 1);
                }
            }
        }
    }

    // A single two-sided mesh per tussock. Both the editor and an instanced
    // field can share it without one draw call per blade or per seed head.
    fn tussock(&mut self, tags: &str) {
        let p = self.p;
        let variant = p["variant"].as_str().unwrap_or("natural");
        let h = self.h * if variant == "short" { 0.58 } else { 1. };
        let blades = num(p, "blades", 48.).round().clamp(4., 160.);
        let density = self.density * if variant == "lush" { 1.35 } else { 1. };
        let count = (blades * density * [1., 1., 0.34][self.lod])
            .ceil()
            .min(160.) as usize;
        if count == 0 {
            return;
        }
        let rows = [6, 3, 2][self.lod];
        let radius = num(p, "tuftWidth", 0.38).clamp(0.04, 1.5) * 0.5;
        let bend = num(p, "bend", 0.4).clamp(0., 1.);
        let spread = num(p, "spread", 0.62).clamp(0., 1.6);
        let lean = Vec3::new(
            self.profile.lean + if variant == "windswept" { 0.3 } else { 0. },
            0.,
            num(p, "leanZ", 0.),
        );
        let upright = tags.contains("upright") || tags.contains("needle-like");
        let arching = tags.contains("arching") || tags.contains("drooping");
        let plumes = tags.contains("plumes") || tags.contains("feathery") || variant == "seeded";
        let narrow = tags.contains("fine") || tags.contains("needle-like");
        let reach = radius * spread * (if upright { 1.05 } else { 1.55 });
        let width = (h * if narrow { 0.009 } else { 0.014 }).min(radius * 0.18)
            * [1., 1.16, 1.95][self.lod];
        let arch = bend
            * if upright {
                0.42
            } else if arching {
                1.32
            } else {
                1.
            };
        let phase = self.r.next() * TAU;
        let s = &mut self.m.foliage;
        if let Some(plan) = &mut self.plan {
            plan.grass(count, rows, UP + lean, bend, self.leaf * 0.65);
        } else {
            let vertices = count * (2 * rows + 1);
            s.positions.reserve(vertices);
            s.normals.reserve(vertices);
            s.colors.reserve(vertices);
            s.uv.reserve(vertices);
            s.indices.reserve(count * (2 * rows - 1) * 3);
        }

        // Inspired by upstream tussock.js: younger inner tillers stand tall,
        // older ones have wider roots, arch outwards and dry at the ends.
        for i in 0..count {
            let age = ((i as f32 + self.r.next()) / count as f32).sqrt();
            let a = phase + i as f32 * GOLD;
            let root = radial(a) * (radius * age * (0.18 + 0.15 * self.r.next()));
            let direction = radial(a + self.r.jitter() * 0.24);
            let side = direction.cross(UP);
            let twist = self.r.jitter() * 0.65;
            let blade_width = width * (0.65 + 0.64 * self.r.next());
            let rise = h * (0.74 + 0.26 * self.r.next()) * (1. - age * age * 0.47);
            let sag = rise * age * age * arch * 0.72;
            let extent = direction * reach * (0.09 + 0.91 * age) * (0.58 + 0.45 * self.r.next());
            let straw = if variant == "dry" {
                0.87
            } else {
                age.powi(4) * 0.68
            };
            let tint = self.leaf.lerp(self.tips, straw * 0.5)
                * (1. + self.profile.variation * self.r.jitter() * 0.4);
            let tip = tint
                .lerp(self.tips, 0.14 + 0.66 * straw)
                .lerp(self.profile.orange, self.profile.autumn);
            if let Some(plan) = &mut self.plan {
                plan.tiller([
                    root.extend(blade_width).to_array(),
                    [direction.x, direction.z, rise, sag],
                    tint.extend(twist).to_array(),
                    tip.extend(extent.length()).to_array(),
                ]);
                continue;
            }
            for j in 0..=rows {
                let t = j as f32 / rows as f32;
                // Quadratic bend starts almost vertically; the derivative
                // supplies the blade normal without sampling a second curve.
                let up = UP + lean;
                let center = root
                    + up * (rise * t - sag * t * t)
                    + extent * (t * (1. - bend) + bend * t * t);
                let tangent = up * (rise - 2. * sag * t) + extent * (1. - bend + 2. * bend * t);
                let across = (side + direction * (twist * t)).normalize_or(side);
                let normal = across.cross(tangent).normalize_or(UP);
                let c = tint.lerp(tip, t * t) * (0.34 + 0.82 * t);
                let k = s.positions.len() as u32;
                if j == rows {
                    s.vertex(center, normal, c, 0.5, 1.);
                    s.indices.extend([k - 2, k - 1, k]);
                } else {
                    let edge = across * blade_width * (1. - 0.76 * t * t);
                    s.vertex(center - edge, normal - across * 0.28, c * 0.91, 0., t);
                    s.vertex(center + edge, normal + across * 0.28, c, 1., t);
                    if j != 0 {
                        s.quad(k - 2, k - 1, k + 1, k);
                    }
                }
            }
        }

        if plumes {
            // Each flower stalk carries a pair of crossed tapered silhouettes.
            let heads = count.div_ceil(if variant == "seeded" { 5 } else { 9 });
            for i in 0..heads {
                let a = phase + i as f32 * GOLD;
                let d = radial(a);
                let side = d.cross(UP);
                let base = d * radius * self.r.next() * 0.19;
                let stem = (UP + lean) * h * (0.76 + 0.16 * self.r.next())
                    + d * reach * (0.15 + 0.27 * self.r.next());
                let top = base + stem;
                let c = self.tips * (0.79 + 0.29 * self.r.next());
                if let Some(plan) = &mut self.plan {
                    plan.plume(base, stem, d, c, h, width);
                    continue;
                }
                let k = s.positions.len() as u32;
                for sign in [-1., 1.] {
                    s.vertex(
                        base + side * width * sign * 0.24,
                        d,
                        self.leaf * 0.65,
                        0.5 + 0.5 * sign,
                        0.,
                    );
                }
                s.vertex(top, d, c, 0.5, 0.8);
                s.indices.extend([k, k + 1, k + 2]);
                let axis = stem * 0.21 + d * (0.06 * h * bend);
                for plane in [d, side] {
                    let mid = top + axis * 0.46;
                    let half = plane * h * 0.022;
                    let n = plane.cross(axis);
                    let k = s.positions.len() as u32;
                    s.vertex(top, n, c * 0.7, 0.5, 0.8);
                    s.vertex(mid + half, n, c, 1., 0.9);
                    s.vertex(top + axis, n, c * 1.23, 0.5, 1.);
                    s.vertex(mid - half, n, c, 0., 0.9);
                    s.quad(k, k + 1, k + 2, k + 3);
                }
            }
        }
    }

    // At a distance a small spray becomes a fan of two-triangle leaves.
    // Larger individual leaves compensate for the lower count at LOD 2.
    fn shrub_spray(&mut self, path: &[Vec3], count: f32, flowering: bool) {
        if self.density <= 0. {
            return;
        }
        if self.lod < 2 {
            self.spray(path, count, 1.52);
        } else {
            let n = (count * self.density * 0.17).ceil().min(10.) as usize;
            let phase = self.leaves.next() * TAU;
            let s = &mut self.m.foliage;
            for i in 0..n {
                let t = 0.08 + 0.92 * ((i as f32 + self.leaves.next()) / n as f32);
                let base = at(path, t);
                let d = radial(phase + GOLD * i as f32);
                let len = (self.size * 5.2).clamp(self.h * 0.12, self.h * 0.31)
                    * (1. + 0.22 * self.leaves.jitter());
                let tip = base
                    + (d + UP * (0.24 + self.leaves.jitter() * 0.59 - self.profile.droop)) * len;
                let half = d.cross(UP) * (len * (self.profile.width + 0.26));
                let middle = base.lerp(tip, 0.49) + UP * len * 0.13;
                let c = self
                    .leaf
                    .lerp(self.tips, t * self.leaves.next() * 0.34)
                    .lerp(self.profile.orange, self.profile.autumn)
                    * (0.85 + self.profile.variation * 0.31 * self.leaves.jitter());
                if let Some(plan) = &mut self.plan {
                    plan.fan(base, tip, half, c, middle.y);
                    continue;
                }
                let normal = half.cross(tip - base);
                let k = s.positions.len() as u32;
                if self.profile.textured {
                    s.vertex(base - half, normal, c * 0.55, 0., 0.);
                    s.vertex(base + half, normal, c * 0.55, 1., 0.);
                    s.vertex(tip + half, normal, c * 1.16, 1., 1.);
                    s.vertex(tip - half, normal, c * 1.16, 0., 1.);
                    s.quad(k, k + 1, k + 2, k + 3);
                    continue;
                }
                s.vertex(base, normal, c * 0.45, 0.5, 0.);
                s.vertex(middle + half, normal, c * 0.96, 1., 0.5);
                s.vertex(tip, normal, c * 1.32, 0.5, 1.);
                s.vertex(middle - half, normal, c * 0.82, 0., 0.5);
                s.quad(k, k + 1, k + 2, k + 3);
            }
        }
        if flowering && self.leaves.next() < 0.68 {
            let root = path[path.len() - 1];
            let petals = [6, 5, 3][self.lod];
            let phase = self.leaves.next() * TAU;
            let r = self.h * (0.027 + 0.017 * self.leaves.next());
            for i in 0..petals {
                let d = radial(phase + TAU * i as f32 / petals as f32);
                let q = d.cross(UP) * r * 0.36;
                let end = root + (d + UP * 0.53) * r;
                if let Some(plan) = &mut self.plan {
                    plan.petal(root, end, q, self.tips);
                    continue;
                }
                let s = &mut self.m.foliage;
                let k = s.positions.len() as u32;
                // Sample the opaque central blade for the flower petals.
                s.vertex(root, UP, self.tips * 0.69, 0.5, 0.48);
                s.vertex(end + q, UP, self.tips * 1.31, 0.53, 0.55);
                s.vertex(end - q, UP, self.tips, 0.47, 0.55);
                s.indices.extend([k, k + 1, k + 2]);
            }
        }
    }

    // Multiple canes rise from one collar, with the outer canes filling the
    // flanks of the bush. Wood and foliage keep independent RNG streams.
    fn shrub(&mut self, tags: &str) {
        let p = self.p;
        let h = self.h;
        let stems = num(p, "stems", 5.).round().clamp(2., 14.) as usize;
        let width = num(p, "shrubWidth", 1.).clamp(0.3, 2.);
        let lean = Vec3::new(self.profile.lean, 0., num(p, "leanZ", 0.));
        let lift = num(p, "lift", 0.64).clamp(0., 1.);
        let radius = num(p, "radius", h * 0.022).clamp(0.0001, h * 0.28);
        let bend = num(p, "bend", 0.46);
        let twist = num(p, "twist", 0.66);
        let start = num(p, "start", 0.09).clamp(0., 0.95);
        let branches = num(p, "branches", 18.).round().clamp(0., 80.) as usize;
        let forks = num(p, "forks", 6.).round().clamp(0., 14.) as usize;
        let habit = p["variant"].as_str().unwrap_or("natural");
        let low = matches!(habit, "prostrate" | "cushion") || tags.contains("prostrate");
        let hedge = habit == "hedge";
        let flower = self.shape == "bloom" && habit != "hedge";
        let scale = match habit {
            "compact" | "columnar" => 0.7,
            "spreading" | "fountain" => 1.23,
            _ => 1.,
        };
        let span = h * width * num(p, "spread", 0.6) * scale;
        let phase = self.r.next() * TAU;
        let outer = if low { 0.57 } else { 0.88 };
        let steps = [8, 5, 3][self.lod];
        for i in 0..stems {
            let u = (i as f32 + 0.25) / stems as f32;
            let a = phase + GOLD * i as f32 + self.r.jitter() * 0.18;
            let bearing = if hedge {
                radial(a) * Vec3::new(1.2, 1., 0.44)
            } else {
                radial(a)
            };
            let root = bearing * span * u.sqrt() * 0.13;
            let height = h
                * (outer - (1. - lift) * u * if hedge { 0.08 } else { 0.83 }
                    + self.r.jitter() * 0.048)
                    .max(0.10);
            let rise = (UP + lean) * height;
            let extension = bearing * span * u.sqrt() * 0.7;
            let cane = self.curve(
                root,
                rise + extension,
                UP * span * bend * u * 0.36 - extension * bend * 0.33,
                h * 0.027 * bend,
                steps,
            );
            let r = radius * (0.39 + 0.23 * self.r.next());
            self.limb(&cane, r, 1);
            self.shrub_spray(&cane, 32., flower);
            let count =
                (branches / stems + usize::from(i < branches % stems)).min([14, 8, 3][self.lod]);
            for j in 0..count {
                let f = start + (1. - start) * (j as f32 + 0.45) / count as f32;
                let base = at(&cane, f);
                let angle =
                    a + if j % 2 == 0 { 1. } else { -1. } * (1.21 + twist * self.r.jitter() * 0.61);
                let d = radial(angle);
                let mut out = d * span * (0.56 - 0.24 * f);
                if hedge {
                    out.z *= 0.38;
                }
                let rise = h * (0.12 + 0.16 * lift - 0.09 * u) * (1. - 0.54 * f);
                let branch = self.curve(
                    base,
                    out + (UP + lean) * rise,
                    UP * span * bend * 0.12,
                    h * 0.012,
                    [4, 3, 1][self.lod],
                );
                self.limb(&branch, r * (1. - f * 0.74) * 0.55, 2);
                self.shrub_spray(&branch, 21., flower);
                if self.lod < 2 {
                    let shoots = if self.lod == 0 {
                        forks
                    } else {
                        forks.div_ceil(2)
                    };
                    for k in 0..shoots {
                        let t = (k as f32 + 0.64) / shoots as f32;
                        let dir = radial(angle + if k % 2 == 0 { 1.1 } else { -1.1 });
                        let delta = dir * span * (0.25 - 0.14 * t)
                            + UP * h * (0.065 + 0.11 * self.r.next());
                        let twig = self.twig(at(&branch, t), delta, delta.length());
                        self.limb(&twig, r * 0.14, 3);
                        self.shrub_spray(&twig, 13., flower);
                    }
                }
            }
        }
    }

    fn small(&mut self, kind: &str) {
        let h = self.h;
        let spread = num(self.p, "spread", 0.6);
        self.bark = self.leaf;
        if kind == "cactus" {
            self.limb(
                &[Vec3::ZERO, UP * h * 0.63, UP * h * 0.94, UP * h],
                h * 0.088,
                4,
            );
            for i in 0..4 {
                let dir = radial(i as f32 * GOLD);
                let base = UP * h * (0.27 + i as f32 * 0.09);
                let arm = base + dir * h * 0.18;
                self.limb(
                    &[base, arm, arm + UP * h * 0.22, arm + UP * h * 0.31],
                    h * 0.06,
                    4,
                );
            }
            return;
        }
        let grass = matches!(kind, "marsh" | "shore" | "moss" | "crop");
        let blooms = matches!(
            kind,
            "flower" | "herb" | "fungus" | "ornamental" | "epiphyte"
        );
        for i in 0..if grass { 112 } else { 14 } {
            let dir = radial(GOLD * i as f32);
            let origin = dir * h * spread * self.r.next() * 0.29;
            let end = origin
                + UP * h * (0.52 + 0.48 * self.r.next())
                + dir * h * spread * self.r.next() * 0.54;
            let c = self.leaf.lerp(self.tips, self.r.next() * 0.43);
            if grass || kind == "succulent" {
                self.blade(
                    origin,
                    end - origin,
                    h * if grass { 0.014 } else { 0.13 },
                    c,
                    h * 0.6,
                );
            } else {
                let line = self.curve(origin, end - origin, UP * h * 0.08, h * 0.023, 7);
                self.limb(&line, h * if kind == "fungus" { 0.047 } else { 0.011 }, 1);
                if kind != "fungus" {
                    self.spray(&line, 12., 1.);
                }
                if blooms {
                    for j in 0..10 {
                        self.blade(
                            end,
                            radial(j as f32 * TAU / 10.) * h * 0.115
                                + UP * h * if kind == "fungus" { -0.09 } else { 0.04 },
                            h * 0.048,
                            self.tips,
                            h * 0.06,
                        );
                    }
                }
            }
        }
    }
}
pub fn generate(recipe: &Value, lod: u8) -> Model {
    stream(recipe, lod, None)
}

// Both output paths consume exactly the same random draws, including the
// independent foliage stream. Recording skips all per-instance tessellation.
pub(super) fn stream(recipe: &Value, lod: u8, mut plan: Option<&mut plan::Recorder>) -> Model {
    let item =
        preset_by_name(recipe["species"].as_str().unwrap_or_default()).unwrap_or(&catalog()[0]);
    // Natural specimens do not need a mutable copy of the recipe.
    let evaluated;
    let p = match recipe["habit"].as_str() {
        None | Some("natural") => recipe,
        _ => {
            evaluated = conditions::evaluate(recipe);
            &evaluated
        }
    };
    let h = num(p, "height", 10.).clamp(0.005, 150.);
    let seed = p["seed"].as_u64().unwrap_or(334) as u32;
    let lod = lod.min(2) as usize;
    let shape = p["shape"].as_str().unwrap_or("oval");
    let profile = LeafProfile::new(p, shape, lod);
    if let Some(plan) = &mut plan
        && item.kind != "grass"
    {
        plan.profile(
            profile.textured,
            profile.fold,
            profile.curl,
            profile.twist,
            item.kind == "shrub" && lod == 2,
            profile.rows.iter().map(|row| {
                [
                    row.margin.truncate().extend(row.t).to_array(),
                    row.vein.truncate().extend(row.span * row.lobe).to_array(),
                ]
            }),
        );
    }
    let mut b = Builder {
        profile,
        plan,
        tubes: std::array::from_fn(|_| None),
        reference: num(&item.recipe, "height", h),
        p,
        m: Model::default(),
        leaf: color(p, "leaf"),
        tips: color(p, "tips"),
        bark: color(p, "bark"),
        shape,
        lod,
        h,
        size: num(p, "leafSize", 0.2).clamp(0.001, 3.) * h * 0.167,
        density: num(p, "density", 1.).clamp(0., 4.),
        r: Random(seed),
        leaves: Random(seed ^ 98765),
    };
    match item.kind.as_str() {
        "rock" => b.rock(),
        "tree" | "bamboo" | "plantation" => b.tree(seed),
        "grass" => b.tussock(&item.search),
        "shrub" => b.shrub(&item.search),
        other => b.small(other),
    }
    conditions::finish(&mut b.m, p["habit"].as_str().unwrap_or_default(), h);
    b.m
}
#[test]
fn upstream_stream() {
    let mut r = Random(334);
    for expected in [0.5255628, 0.9329991, 0.48920274, 0.6472093] {
        assert!((r.next() - expected).abs() < 1e-6);
    }
}

#[test]
fn shading_preserves_layout_and_branch_stream() {
    let mut p = preset_by_name("English Oak").unwrap().recipe.clone();
    let summer = generate(&p, 2);
    p["autumn"] = 1.into();
    let autumn = generate(&p, 2);
    assert_eq!(summer.wood, autumn.wood);
    assert_eq!(summer.foliage.positions, autumn.foliage.positions);
    assert_eq!(summer.foliage.indices, autumn.foliage.indices);
    assert_ne!(summer.foliage.colors, autumn.foliage.colors);
    p["barkType"] = "paper".into();
    let paper = generate(&p, 2);
    assert_eq!(paper.wood.positions, autumn.wood.positions);
    assert_ne!(paper.wood.colors, autumn.wood.colors);
    assert_eq!(paper.foliage, autumn.foliage);
    p["density"] = 0.into();
    let bare = generate(&p, 2);
    assert!(bare.foliage.positions.is_empty());
    assert_eq!(paper.wood, bare.wood);
}

#[test]
fn grass_tuft_budget_and_controls() {
    let mut p = preset_by_name("Blue Fescue").unwrap().recipe.clone();
    let far = generate(&p, 2);
    assert_eq!(far, generate(&p, 2));
    assert!(far.wood.positions.is_empty());
    assert_eq!(far.triangles(), 51);
    let mid = generate(&p, 1);
    assert!(far.triangles() < mid.triangles() && mid.triangles() < generate(&p, 0).triangles());
    let plumes = generate(&preset_by_name("Pampas Grass").unwrap().recipe, 2);
    assert!(plumes.triangles() > far.triangles() && plumes.triangles() <= 70);
    p["tuftWidth"] = 1.into();
    let wide = generate(&p, 2);
    assert!(wide.bounds().1.x > far.bounds().1.x);
    p["bend"] = 0.into();
    assert_ne!(wide.foliage.positions, generate(&p, 2).foliage.positions);
    p["blades"] = 12.into();
    assert_eq!(generate(&p, 1).triangles(), 12 * 5);
    p["density"] = 0.into();
    assert_eq!(generate(&p, 0).triangles(), 0);
}

#[test]
fn shrub_lod_keeps_canes_and_limits_foliage() {
    let mut p = preset_by_name("Blue Blossom").unwrap().recipe.clone();
    let shrub = generate(&p, 2);
    assert!(!shrub.wood.positions.is_empty() && !shrub.foliage.positions.is_empty());
    assert!(shrub.triangles() <= 500);
    let mid = generate(&p, 1);
    assert!(shrub.triangles() < mid.triangles() && mid.triangles() < generate(&p, 0).triangles());
    p["density"] = 0.into();
    let bare = generate(&p, 2);
    assert_eq!(bare.wood, shrub.wood);
    assert!(bare.foliage.indices.is_empty());
    p["shrubWidth"] = 2.into();
    let wide = generate(&p, 2);
    assert!(wide.bounds().1.x > bare.bounds().1.x);
    p["stems"] = 2.into();
    assert!(generate(&p, 2).triangles() < wide.triangles());
}

#[test]
fn trunk_lean_z_offsets_the_crown() {
    let mut p = preset_by_name("English Oak").unwrap().recipe.clone();
    for key in ["density", "branches", "bend", "surfaceRoots"] {
        p[key] = 0.into();
    }
    let upright = generate(&p, 2);
    p["leanZ"] = 0.35.into();
    let leaning = generate(&p, 2);
    assert_eq!(upright.wood.indices, leaning.wood.indices);
    assert!(leaning.bounds().1.z > upright.bounds().1.z + 0.2 * num(&p, "height", 10.));
}

#[test]
fn trunk_sweep_closes_its_seam_and_shades_the_taper() {
    let mut p = preset_by_name("English Oak").unwrap().recipe.clone();
    for key in [
        "density",
        "branches",
        "bend",
        "lean",
        "leanZ",
        "surfaceRoots",
    ] {
        p[key] = 0.into();
    }
    let mut previous = 0;
    for lod in [2, 1, 0] {
        let wood = generate(&p, lod).wood;
        assert!(wood.indices.len() > previous);
        previous = wood.indices.len();
        let stride = wood.uv.iter().position(|uv| uv[0] == 1.).unwrap() + 1;
        assert!(wood.normals[0][1] > 0.1);
        for start in (0..wood.positions.len()).step_by(stride) {
            let end = start + stride - 1;
            assert_eq!(wood.positions[start], wood.positions[end]);
            assert_eq!(wood.normals[start], wood.normals[end]);
            assert_eq!(wood.uv[start][1], wood.uv[end][1]);
            if start > 0 {
                assert!(wood.uv[start][1] > wood.uv[start - stride][1]);
            }
        }
    }
}

#[test]
fn fine_oak_wood_budget() {
    let mut p = preset_by_name("English Oak").unwrap().recipe.clone();
    p["density"] = 0.into();
    let wood = generate(&p, 0).wood;
    assert!(wood.indices.len() / 3 < 95_000);
    assert!(wood.normals.iter().all(|&n| Vec3::from(n).is_normalized()));
}
