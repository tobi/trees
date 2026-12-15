//! Compact inputs for treegen_render's expand.wgsl. The seeded generator
//! records a centreline per limb and a seeded curve per tree shoot. Profiles
//! are shared across the entire plant. No GPU dependency or readback needed.
use crate::{HABITS, grow, growth, num, preset_by_name};
use bevy_math::Vec3;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Plan {
    /// Upload as a single read-only storage buffer of vec4<f32>.
    pub data: Vec<[f32; 4]>,
    pub vertices: u32,
    pub wood_vertices: u32,
    pub wood_indices: u32,
    pub leaf_indices: u32,
    /// Dispatch (workgroups, 1, 1), with 128 invocations per group.
    pub workgroups: u32,
    /// Conservative local-space bounds, including the origin.
    pub bounds: [Vec3; 2],
    /// Maximum distance from the vertical axis before graph deformation.
    /// Conservative under yaw, without combining unrelated X and Z extrema.
    pub radial: f32,
    /// A leaf near the front (+Z) of the crown, in local metres.
    pub leaf_focus: Option<Vec3>,
}

const HEADER: usize = 3;
const BLADE: usize = 4;
const SWEEP_LANES: u32 = 4;
// data[1].z contains the texture bit and a bit for seeded tree shoots.
// Grass reuses that word for a blade count, so check the mode first.
const SHOOTS: f32 = 2.;
const PALETTE: usize = 3;
const SHOOT: usize = 5;
const LEAVES_PER_OFFSET: usize = 4;
const LEAVES_PER_WORD: usize = 4 * LEAVES_PER_OFFSET;
const GROUP_SIZE: u32 = 128;
const GRASS: f32 = 2.;
const SNOW: f32 = 1.;
const MOSS: f32 = 2.;
const UPROOTED: f32 = 3.;

fn fallen(p: Vec3, [_, height, c, s]: [f32; 4]) -> Vec3 {
    Vec3::new(
        c * p.x - s * p.y,
        (s * p.x + c * p.y).max(height * 0.001),
        p.z,
    )
}

// A quadratic Bézier hull conservatively encloses each swept grass blade.
fn grass_curve(params: [f32; 4], blade: &[[f32; 4]]) -> (Vec3, Vec3) {
    let [x, y, z, bend] = params;
    let up = Vec3::new(x, y, z);
    let [dx, dz, rise, sag] = blade[1];
    let extent = Vec3::new(dx, 0., dz) * blade[3][3];
    (
        (up * rise + extent * (1. - bend)) * 0.5,
        up * (rise - sag) + extent,
    )
}

fn shoot_len(record: &[[f32; 4]]) -> usize {
    SHOOT + record[3][2] as usize + 1
}

// Evaluate just the centre of a leaf when inspecting the crown. The same
// Mulberry32 stream and interpolation run in expand.wgsl for the full mesh.
fn shoot_leaf(record: &[[f32; 4]], i: usize, droop: f32, textured: bool) -> (Vec3, Vec3, f32) {
    let [_, count, phase, length] = record[0];
    let [x, y, z, _] = record[1];
    let [lo, hi, steps, lod_scale] = record[3];
    let mut stream = grow::Random((lo as u32) | ((hi as u32) << 16));
    stream.skip_blades(i);
    let bud = (i as f32 + stream.next()) / count;
    let t = 0.16 + 0.84 * (1. - (1. - bud) * (1. - 0.27 * bud));
    let k = t.clamp(0., 1.) * steps;
    let j = (k as usize).min(steps as usize - 1);
    let point = |a: usize| Vec3::from_slice(&record[SHOOT + a]);
    let base = point(j).lerp(point(j + 1), k - j as f32);
    let d = grow::radial(phase + i as f32 * grow::GOLD)
        + Vec3::new(x, y, z) * (0.26 + 0.33 * t)
        + Vec3::Y * (stream.jitter() * 0.79 + 0.23 - droop);
    let len = length * (1. + stream.jitter() * 0.29) * (1.08 - 0.17 * t * t) * lod_scale;
    (
        base,
        d.normalize_or(Vec3::Y) * len,
        len * 0.61 * if textured { 0.66 } else { 1. },
    )
}

impl Plan {
    fn shoots(&self) -> impl Iterator<Item = &[[f32; 4]]> {
        let [_, count, rows, _] = self.data[0];
        let first =
            HEADER + 2 * rows as usize + PALETTE + (count as usize).div_ceil(LEAVES_PER_WORD);
        let mut data = &self.data[first..self.data[2][2] as usize];
        std::iter::from_fn(move || {
            if data.is_empty() {
                return None;
            }
            let (record, next) = data.split_at(shoot_len(data));
            data = next;
            Some(record)
        })
    }

    fn shoot_focus(&self, axis: Vec3, scale: f32, effect: [f32; 4]) -> Option<Vec3> {
        let droop = self.data[HEADER + 2 * self.data[0][2] as usize + 2][3];
        let textured = self.data[1][2] > SHOOTS;
        let mut best = f32::NEG_INFINITY;
        let mut result = None;
        let target = axis / 0.11;
        let score = |d: Vec3| d.dot(axis) - 0.055 * d.length_squared();
        let view = |p: Vec3| p * scale - Vec3::Y * 6.5;
        for record in self.shoots() {
            // The score falls quadratically with distance to target. Skip
            // shoots whose nearest possible leaf cannot improve the score.
            if effect[0] != UPROOTED {
                let points = &record[SHOOT..];
                let mut lo = Vec3::from_slice(&points[0]);
                let mut hi = lo;
                for point in &points[1..] {
                    let p = Vec3::from_slice(point);
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
                let pad = Vec3::splat(record[4][3]);
                if score(target.clamp(view(lo - pad), view(hi + pad))) + 0.0001 < best {
                    continue;
                }
            }
            for i in 0..record[0][1] as usize {
                let (base, delta, rise) = shoot_leaf(record, i, droop, textured);
                let pos = base + delta * 0.5 + Vec3::Y * (rise * 0.25);
                let pos = if effect[0] == UPROOTED {
                    fallen(pos, effect)
                } else {
                    pos
                };
                let d = score(view(pos));
                if d > best {
                    result = Some(pos);
                    best = d;
                }
            }
        }
        result
    }

    /// Pick a centre on the outer foliage facing the camera. Supply a unit
    /// vector towards the camera and the height before viewport scaling.
    /// The result is in model metres, matching the positions in the GPU buffer.
    pub fn focus(&self, axis: Vec3, height: f32) -> Option<Vec3> {
        let [_, count, rows, mode] = self.data[0];
        let (start, count) = if mode == GRASS {
            (HEADER, self.data[1][2] as usize)
        } else {
            (HEADER + 2 * rows as usize, count as usize)
        };
        let scale = 10. / height.clamp(0.005, 150.);
        let mut best = f32::NEG_INFINITY;
        let mut result = None;
        let effect = *self.data.last()?;
        if mode != GRASS && self.data[1][2] >= SHOOTS {
            return self.shoot_focus(axis, scale, effect);
        }
        for leaf in self.data[start..start + count * BLADE].chunks_exact(BLADE) {
            let [x, y, z, _] = leaf[0];
            let [dx, dy, dz, rise] = leaf[1];
            let base = Vec3::new(x, y, z);
            let delta = Vec3::new(dx, dy, dz);
            let pos = if mode == GRASS {
                let (control, tip) = grass_curve(self.data[2], leaf);
                base + control * 0.5 + tip * 0.25
            } else if leaf[3][3] == 0. {
                base + delta * 0.5 + Vec3::Y * (rise * 0.25)
            } else {
                base.lerp(delta, 0.5)
            };
            let pos = if effect[0] == UPROOTED {
                fallen(pos, effect)
            } else {
                pos
            };
            let d = pos * scale - Vec3::Y * 6.5;
            let score = d.dot(axis) - 0.055 * d.length_squared();
            if score > best {
                result = Some(pos);
                best = score;
            }
        }
        result
    }
}

/// Build from a resolved recipe, as for [crate::generate]. Fall back to CPU
/// for unsupported species, unknown habits or shader graphs.
pub fn build(recipe: &Value, lod: u8) -> Option<Plan> {
    let item = preset_by_name(recipe["species"].as_str()?)?;
    let habit = recipe["habit"].as_str().unwrap_or("natural");
    if !matches!(
        item.kind.as_str(),
        "tree" | "bamboo" | "plantation" | "shrub" | "grass"
    ) || (!recipe["shader"].is_null() && recipe["shader"] != false)
        || !HABITS.contains(&habit)
    {
        return None;
    }
    let grown;
    let p = if growth::age(recipe) > 0 {
        grown = growth::apply(recipe);
        &grown
    } else {
        recipe
    };
    let mut recorder = Recorder::default();
    let empty = grow::stream(p, lod, Some(&mut recorder));
    debug_assert!(empty.wood.positions.is_empty() && empty.foliage.positions.is_empty());
    // An empty grass clump has no buffers to allocate or dispatch.
    let height = num(p, "height", 10.).clamp(0.005, 150.);
    let effect = match habit {
        "snow" => SNOW,
        "moss" => MOSS,
        "uprooted" => UPROOTED,
        _ => 0.,
    };
    let (s, c) = (-1.32_f32).sin_cos();
    (!recorder.data.is_empty())
        .then(|| recorder.finish(num(recipe, "height", 10.), [effect, height, c, s]))
}

#[derive(Default)]
pub(super) struct Recorder {
    data: Vec<[f32; 4]>,
    tasks: Vec<[f32; 4]>,
    limbs: Vec<[f32; 4]>,
    patterns: Vec<[f32; 4]>,
    shoots: Vec<[f32; 4]>,
    shoot_blades: usize,
    blade_extent: f32,
    offsets: Vec<(u8, usize, usize)>,
    wood_vertices: u32,
    wood_indices: u32,
    petals: u32,
    bounds: [Vec3; 2],
    radial: f32,
}

impl Recorder {
    // Binary layout shared with expand.wgsl, in units of 16-byte words:
    // header[3], leaf profile[rows*2], leaves[count*4], sweep tasks, limbs,
    // bark profiles[2 words per angular sample]. Integer metadata is exact
    // in f32 because it addresses records, never the expanded leaf indices.
    pub fn profile(
        &mut self,
        textured: bool,
        fold: f32,
        curl: f32,
        twist: f32,
        flat: bool,
        rows: impl ExactSizeIterator<Item = [[f32; 4]; 2]>,
    ) {
        let crease = if textured { fold * 1.65 } else { 0.22 };
        self.data.extend([
            [0., 0., rows.len() as f32, if flat { 1. } else { 0. }],
            [0., 0., if textured { 1. } else { 0. }, crease],
            [curl, twist, 0., 0.],
        ]);
        self.data.extend(rows.flatten());
    }

    // Tree layout after the shared header and blade profile:
    // palette[3], offsets[ceil(leaves/16)], shoots[], tasks[], limbs[], patterns[].
    // Each selector addresses the first shoot for four consecutive blades.
    // The bounded scan in the shader never crosses more than three shoots.
    pub fn begin_shoots(&mut self, palette: [[f32; 4]; PALETTE], expected: usize, width: f32) {
        // Bound each actual profile row once. Width and fold depth are
        // perpendicular. A unit-length blade can deviate by at most 0.075
        // times its handedness (<= 1.17) beyond its programmed curl.
        let textured = self.data[1][2] != 0.;
        let curl = if textured {
            self.data[2][0].abs() + 0.09
        } else {
            0.
        };
        let rise = if textured { 0.66 * 0.61 } else { 0.61 };
        for row in self.data[HEADER..].chunks_exact(2) {
            let t = row[0][3];
            let cup = self.data[1][3] * (1.4 - t) + 0.055;
            let lateral = width * row[1][3] * (1. + cup * cup).sqrt();
            let offset = t + curl * t * t * t + rise * t * (1. - t) + lateral;
            self.blade_extent = self.blade_extent.max(offset);
        }
        self.data[1][2] += SHOOTS;
        self.data.extend(palette);
        self.shoots.reserve_exact((SHOOT + 5) * expected);
    }
    pub fn uses_shoots(&self) -> bool {
        self.data[0][3] != GRASS && self.data[1][2] >= SHOOTS
    }
    pub fn reserve(&mut self, blades: usize) {
        if self.uses_shoots() {
            self.data
                .reserve_exact(blades.div_ceil(LEAVES_PER_WORD) + self.shoots.capacity());
        } else {
            self.data.reserve_exact(blades * BLADE);
        }
    }

    pub fn shoot(&mut self, line: &[Vec3], count: usize, mut record: [[f32; 4]; SHOOT]) {
        let first = self.shoot_blades;
        let offset = self.shoots.len() as f32;
        self.shoot_blades += count;
        for i in first.div_ceil(LEAVES_PER_OFFSET)..self.shoot_blades.div_ceil(LEAVES_PER_OFFSET) {
            if i % 4 == 0 {
                self.data.push([offset; 4]);
            } else {
                self.data.last_mut().unwrap()[i % 4] = offset;
            }
        }
        record[0][0] = first as f32;
        let max_len = record[0][3].abs() * 1.29 * 1.08 * record[3][3];
        let pad = (max_len * self.blade_extent).max(1e-5);
        record[4][3] = max_len * 0.66;
        self.shoots.extend(record);
        // A blade's attachment lies on a chord between successive knots.
        // Enlarge the knot bounds by maximum reach, fold and lateral width.
        let steps = (line.len() - 1) as f32;
        for (i, &p) in line.iter().enumerate() {
            // A knot contributes to at most two chords. Length decreases
            // with t², so use the start of the earlier chord.
            let t = i.saturating_sub(1) as f32 / steps;
            self.include(p, p, pad * (1. - (0.17 / 1.08) * t * t));
            self.shoots.push(p.extend(0.).to_array());
        }
    }

    // Tussocks need just the header, then a four-word record per blade
    // followed by the same size record per flower stalk.
    pub fn grass(&mut self, count: usize, rows: usize, up: Vec3, bend: f32, stem: Vec3) {
        self.data.extend([
            [0., 0., rows as f32, GRASS],
            [stem.x, stem.y, count as f32, stem.z],
            up.extend(bend).to_array(),
        ]);
        self.reserve(count + count.div_ceil(5));
    }

    pub fn tiller(&mut self, blade: [[f32; 4]; 4]) {
        let [x, y, z, width] = blade[0];
        let base = Vec3::new(x, y, z);
        let (control, tip) = grass_curve(self.data[2], &blade);
        self.include(base, base + tip, width);
        self.include(base, base + control, width);
        self.data.extend(blade);
    }

    pub fn plume(&mut self, base: Vec3, stem: Vec3, d: Vec3, c: Vec3, h: f32, width: f32) {
        self.include(base, base + stem, stem.length() * 0.21 + h * 0.082 + width);
        self.data.extend([
            base.extend(width * 0.24).to_array(),
            stem.extend(0.).to_array(),
            d.extend(h).to_array(),
            c.extend(0.).to_array(),
        ]);
    }

    pub fn pattern(
        &mut self,
        level: u8,
        rings: usize,
        points: impl Iterator<Item = [[f32; 4]; 2]>,
    ) -> usize {
        if let Some(&(_, _, offset)) = self
            .offsets
            .iter()
            .find(|&&(l, n, _)| (l, n) == (level, rings))
        {
            return offset;
        }
        let offset = self.patterns.len();
        self.offsets.push((level, rings, offset));
        self.patterns.extend(points.flatten());
        offset
    }

    // A task is a group of four angular lanes. They share a read-only
    // sequence of centreline samples and emit disjoint vertices and triangles.
    // Limb payload: first task, stride, ring count, radius; tangent, circumference;
    // then a single xyz + taper word per ring. The initial tangent comes from
    // the original chord, which can differ from the first subdivided segment.
    pub fn sweep(
        &mut self,
        tangent: Vec3,
        radius: f32,
        stride: u32,
        profile: usize,
        points: impl ExactSizeIterator<Item = [f32; 4]>,
    ) {
        let rings = points.len() as u32;
        let sides = stride - 1;
        let task = [
            self.wood_vertices as f32,
            self.wood_indices as f32,
            profile as f32,
            self.limbs.len() as f32,
        ];
        self.limbs
            .push([self.tasks.len() as f32, stride as f32, rings as f32, radius]);
        self.limbs.push(
            tangent
                .extend((radius * std::f32::consts::TAU).max(0.001))
                .to_array(),
        );
        self.tasks.extend(std::iter::repeat_n(
            task,
            stride.div_ceil(SWEEP_LANES) as usize,
        ));
        for sample in points {
            let point = Vec3::from_slice(&sample);
            // Relief is bounded by 1 + .07 groove + .098 oval + .276 buttress.
            self.include(point, point, (radius * sample[3]).abs() * 1.5);
            self.limbs.push(sample);
        }
        self.wood_vertices += rings * stride;
        self.wood_indices += (rings - 1) * 6 * sides + 3 * (sides - 2);
    }

    fn include(&mut self, a: Vec3, b: Vec3, pad: f32) {
        let xz2 = |p: Vec3| p.x * p.x + p.z * p.z;
        let lo = a.min(b);
        let hi = a.max(b);
        let radial2 = xz2(a).max(xz2(b));
        self.bounds[0] = self.bounds[0].min(lo - Vec3::splat(pad));
        self.bounds[1] = self.bounds[1].max(hi + Vec3::splat(pad));
        self.radial = self.radial.max(radial2.sqrt() + pad);
    }

    pub fn blade(&mut self, base: Vec3, delta: Vec3, side: Vec3, c: Vec3, width: f32, rise: f32) {
        // A lobe is <= 1.28 widths, with a fold of at most 1.21 widths.
        let arc = if self.data[1][2] != 0. {
            delta.length() * (self.data[2][0].abs() + 0.09)
        } else {
            0.
        };
        self.include(
            base,
            base + delta,
            width.abs() * 2.03 + rise.abs() * 0.25 + arc,
        );
        self.data.extend([
            base.extend(width).to_array(),
            delta.extend(rise).to_array(),
            side.extend(self.petals as f32).to_array(),
            c.extend(0.).to_array(),
        ]);
    }

    pub fn fan(&mut self, base: Vec3, tip: Vec3, half: Vec3, c: Vec3, middle_y: f32) {
        self.include(
            base,
            tip,
            half.length() + (middle_y - base.lerp(tip, 0.49).y).abs(),
        );
        self.data.extend([
            base.extend(0.).to_array(),
            tip.extend(middle_y).to_array(),
            half.extend(self.petals as f32).to_array(),
            c.extend(1.).to_array(),
        ]);
    }

    pub fn petal(&mut self, root: Vec3, end: Vec3, half: Vec3, c: Vec3) {
        self.include(root, end, half.length());
        self.data.extend([
            root.extend(0.).to_array(),
            end.extend(0.).to_array(),
            half.extend(self.petals as f32).to_array(),
            c.extend(2.).to_array(),
        ]);
        self.petals += 1;
    }

    fn finish(mut self, height: f32, effect: [f32; 4]) -> Plan {
        let rows = self.data[0][2] as u32;
        let tasks = self.tasks.len() as u32;
        let wood_words = self.tasks.len() + self.limbs.len();
        let (leaves, leaf_vertices, leaf_indices) = if self.data[0][3] == GRASS {
            let leaves = ((self.data.len() - HEADER) / BLADE) as u32;
            let blades = self.data[1][2] as u32;
            let heads = leaves - blades;
            (
                leaves,
                blades * (2 * rows + 1) + heads * 11,
                blades * (2 * rows - 1) * 3 + heads * 15,
            )
        } else {
            let leaves = if self.uses_shoots() {
                self.data
                    .reserve_exact(self.shoots.len() + wood_words + self.patterns.len() + 1);
                self.data.append(&mut self.shoots);
                self.shoot_blades as u32
            } else {
                ((self.data.len() - HEADER - 2 * rows as usize) / BLADE) as u32
            };
            let (v, i) = if self.data[0][3] != 0. {
                (4, 6)
            } else {
                (3 * rows, 12 * (rows - 1))
            };
            self.data[1][0] = self.wood_vertices as f32;
            self.data[1][1] = self.wood_indices as f32;
            self.data[2][2] = self.data.len() as f32;
            self.data[2][3] = (self.data.len() + wood_words) as f32;
            (
                leaves,
                (leaves - self.petals) * v + self.petals * 3,
                (leaves - self.petals) * i + self.petals * 3,
            )
        };
        self.data[0][0] = tasks as f32;
        self.data[0][1] = leaves as f32;
        self.data
            .reserve_exact(wood_words + self.patterns.len() + 1);
        self.data.append(&mut self.tasks);
        self.data.append(&mut self.limbs);
        self.data.append(&mut self.patterns);
        // One trailing word for both layout variants. The CPU generator
        // applies these same effects after tessellation in conditions::finish.
        self.data.push(effect);
        if effect[0] == UPROOTED {
            let [lo, hi] = self.bounds;
            self.bounds = [Vec3::ZERO; 2];
            self.radial = 0.;
            for x in [lo.x, hi.x] {
                for y in [lo.y, hi.y] {
                    self.include(
                        fallen(Vec3::new(x, y, lo.z), effect),
                        fallen(Vec3::new(x, y, hi.z), effect),
                        effect[1] * 1e-6,
                    );
                }
            }
        } else if effect[0] != 0. {
            let pad = Vec3::splat(effect[1] * if effect[0] == SNOW { 0.0031 } else { 0.0018 });
            self.bounds[0] -= pad;
            self.bounds[1] += pad;
            self.radial += pad.x;
        }
        let lanes = SWEEP_LANES * tasks + leaves * if self.uses_shoots() { 1 } else { 4 };
        let mut plan = Plan {
            data: self.data,
            vertices: self.wood_vertices + leaf_vertices,
            wood_vertices: self.wood_vertices,
            wood_indices: self.wood_indices,
            leaf_indices,
            workgroups: lanes.div_ceil(GROUP_SIZE),
            bounds: self.bounds,
            radial: self.radial,
            leaf_focus: None,
        };
        plan.leaf_focus = plan.focus(Vec3::new(0., 0.514136, 0.857709), height);
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, resolve};
    use serde_json::json;

    fn check(p: &Value, lod: u8) -> Plan {
        let cpu = generate(p, lod);
        let plan = build(p, lod).unwrap();
        let wood = &cpu.wood;
        let leaves = &cpu.foliage;
        assert_eq!(plan.wood_vertices as usize, wood.positions.len());
        assert_eq!(plan.wood_indices as usize, wood.indices.len());
        assert_eq!(plan.leaf_indices as usize, leaves.indices.len());
        assert_eq!(
            plan.vertices as usize,
            wood.positions.len() + leaves.positions.len()
        );
        assert!(plan.data.len() * 16 < plan.vertices as usize * 32);
        let (lo, hi) = cpu.bounds();
        assert!(plan.bounds[0].cmple(lo).all());
        assert!(plan.bounds[1].cmpge(hi).all());
        for &[x, _, z] in wood.positions.iter().chain(&leaves.positions) {
            assert!(x.hypot(z) <= plan.radial);
        }
        assert_eq!(plan.leaf_focus.is_some(), !leaves.positions.is_empty());
        let [tasks, count, rows, mode] = plan.data[0];
        let seeded = mode != GRASS && plan.data[1][2] >= SHOOTS;
        let lanes = SWEEP_LANES * tasks as u32 + count as u32 * if seeded { 1 } else { 4 };
        assert_eq!(plan.workgroups, lanes.div_ceil(128));
        if mode == GRASS {
            let blades = plan.data[1][2] as usize;
            for i in 0..blades {
                let data = &plan.data[HEADER + i * BLADE..];
                let [x, y, z, _] = data[0];
                let (_, delta) = grass_curve(plan.data[2], data);
                let tip = (i + 1) * (2 * rows as usize + 1) - 1;
                let expected = Vec3::from(leaves.positions[tip]);
                assert!((Vec3::new(x, y, z) + delta).distance(expected) < 1e-5);
            }
            return plan;
        }
        let [_, _, task_start, pattern_start] = plan.data[2];
        let task_start = task_start as usize;
        let (work, paths) = plan.data[task_start..pattern_start as usize].split_at(tasks as usize);
        let mut vertices = 0;
        let mut indices = 0;
        let mut offset = 0;
        for (id, &[vertex, index, profile, base]) in work.iter().enumerate() {
            let path = &paths[base as usize..];
            let [first, stride, rings, radius] = path[0];
            let (stride, rings) = (stride as usize, rings as usize);
            let j0 = (id - first as usize) * SWEEP_LANES as usize;
            assert!(j0 < stride);
            let [tx, ty, tz, circumference] = path[1];
            let mut tangent = Vec3::new(tx, ty, tz);
            let mut axis = tangent.any_orthonormal_vector();
            let mut height = 0.;
            let points = &path[2..2 + rings];
            if j0 == 0 {
                assert_eq!(
                    (vertices, indices, offset),
                    (vertex as usize, index as usize, base as usize)
                );
                vertices += rings * stride;
                indices += (rings - 1) * (stride - 1) * 6 + (stride - 3) * 3;
                offset += rings + 2;
            }
            // Replay the same angular workgroup as the GPU, including
            // transport, taper, seam duplication and accumulated bark V.
            for i in 0..rings {
                let point = Vec3::from_slice(&points[i]);
                let prev = points[i.saturating_sub(1)];
                let next = points[(i + 1).min(rings - 1)];
                let delta = Vec3::from_slice(&next) - Vec3::from_slice(&prev);
                let dir = delta.normalize_or(tangent);
                let den = 1. + tangent.dot(dir);
                if den > 1e-5 {
                    axis -= (dir + tangent) * (axis.dot(dir) / den);
                }
                let other = dir.cross(axis).normalize_or(dir.any_orthonormal_vector());
                axis = other.cross(dir);
                tangent = dir;
                height += point.distance(Vec3::from_slice(&prev)) / circumference;
                let rad = radius * points[i][3];
                let slope = radius * (prev[3] - next[3]) / delta.length().max(1e-6);
                for j in j0..(j0 + SWEEP_LANES as usize).min(stride) {
                    let local = i * stride + j;
                    let k = vertex as usize + local;
                    let sample = pattern_start as usize + profile as usize + local * 2;
                    let [cos, sin, relief, gradient] = plan.data[sample];
                    let outward = axis * cos + other * sin;
                    let around = other * cos - axis * sin;
                    let normal = outward - around * gradient + dir * (slope * relief);
                    assert_eq!(
                        (point + outward * rad * relief).to_array(),
                        wood.positions[k]
                    );
                    assert_eq!(normal.normalize_or(Vec3::Y).to_array(), wood.normals[k]);
                    assert_eq!([plan.data[sample + 1][3], height], wood.uv[k]);
                }
            }
        }
        assert_eq!(
            (vertices, indices, offset),
            (wood.positions.len(), wood.indices.len(), paths.len())
        );
        if seeded {
            let mut blade = 0;
            let droop = plan.data[HEADER + 2 * rows as usize + 2][3];
            let textured = plan.data[1][2] > SHOOTS;
            for record in plan.shoots() {
                let n = record[0][1] as usize;
                assert_eq!(record[0][0] as usize, blade);
                for i in 0..n {
                    let (base, _, _) = shoot_leaf(record, i, droop, textured);
                    assert_eq!(
                        base.to_array(),
                        leaves.positions[blade * 3 * rows as usize + 1]
                    );
                    blade += 1;
                }
            }
            assert_eq!(blade, count as usize);
            return plan;
        }
        // The petiole or flower origin is an exact knot in each mesh. This
        // catches any drift in RNG consumption, petal offsets or leaf order.
        let mut vertex = 0;
        for blade in plan.data[HEADER + 2 * rows as usize..task_start].chunks_exact(BLADE) {
            let [x, y, z, _] = blade[0];
            let base = Vec3::new(x, y, z);
            let get = |i| Vec3::from(leaves.positions[i]);
            match blade[3][3] as u32 {
                0 => {
                    assert_eq!(base, get(vertex + 1));
                    vertex += 3 * rows as usize;
                }
                1 => {
                    let root = if plan.data[1][2] != 0. {
                        (get(vertex) + get(vertex + 1)) * 0.5
                    } else {
                        get(vertex)
                    };
                    assert!(base.distance(root) < 1e-5);
                    vertex += 4;
                }
                _ => {
                    assert_eq!(base, get(vertex));
                    vertex += 3;
                }
            }
        }
        assert_eq!(vertex, leaves.positions.len());
        plan
    }

    #[test]
    fn seeded_stream_matches_across_all_lods() {
        for species in [
            "English Oak",
            "Blue Spruce",
            "Blue Blossom",
            "Blue Fescue",
            "Pampas Grass",
        ] {
            let mut p = resolve(json!({"species":species, "branches":4, "forks":2,
                "surfaceRoots":0.2, "seed":947, "age":30, "density":0.93}))
            .unwrap();
            if species == "Blue Blossom" {
                p["shape"] = "bloom".into();
            }
            for lod in 0..=2 {
                let plan = check(&p, lod);
                assert_eq!(plan.data, build(&p, lod).unwrap().data);
            }
        }
    }

    #[test]
    fn seeded_shoot_lookups_cover_sparse_and_dense_crowns() {
        for density in [0.04, 0.25, 1.33, 4.] {
            let p = resolve(json!({"species":"English Oak", "branches":5, "forks":3,
                "density":density, "seed":4294967295u32, "leafWidth":1.5, "leafFold":0.5,
                "leafCurl":-0.5, "branchSketch":{"branches":[{"points":[[0.3,0.25,0.1]],"shoots":3}]}})).unwrap();
            let plan = check(&p, 1);
            let [_, count, rows, _] = plan.data[0];
            let table = HEADER + 2 * rows as usize + PALETTE;
            let first = table + (count as usize).div_ceil(LEAVES_PER_WORD);
            let mut best = f32::NEG_INFINITY;
            let mut expected = None;
            let height = num(&p, "height", 10.);
            let axis = Vec3::new(0.6, 0., -0.8);
            for i in 0..count as usize {
                let group = i / LEAVES_PER_OFFSET;
                let offset = plan.data[table + group / 4][group % 4] as usize;
                let mut record = &plan.data[first + offset..];
                for _ in 1..LEAVES_PER_OFFSET {
                    if i < (record[0][0] + record[0][1]) as usize {
                        break;
                    }
                    record = &record[shoot_len(record)..];
                }
                let local = i - record[0][0] as usize;
                assert!(local < record[0][1] as usize);
                let (base, delta, rise) = shoot_leaf(record, local, plan.data[table - 1][3], true);
                let pos = base + delta * 0.5 + Vec3::Y * (rise * 0.25);
                let d = pos * (10. / height) - Vec3::Y * 6.5;
                let score = d.dot(axis) - 0.055 * d.length_squared();
                if score > best {
                    best = score;
                    expected = Some(pos);
                }
            }
            assert_eq!(expected, plan.focus(axis, height));
        }
    }

    #[test]
    fn bare_branches_and_fallbacks() {
        let mut p = resolve(
            json!({"species":"English Oak", "habit":"winter", "branches":2,
            "branchSketch":{"branches":[{"points":[[0.1,0.1,0.3]],"shoots":1}]}}),
        )
        .unwrap();
        assert_eq!(check(&p, 0).leaf_indices, 0);
        for habit in ["snow", "moss", "uprooted"] {
            p["habit"] = habit.into();
            let plan = build(&p, 1).unwrap();
            let (lo, hi) = generate(&p, 1).bounds();
            assert!(plan.bounds[0].cmple(lo).all() && plan.bounds[1].cmpge(hi).all());
            let focus = plan.leaf_focus.unwrap();
            assert!(focus.cmpge(plan.bounds[0]).all() && focus.cmple(plan.bounds[1]).all());
        }
        p["habit"] = "unrecognised".into();
        assert!(build(&p, 1).is_none());
        assert!(build(&json!({"species":"English Oak", "shader":{}}), 1).is_none());
        assert!(build(&json!({"species":"Blue Fescue", "density":0}), 1).is_none());
        assert!(build(&json!({"species":"unknown"}), 1).is_none());
    }
}
