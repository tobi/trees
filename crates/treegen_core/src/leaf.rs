//! Procedural sRGB cutouts for curved leaf meshes. The petiole is at
//! (0.5, 0), the apex at (0.5, 1). Clamp both axes. Shape defaults and the
//! alpha threshold follow TreeGen's foliage.js and foliage-mips.js.
//! The texture modulates the mesh's own seasonal and graph-painted colours.
use crate::{num, preset_by_name};
pub use bevy_math::Vec2;
use bevy_math::vec2;
use serde_json::Value;
use std::f32::consts::PI;

pub const SIZE: usize = 256;
pub const CUTOFF: f32 = 0.43;
const MASK: u8 = (CUTOFF * 255.).ceil() as u8;
const SS: usize = 4;
const GRID: usize = SIZE * SS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Ellipse,
    Ovate,
    Birch,
    Round,
    Lance,
    Oak,
    PointedOak,
    Maple,
    Compound,
    Palmate,
    Needle,
    Pine,
    Scale,
}

/// Small cache key. Different tree seeds, ages and palettes can reuse one tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leaf {
    form: Form,
    width: u8,
    ribs: u8,
    teeth: u8,
    tooth_depth: u8,
    lobes: u8,
    depth: u8,
    veins: u8,
    vein_width: u8,
}

impl Leaf {
    pub fn from_recipe(p: &Value) -> Option<Self> {
        let species = preset_by_name(p["species"].as_str()?)?;
        if !matches!(species.kind.as_str(), "tree" | "shrub") || p["leafSource"] == "geometry" {
            return None;
        }
        let donor = p["leafSource"].as_str().and_then(preset_by_name);
        let shape = donor
            .and_then(|s| s.recipe["shape"].as_str())
            .or_else(|| p["shape"].as_str())
            .or_else(|| species.recipe["shape"].as_str())?;
        let name = donor.unwrap_or(species).name.as_str();
        use Form::*;
        // Width is a percentage of the length on either side of the midrib.
        let (form, width, ribs, teeth, lobes, depth) = match (shape, name) {
            ("oak", "Northern Red Oak" | "Turkey Oak" | "Pin Oak" | "Scarlet Oak") => {
                (PointedOak, 37, 5, 0, 5, 51)
            }
            ("oak", "White Oak") => (Oak, 33, 5, 0, 5, 49),
            ("oak", _) => (Oak, 35, 5, 0, 5, 44),
            ("maple", "Japanese Maple") => (Maple, 63, 7, 21, 7, 78),
            ("maple", "Sugar Maple") => (Maple, 60, 5, 10, 5, 52),
            ("maple", "American Sycamore") => (Maple, 61, 6, 13, 5, 34),
            ("maple", _) => (Maple, 54, 6, 18, 5, 47),
            ("star", _) => (Maple, 57, 5, 13, 5, 71),
            ("oval", "Silver Birch" | "Himalayan Birch" | "Lombardy") => (Birch, 40, 7, 19, 5, 0),
            ("oval", "European Hornbeam") => (Ovate, 30, 13, 30, 5, 0),
            ("oval", "European Beech") => (Ellipse, 36, 8, 8, 5, 0),
            ("oval", _) => (Ovate, 33, 8, 12, 5, 0),
            ("bloom", "Blue Blossom") => (Ellipse, 37, 6, 15, 5, 0),
            ("bloom" | "apple", _) => (Ovate, 31, 10, 25, 5, 0),
            ("round" | "redbud" | "seagrape", _) => (Round, 50, 7, 16, 5, 0),
            ("lance", "Weeping Willow") => (Lance, 10, 18, 33, 5, 0),
            ("lance" | "wattle" | "brush" | "rhododendron", _) => (Lance, 16, 15, 0, 5, 0),
            ("compound" | "raceme" | "silk" | "flame", _) => (Compound, 39, 5, 0, 5, 0),
            ("palmate" | "floss", _) => (Palmate, 52, 5, 0, 5, 0),
            ("needle", "Italian Cypress" | "Monterey Cypress") => (Scale, 24, 9, 0, 5, 0),
            ("needle", "Norway Spruce") => (Needle, 30, 16, 0, 5, 0),
            ("needle", "Douglas Fir") => (Needle, 28, 13, 0, 5, 0),
            ("needle", _) => (Needle, 30, 15, 0, 5, 0),
            ("pine", _) => (Pine, 23, 11, 0, 5, 0),
            ("scale", _) => (Scale, 26, 10, 0, 5, 0),
            ("magnolia" | "citrus" | "tulip" | "firebush", _) => (Ellipse, 29, 10, 0, 5, 0),
            _ => return None,
        };
        let value = |k: &str, default: u8, max: u8| {
            num(p, k, default as f32).round().clamp(0., max as f32) as u8
        };
        let ribs = match form {
            Compound => value("leafPairs", ribs, 10).max(2),
            Scale => value("scaleRows", ribs, 18).max(4),
            Oak | PointedOak => value("leafRibs", ribs, 8).max(3),
            _ => value("leafRibs", ribs, 24).max(3),
        };
        Some(Self {
            form,
            width,
            ribs,
            teeth: if p["margin"] == "entire" {
                0
            } else {
                value("leafTeeth", teeth, 64)
            },
            tooth_depth: (num(p, "toothDepth", 0.05).clamp(0., 0.2) * 1000.).round() as u8,
            lobes: value("leafLobes", lobes, 9).max(3) | 1,
            depth: (num(p, "lobeDepth", depth as f32 * 0.01).clamp(0., 0.9) * 100.).round() as u8,
            veins: (num(p, "veins", 0.65).clamp(0., 1.) * 255.).round() as u8,
            vein_width: (num(p, "veinWidth", 1.).clamp(0.1, 3.) * 64.).round() as u8,
        })
    }

    pub fn half_width(&self) -> f32 {
        self.width as f32 * 0.01
    }

    /// A transparent, straight-alpha tile. RGB extends beyond the silhouette to
    /// keep bilinear samples at the margin free of black or white fringes.
    pub fn rgba(&self) -> Vec<u8> {
        let (width, intensity) = self.venation();
        let mut tile = Tile::new(width);
        self.draw(&mut tile);
        tile.finish(intensity)
    }

    /// Stroke width multiplier and vein intensity for alternative rasterizers.
    pub fn venation(&self) -> (f32, f32) {
        (self.vein_width as f32 / 64., self.veins as f32 / 255.)
    }

    /// Replay the vector paths directly, without allocating or sampling a tile.
    pub fn draw(&self, tile: &mut impl LeafCanvas) {
        match self.form {
            Form::Oak | Form::PointedOak => self.oak(tile),
            Form::Maple => self.maple(tile),
            Form::Compound | Form::Palmate | Form::Pine | Form::Scale | Form::Needle => {
                self.spray(tile)
            }
            _ => self.simple(tile),
        }
    }

    /// Packed RGBA8 mips from 256×256 to 1×1, preserving alpha-test coverage.
    pub fn rgba_mips(&self) -> Vec<u8> {
        let mut data = self.rgba();
        data.reserve((SIZE * SIZE - 1) * 4 / 3);
        let coverage = data.chunks_exact(4).filter(|p| p[3] >= MASK).count();
        let mut n = SIZE;
        while n > 1 {
            let start = data.len() - 4 * n * n;
            for y in (0..n).step_by(2) {
                for x in (0..n).step_by(2) {
                    let i = start + 4 * (x + y * n);
                    let indices = [i, i + 4, i + 4 * n, i + 4 * n + 4];
                    let alpha = indices.iter().map(|j| u32::from(data[*j + 3])).sum::<u32>();
                    // Approximate sRGB to linear with the square. Weight by
                    // coverage so transparent margins do not discolour edges.
                    for c in 0..3 {
                        let sum = indices
                            .iter()
                            .map(|j| {
                                let a = if alpha == 0 {
                                    1
                                } else {
                                    u32::from(data[*j + 3])
                                };
                                a * u32::from(data[*j + c]).pow(2)
                            })
                            .sum::<u32>();
                        let divisor = if alpha == 0 { 4 } else { alpha };
                        data.push((sum as f32 / divisor as f32).sqrt().round() as u8);
                    }
                    data.push(((alpha + 2) / 4) as u8);
                }
            }
            // Always filter the uncorrected alpha before scaling its own mip.
            if n < SIZE {
                preserve(&mut data[start..start + 4 * n * n], coverage, n);
            }
            n /= 2;
        }
        let last = data.len() - 4;
        preserve(&mut data[last..], coverage, 1);
        data
    }

    fn simple(&self, tile: &mut impl LeafCanvas) {
        let base = match self.form {
            Form::Birch | Form::Round => 0.115,
            _ => 0.056,
        };
        let center = |t| vec2(0.5, base + (0.993 - base) * t);
        let teeth = self.teeth as f32;
        let depth = self.tooth_depth as f32 * 0.001;
        for sign in [-1., 1.] {
            let edge = |t: f32| {
                let sine = (t * PI).sin().max(0.);
                let factor = match self.form {
                    Form::Birch => (1. - (t - 0.335).abs() / if t < 0.335 { 0.335 } else { 0.665 })
                        .max(0.)
                        .powf(0.74),
                    Form::Round => sine.sqrt() * (1.1 - 0.25 * t),
                    Form::Ovate => sine.powf(0.68) * (1.17 - 0.39 * t),
                    Form::Lance => sine.powf(0.86),
                    _ => sine.powf(0.65),
                };
                let margin = 1. + 0.014 * (t * 19. + sign).sin() + 0.012 * (t * 31. - sign).sin();
                center(t) + vec2(sign * (0.47 * factor * margin).min(0.49), 0.)
            };
            let mut outline = vec![center(0.)];
            if teeth > 0. {
                for i in 0..self.teeth {
                    let f = i as f32;
                    let t = (f + 0.83) / teeth;
                    outline.push(edge(t) + vec2(0., depth * 0.055));
                    outline
                        .push(edge((f + 1.) / teeth).lerp(center((f + 1.) / teeth), depth * 1.6));
                }
            } else {
                outline.extend((1..=96).map(|i| edge(i as f32 / 96.)));
            }
            tile.fill(&outline);
            for i in 0..self.ribs {
                let t = (i as f32 + 0.64 + sign * 0.115) / self.ribs as f32;
                let end = edge(t);
                let start = center((t - 0.24 * (t * PI).sin() - 0.044).max(0.));
                tile.branch(start, end, 0.81);
            }
        }
        tile.stem();
    }

    fn oak(&self, tile: &mut impl LeafCanvas) {
        let pointed = self.form == Form::PointedOak;
        let lobes = self.ribs as f32;
        let gap = 0.742 / lobes;
        let depth = self.depth as f32 * 0.01;
        for sign in [-1., 1.] {
            let point = |x: f32, y| vec2(0.5 + sign * x, y);
            let mut outline = vec![point(0., 0.055)];
            for i in 0..self.ribs {
                let t = (i as f32 + 0.5) / lobes;
                let wave = (i as f32 * 3.61 + sign).sin();
                let y = 0.061 + 0.742 * t + gap * (0.089 * sign + 0.047 * wave);
                let envelope = ((t - 0.071) * PI).sin().max(0.).powf(0.68);
                let w = (0.14 + 0.33 * envelope + 0.021 * wave).min(0.481);
                let waist = if i + 1 == self.ribs {
                    0.105
                } else {
                    w * (1. - depth) * (1. - 0.11 * wave)
                };
                let sinus = point(waist, y + gap * 0.35);
                let tip = point(w, y + gap * if pointed { 0.29 } else { 0.16 });
                if pointed {
                    outline.extend([
                        point(w * 0.82, y - gap * 0.28),
                        point(w * 0.77, y - gap * 0.04),
                        tip,
                        point(w * 0.72, y + gap * 0.22),
                        point(w * 0.77, y + gap * 0.48),
                        sinus,
                    ]);
                } else {
                    let prev = *outline.last().unwrap();
                    let neck = point((prev.x - 0.5).abs(), prev.y + gap * 0.27);
                    arc(&mut outline, neck, point(w * 0.98, y - gap * 0.17), tip);
                    arc(
                        &mut outline,
                        point(w * 1.04, y + gap * 0.78),
                        point(w * 0.74, y + gap * 0.74),
                        sinus,
                    );
                }
                tile.branch(point(0., (y - 0.155 - 0.019 * wave).max(0.060)), tip, 1.16);
            }
            arc(
                &mut outline,
                point(0.178, 0.847),
                point(0.192, 0.993),
                point(0., 0.993),
            );
            outline.push(point(0., 0.055));
            tile.fill(&outline);
            tile.branch(point(0., 0.746), point(0.137, 0.925), 0.64);
        }
        tile.stem();
    }

    fn maple(&self, tile: &mut impl LeafCanvas) {
        // Each lobe has its own blade, shoulder teeth and radiating ribs.
        // Adjacent blades meet exactly at a sinus. Pulling the sinuses
        // inward produces the narrower seven-fingered Japanese maple.
        let n = self.lobes as i32 / 2;
        let origin = vec2(0.5, 0.123);
        let ray = |i: f32| {
            let t = i / n as f32;
            let a = t * if n >= 3 { 1.62 } else { 1.39 };
            let r = 1. - 0.195 * t.abs().powi(2);
            vec2(a.sin() * r * 0.56, a.cos() * r * 0.868)
        };
        let depth = self.depth as f32 * 0.01;
        for i in -n..=n {
            let axis = ray(i as f32);
            let tip = origin + axis;
            let mut outline = vec![origin];
            for side in [-1., 1.] {
                let edge = i as f32 + 0.5 * side;
                let basal = edge.abs() > n as f32;
                let sinus = if basal {
                    origin
                } else {
                    origin + ray(edge) * (1. - depth)
                };
                let start = sinus.lerp(tip, 0.22);
                let end = sinus.lerp(tip, 0.64);
                let width = if n >= 3 { 0.047 } else { 0.075 };
                let outward = side * vec2(axis.y, -axis.x * 1.48).normalize_or_zero();
                let shoulder = if basal { 1.25 } else { 0.83 };
                let profile = [
                    sinus,
                    start + outward * width * 0.39,
                    start.lerp(end, 0.3) + outward * width * shoulder,
                    start.lerp(end, 0.39) + outward * width * 0.45,
                    end + outward * width * 0.74,
                    end.lerp(tip, 0.09) + outward * width * 0.2,
                    tip,
                ];
                let mut half = vec![sinus];
                for pair in profile.windows(2) {
                    let a = pair[0];
                    let b = pair[1];
                    let steps = (a.distance(b) * self.teeth as f32).round().max(1.) as usize;
                    for j in 0..steps {
                        let t = j as f32 / steps as f32;
                        if self.teeth > 0 {
                            half.push(
                                a.lerp(b, t + 0.72 / steps as f32)
                                    + outward * (self.tooth_depth as f32 * 0.0002),
                            );
                        }
                        half.push(a.lerp(b, (j + 1) as f32 / steps as f32));
                    }
                }
                if side > 0. {
                    half.reverse();
                }
                outline.extend(half);
                for (t, target) in [
                    (0.12, profile[1]),
                    (0.24, profile[2]),
                    (0.47, profile[4]),
                    (0.70, end.lerp(tip, 0.61)),
                ] {
                    tile.branch(origin + axis * t, target, 0.77);
                }
            }
            tile.fill(&outline);
            tile.stroke(origin, tip, 1.67, 0.35, 1.);
        }
        tile.stem();
    }

    fn spray(&self, tile: &mut impl LeafCanvas) {
        let palm = self.form == Form::Palmate;
        let needles = matches!(self.form, Form::Pine | Form::Needle | Form::Scale);
        let pine = self.form == Form::Pine;
        let n = if palm { self.lobes / 2 } else { self.ribs };
        for side in [-1., 1.] {
            for j in 0..n {
                let t = (j as f32 + 0.45 + side * 0.14) / n as f32;
                let wave = (j as f32 * 9.3 + side * 4.9).sin();
                let reach = (0.414 + wave * 0.042) * (1. - t.powi(3) * 0.58);
                let (root, end, radius) = if palm {
                    let theta = 1.32 * (j as f32 + 1.) / n as f32;
                    let root = vec2(0.5, 0.104);
                    (
                        root,
                        root + vec2(side * theta.sin() * 0.49, theta.cos() * 0.82),
                        0.065,
                    )
                } else if needles {
                    let root = vec2(0.5, 0.042 + t * if pine { 0.69 } else { 0.83 });
                    let rise = if pine { 0.38 } else { 0.16 };
                    let tip = vec2(0.5 + side * reach, (root.y + rise + wave * 0.05).min(0.979));
                    (
                        root,
                        tip,
                        if self.form == Form::Scale {
                            0.049
                        } else if pine {
                            0.020
                        } else {
                            0.017
                        },
                    )
                } else {
                    let root = vec2(0.5, 0.07 + t * 0.672);
                    let tip = vec2(0.5 + side * reach, root.y + 0.16 + 0.047 * wave);
                    (root, tip, 0.315 / n as f32)
                };
                tile.leaflet(root, end, radius, needles, wave * 0.045);
            }
        }
        tile.leaflet(
            vec2(
                0.5,
                if palm {
                    0.104
                } else if needles {
                    0.805
                } else {
                    0.719
                },
            ),
            vec2(0.5, 0.994),
            if needles {
                0.028
            } else if palm {
                0.086
            } else {
                0.106
            },
            needles,
            0.,
        );
        tile.stem();
    }
}

fn arc(points: &mut Vec<Vec2>, a: Vec2, b: Vec2, c: Vec2) {
    let start = *points.last().unwrap();
    for i in 1..=14 {
        let t = i as f32 / 14.;
        let s = 1. - t;
        points.push(
            start * (s * s * s) + a * (3. * s * s * t) + b * (3. * s * t * t) + c * t * t * t,
        );
    }
}

struct Tile {
    // One bit for each of 4x4 subpixels. OR merges stems, leaflets and lobes.
    alpha: Vec<u16>,
    veins: Vec<f32>,
    relief: Vec<f32>,
    lines: Vec<Vec<usize>>,
    width: f32,
}

impl Tile {
    fn new(width: f32) -> Self {
        Self {
            alpha: vec![0; SIZE * SIZE],
            veins: vec![0.; SIZE * SIZE],
            relief: vec![0.; SIZE * SIZE],
            lines: vec![vec![]; GRID],
            width,
        }
    }
}

impl LeafCanvas for Tile {
    /// Even-odd filling at four times the resolution along each axis.
    fn fill(&mut self, polygon: &[Vec2]) {
        let mut lo = GRID;
        let mut hi = 0;
        let mut last = *polygon.last().unwrap() * GRID as f32;
        for &point in polygon {
            let next = point * GRID as f32;
            let (a, b) = if next.y < last.y {
                (next, last)
            } else {
                (last, next)
            };
            last = next;
            let start = ((a.y - 0.5).ceil() as usize).min(GRID);
            let end = ((b.y - 0.5).ceil() as usize).min(GRID);
            if start == end {
                continue;
            }
            let slope = (b.x - a.x) / (b.y - a.y);
            lo = lo.min(start);
            hi = hi.max(end);
            for y in start..end {
                let x = a.x + ((y as f32 + 0.5) - a.y) * slope;
                self.lines[y].push((x.round() as usize).min(GRID));
            }
        }
        for y in lo..hi {
            let line = &mut self.lines[y];
            line.sort_unstable();
            for span in line.chunks_exact(2) {
                let row = y / SS * SIZE;
                let offset = y % SS * SS;
                for x in span[0]..span[1] {
                    self.alpha[row + x / SS] |= 1u16 << (offset + x % SS);
                }
            }
            line.clear();
        }
    }

    // A tapered stroke contains a raised bright core with a softer, darker
    // shoulder. Subpixel branches fade instead of growing to a full pixel.
    fn stroke(&mut self, a: Vec2, b: Vec2, r0: f32, r1: f32, strength: f32) {
        let a = a * SIZE as f32;
        let b = b * SIZE as f32;
        let delta = b - a;
        let inv = 1. / delta.length_squared().max(0.001);
        let pad = Vec2::splat(r0 * self.width * 2. + 1.5);
        let low = (a.min(b) - pad).max(Vec2::ZERO).as_uvec2();
        let high = (a.max(b) + pad)
            .ceil()
            .min(Vec2::splat(SIZE as f32))
            .as_uvec2();
        for y in low.y..high.y {
            for x in low.x..high.x {
                let p = vec2(x as f32 + 0.5, y as f32 + 0.5) - a;
                let t = (p.dot(delta) * inv).clamp(0., 1.);
                let r = (r0 + (r1 - r0) * t) * self.width;
                let distance = (p - delta * t).length();
                let k = (y as usize) * SIZE + x as usize;
                let v = (r + 0.48 - distance).clamp(0., (2. * r).min(1.));
                let shade = (1. - distance / (2.3 * r + 0.6)).max(0.);
                self.veins[k] = self.veins[k].max(v * strength);
                self.relief[k] = self.relief[k].max(shade * strength);
            }
        }
    }
}

/// Canvas coordinates are normalized to the leaf tile. Fills use even-odd
/// winding within a path and union between paths. The tapered stroke radii
/// are in texels, before applying the width returned by [`Leaf::venation`].
pub trait LeafCanvas {
    fn fill(&mut self, polygon: &[Vec2]);
    fn stroke(&mut self, a: Vec2, b: Vec2, r0: f32, r1: f32, strength: f32);
}

impl<T: LeafCanvas> Details for T {}
trait Details: LeafCanvas {
    fn stem(&mut self) {
        self.fill(&[
            vec2(0.489, 0.),
            vec2(0.511, 0.),
            vec2(0.503, 0.895),
            vec2(0.497, 0.895),
        ]);
        self.stroke(vec2(0.5, 0.), vec2(0.5, 0.99), 2.31, 0.24, 1.);
    }

    fn branch(&mut self, a: Vec2, b: Vec2, r: f32) {
        let d = b - a;
        let bend = vec2(d.x * 0.064, -d.y * 0.061);
        let mut start = a;
        for j in 1..=7 {
            let t = j as f32 / 7.;
            let end = a + d * t + bend * (4. * t * (1. - t));
            let width = r * (1. - 0.69 * t);
            self.stroke(start, end, width + 0.09 * r, width, 0.93);
            if j < 7 {
                let dir = end - start;
                let side = vec2(-dir.y, dir.x) * (if j % 2 == 0 { 1. } else { -1. });
                self.stroke(end, end + dir * 1.18 + side * 1.47, r * 0.54, 0.18, 0.88);
                self.stroke(end, end + dir * 0.79 - side * 1.02, r * 0.41, 0.13, 0.67);
            }
            start = end;
        }
    }

    fn leaflet(&mut self, a: Vec2, b: Vec2, radius: f32, needle: bool, bend: f32) {
        let dir = b - a;
        let perpendicular = vec2(-dir.y, dir.x).normalize_or_zero();
        let center = |t: f32| a + dir * t + perpendicular * bend * (4. * t * (1. - t));
        let mut outline = vec![a];
        for s in [-1., 1.] {
            let mut prev = a;
            for i in 1..=18 {
                let t = i as f32 / 18.;
                let w = (PI * t)
                    .sin()
                    .max(0.)
                    .powf(if needle { 0.37 } else { 0.76 })
                    * radius;
                let p = center(t);
                if s < 0. {
                    let width = if needle { 0.59 } else { 0.92 };
                    self.stroke(
                        prev,
                        p,
                        width * (1. - t * 0.8),
                        width * (1. - t * 0.8),
                        0.95,
                    );
                    prev = p;
                }
                if !needle && i % 3 == 0 && i != 18 {
                    self.stroke(center(t - 0.15), p + perpendicular * s * w, 0.54, 0.2, 0.76);
                }
                let k = if s < 0. { t } else { 1. - t };
                outline.push(center(k) + perpendicular * s * w);
            }
        }
        self.fill(&outline);
    }
}

impl Tile {
    fn finish(self, veins: f32) -> Vec<u8> {
        let mut pixels = Vec::with_capacity(SIZE * SIZE * 4);
        for i in 0..SIZE * SIZE {
            let p = vec2((i % SIZE) as f32, (i / SIZE) as f32);
            let large = noise(p / 41.);
            let grain = noise(p / 8.);
            let speckle = hash(i as u32);
            let vein = self.veins[i] * veins;
            let shoulder = self.relief[i] * veins;
            // Restrained tint keeps bright leaf tips and autumn colour intact.
            let lum = 225. + 13. * large + 10. * grain + 6. * speckle + 84. * vein - 42. * shoulder;
            let warmth = 3.5 * grain + 3. * large + 3. * vein;
            let coverage = self.alpha[i].count_ones();
            let alpha = ((coverage * 255 + 8) / 16) as u8;
            pixels.extend_from_slice(&[
                (lum + warmth) as u8,
                lum as u8,
                (lum - warmth - 13. * vein) as u8,
                alpha,
            ]);
        }
        pixels
    }
}

fn hash(mut word: u32) -> f32 {
    word ^= word >> 16;
    word = word.wrapping_mul(0x7feb352d);
    word ^= word >> 15;
    word = word.wrapping_mul(0x846ca68b);
    ((word ^ (word >> 16)) >> 8) as f32 / 8388608. - 1.
}

fn noise(p: Vec2) -> f32 {
    let f = p.fract();
    let t = f * f * (3. - 2. * f);
    let i = p.x as u32 + (p.y as u32) * 373;
    let line = |k| hash(k) * (1. - t.x) + hash(k + 1) * t.x;
    line(i) * (1. - t.y) + line(i + 373) * t.y
}

fn preserve(level: &mut [u8], coverage: usize, n: usize) {
    // Find a cutoff in the unscaled alpha distribution that retains the
    // original covered area. A subpixel leaf must still reach the cutoff.
    let count = ((n * n * coverage + SIZE * SIZE / 2) / (SIZE * SIZE)).max(1);
    let mut hist = [0usize; 256];
    for pixel in level.chunks_exact(4) {
        hist[pixel[3] as usize] += 1;
    }
    let mut total = 0;
    let mut cutoff = MASK as usize;
    for i in (1..=255).rev() {
        total += hist[i];
        if total >= count {
            cutoff = if total - count > count - (total - hist[i]) && total != hist[i] {
                i + 1
            } else {
                i
            };
            break;
        }
    }
    // Rescale only the translucent portion. Keep the opaque midrib opaque.
    let low = MASK as f32 / cutoff as f32;
    let high = (255 - MASK) as f32 / (255 - cutoff).max(1) as f32;
    for p in level.chunks_exact_mut(4) {
        let alpha = p[3] as f32;
        p[3] = if p[3] == 255 {
            255
        } else if alpha < cutoff as f32 {
            (alpha * low).floor() as u8
        } else {
            (MASK as f32 + (alpha - cutoff as f32) * high).round() as u8
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shape_and_cutout_follow_species_and_overrides() {
        let leaf = |name: &str| Leaf::from_recipe(&json!({"species":name}));
        assert_eq!(leaf("English Oak").unwrap().form, Form::Oak);
        assert_eq!(leaf("Red Maple").unwrap().form, Form::Maple);
        assert_eq!(leaf("Japanese Maple").unwrap().lobes, 7);
        assert_eq!(leaf("Blue Spruce").unwrap().form, Form::Needle);
        assert_eq!(leaf("Blue Blossom").unwrap().form, Form::Ellipse);
        assert_eq!(leaf("Blue Fescue"), None);
        assert_eq!(leaf("Coconut Palm"), None);
        assert!(
            Leaf::from_recipe(&json!({"species":"English Oak","leafSource":"geometry"})).is_none()
        );
    }

    #[test]
    fn coverage_and_colour_survive_minification() {
        for name in [
            "English Oak",
            "Red Maple",
            "Japanese Maple",
            "Silver Birch",
            "Golden Ash",
            "Blue Spruce",
            "Scots Pine",
        ] {
            let leaf = Leaf::from_recipe(&json!({"species":name})).unwrap();
            let tile = leaf.rgba_mips();
            assert_eq!(tile.len(), (4 * SIZE * SIZE - 1) / 3 * 4);
            let base = &tile[..SIZE * SIZE * 4];
            assert_eq!(base, leaf.rgba());
            assert_eq!(base[3], 0);
            assert_eq!(base[4 * (SIZE / 2) + 3], 255);
            assert!(base.chunks_exact(4).any(|p| p[3] > 0 && p[3] < 255));
            assert!(base.chunks_exact(4).all(|p| p[0] > 100));
            let coverage = |b: &[u8]| {
                b.chunks_exact(4).filter(|p| p[3] >= MASK).count() as f32 * 4. / b.len() as f32
            };
            let full = coverage(base);
            assert!((0.18..0.92).contains(&full), "{name}: {full}");
            for n in [128, 64, 32, 16, 8] {
                let offset = (SIZE * SIZE - n * n) * 16 / 3;
                let actual = coverage(&tile[offset..offset + n * n * 4]);
                assert!(
                    (full - actual).abs() < 0.064,
                    "{name} {n}: {full}, {actual}"
                );
            }
            assert!(tile.last().copied().unwrap() >= MASK);
        }
    }
}
