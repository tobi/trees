//! Model-space light integration from TreeGen's src/shader/canopy.js.
//! X is contiguous, followed by Z and then Y, so sky rays need only two planes.
struct Grid {
    x: usize,
    y: usize,
    z: usize,
    plane: usize,
}

impl Grid {
    #[inline]
    fn index(&self, [x, y, z]: [f32; 3]) -> usize {
        x as usize + z as usize * self.x + y as usize * self.plane
    }

    #[inline]
    fn inside(&self, [x, y, z]: [f32; 3]) -> bool {
        x >= 0.
            && y >= 0.
            && z >= 0.
            && x < (self.x - 1) as f32
            && y < (self.y - 1) as f32
            && z < (self.z - 1) as f32
    }

    #[inline]
    fn sample(&self, data: &[f32], p: [f32; 3]) -> f32 {
        let i = self.index(p);
        let [x, y, z] = p.map(f32::fract);
        let row = |j: usize| data[j] * (1. - x) + data[j + 1] * x;
        let plane = |j: usize| row(j) * (1. - z) + row(j + self.x) * z;
        plane(i) * (1. - y) + plane(i + self.plane) * y
    }

    fn sky(&self, density: &[f32], light: &mut [f32], extinction: f32) {
        let mut columns = vec![0.; self.plane * 2];
        let mut total = 0.;
        for dz in -2isize..=2 {
            for dx in -2isize..=2 {
                if dz.abs() + dx.abs() > 2 {
                    continue;
                }
                let distance = ((1 + dx * dx + dz * dz) as f32).sqrt();
                let weight = 1. / distance;
                total += weight;
                columns.fill(0.);
                for y in (0..self.y).rev() {
                    let here = (y % 2) * self.plane;
                    let top = self.plane - here;
                    for z in 0..self.z {
                        let tz = z.wrapping_add_signed(dz);
                        for x in 0..self.x {
                            let tx = x.wrapping_add_signed(dx);
                            let j = x + z * self.x;
                            let i = y * self.plane + j;
                            let above = if tx < self.x && tz < self.z {
                                columns[top + tz * self.x + tx]
                            } else {
                                0.
                            };
                            let depth = density[i] * distance * extinction;
                            columns[here + j] = above + depth;
                            light[i] += weight * (-above - 0.5 * depth).exp();
                        }
                    }
                }
            }
        }
        for v in light {
            *v /= total;
        }
    }

    fn sun(&self, density: &[f32], light: &mut [f32], dir: [f32; 3], shade: f32, average: f32) {
        let limit = self.x.max(self.y).max(self.z) as f32;
        for (i, v) in light.iter_mut().enumerate() {
            // Only grid corners sampled by the final interpolation are needed.
            if *v == 0. {
                continue;
            }
            let x = (i % self.x) as f32;
            let y = (i / self.plane) as f32;
            let z = ((i % self.plane) / self.x) as f32;
            let mut d = 1.5;
            let mut occ = 0.;
            while d < limit {
                let p = [x + d * dir[0], y + d * dir[1], z + d * dir[2]];
                if !self.inside(p) {
                    break;
                }
                occ += self.sample(density, p);
                d += 1.9;
            }
            // Four cells of empty padding surround every occupied cell.
            let [nx, ny, nz] =
                [1, self.plane, self.x].map(|step| density[i - step] - density[i + step]);
            let facing = (nx * dir[0] + ny * dir[1] + nz * dir[2])
                / (nx * nx + ny * ny + nz * nz + average * average * 0.014).sqrt();
            *v = 0.07
                + 0.56 * (-shade * occ / average).exp()
                + 0.35 * facing
                + 0.13 * y / self.y as f32;
        }
    }
}

// Each blade has three vertices per row and a fresh UV grid from petiole to
// tip. On a cutout leaf both ends are full width, so its silhouette cannot be
// inferred from the mesh. Check every card to exclude mixed flowers and stems.
pub(crate) fn blade_stride(p: &[[f32; 3]], uv: &[[f32; 2]]) -> Option<usize> {
    if p.len() < 9 {
        return None;
    }
    if uv.len() == p.len() {
        for rows in [3, 5, 9] {
            let stride = rows * 3;
            if !uv.len().is_multiple_of(stride) {
                continue;
            }
            let first = &uv[..stride];
            // These are exact dyadic fractions at every supported detail.
            if first.chunks_exact(3).enumerate().all(|(i, row)| {
                let t = i as f32 / (rows - 1) as f32;
                row == [[0., t], [0.5, t], [1., t]]
            }) && uv.chunks_exact(stride).skip(1).all(|card| card == first)
            {
                return Some(stride);
            }
        }
    }
    // Older geometric blades can have arbitrary UVs. Both ends must taper
    // substantially relative to the middle of each individual blade.
    let width2 = |i: usize| {
        (0..3)
            .map(|axis| (p[i][axis] - p[i + 2][axis]).powi(2))
            .sum::<f32>()
    };
    [9usize, 15, 27].into_iter().find(|&stride| {
        p.len().is_multiple_of(stride)
            && (0..p.len()).step_by(stride).all(|start| {
                let mid = width2(start + (stride - 3) / 2);
                width2(start).max(width2(start + stride - 3)) < mid * 0.1
            })
    })
}

pub(crate) fn field(
    positions: &[[f32; 3]],
    settings: &super::Field,
    stride: Option<usize>,
) -> Vec<f32> {
    let super::Field {
        sky,
        dir,
        radius,
        strength,
        grouping,
    } = *settings;
    if positions.is_empty() || (sky && strength == 0.) {
        return vec![1.; positions.len()];
    }
    let mut min = positions[0];
    let mut max = min;
    for p in positions {
        for axis in 0..3 {
            if !p[axis].is_finite() {
                return vec![1.; positions.len()];
            }
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    let extent = [0usize, 1, 2].map(|i| max[i] - min[i]);
    let span = extent.into_iter().fold(0.01, f32::max);
    if !span.is_finite() || !radius.is_finite() {
        return vec![1.; positions.len()];
    }
    let scale = 1. / (span * radius.clamp(0.018, 0.16) * 0.55);
    let [x, y, z] = extent.map(|n| (n * scale).ceil() as usize + 10);
    let g = Grid {
        x,
        y,
        z,
        plane: x * z,
    };
    let local = |p: &[f32; 3]| [0usize, 1, 2].map(|i| (p[i] - min[i]) * scale + 4.5);
    let cell = |p: &[f32; 3]| g.index(local(p).map(f32::round));
    let mut density = vec![0f32; x * y * z];
    let mut light = vec![0f32; density.len()];
    for p in positions {
        density[cell(p)] += 1.;
    }
    for d in &mut density {
        *d = d.sqrt();
    }
    // Apply a separable binomial blur and reuse the scratch array for light.
    for step in [1, g.x, g.plane] {
        for i in step * 2..density.len() - step * 2 {
            light[i] = (density[i - step * 2]
                + 4. * density[i - step]
                + 6. * density[i]
                + 4. * density[i + step]
                + density[i + step * 2])
                / 16.;
        }
        std::mem::swap(&mut density, &mut light);
        light.fill(0.);
    }
    let average = (positions
        .iter()
        .map(|p| density[cell(p)] as f64)
        .sum::<f64>()
        / positions.len() as f64) as f32;
    if sky {
        g.sky(&density, &mut light, strength / average);
    } else {
        for p in positions {
            let i = g.index(local(p));
            for j in [i, i + x, i + g.plane, i + g.plane + x] {
                light[j] = 1.;
                light[j + 1] = 1.;
            }
        }
        g.sun(&density, &mut light, dir, strength, average);
    }
    let mut values: Vec<_> = positions
        .iter()
        .map(|p| g.sample(&light, local(p)).clamp(0., 1.))
        .collect();
    if grouping > 0.
        && let Some(stride) = stride
    {
        for blade in values.chunks_exact_mut(stride) {
            let mean = blade.iter().sum::<f32>() / stride as f32;
            for v in blade {
                *v += (mean - *v) * grouping.clamp(0., 1.);
            }
        }
    }
    values
}

#[test]
fn matches_canopy_js() {
    // Reference values from sunlight([], p, params, sky), with elevation 90°.
    let p = [
        [0., 0., 0.],
        [0., 1., 0.],
        [0., 0.5, 0.],
        [0.3, 1., 0.1],
        [0.4, 0.3, -0.05],
        [0.4, 0.4, 0.1],
    ];
    for (sky, expected) in [
        (
            true,
            [
                0.4596454, 0.5407375, 0.4953299, 0.4966065, 0.4743955, 0.5288415,
            ],
        ),
        (
            false,
            [
                0.0887124, 0.5530123, 0.2735558, 0.5265996, 0.4961991, 0.6122078,
            ],
        ),
    ] {
        let settings = super::Field {
            sky,
            dir: [0., 1., 0.],
            radius: 0.075,
            strength: 0.56,
            grouping: 0.,
        };
        let values = field(&p, &settings, None);
        for (actual, target) in values.into_iter().zip(expected) {
            assert!(
                (actual - target).abs() < 1e-5,
                "got {actual}, expected {target}"
            );
        }
    }
}
