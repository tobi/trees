//! Seamless albedo multipliers for the trunk and branch UVs. Like TreeGen's
//! bark.js, grain and chip noise warp a periodic lattice before cutting grooves.
//! The underlying bark colour stays in the mesh, including graph-painted tints.
use crate::{num, preset_by_name};
use serde_json::Value;

pub const SIZE: usize = 256;
const _: () = assert!(SIZE.is_power_of_two());

/// Byte length of all levels preceding the specified square mip.
pub(crate) const fn mip_offset(side: usize) -> usize {
    (SIZE * SIZE - side * side) * 16 / 3
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Family {
    Furrow,
    Fibre,
    Plate,
    Diamond,
    Paper,
    Lenticel,
    Ring,
    Patch,
    Smooth,
    Fine,
}

/// Geometry and palette are deliberately absent from this key. Trees with
/// different seeds, colours, heights and detail levels can share a GPU tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bark {
    family: Family,
    detail: u8,
    ridges: u8,
    weather: u8,
    scale: u8,
}

// Signed lattice values. Periodic integer addresses keep all octaves seamless.
fn hash(x: i32, y: i32) -> f32 {
    let mut n =
        (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ 0x6d2b_79f5;
    n = (n ^ (n >> 16)).wrapping_mul(0x7feb_352d);
    n = (n ^ (n >> 15)).wrapping_mul(0x846c_a68b);
    ((n ^ (n >> 16)) >> 8) as f32 / 8_388_608. - 1.
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn noise(u: f32, v: f32, nx: i32, ny: i32) -> f32 {
    let x = u * nx as f32;
    let y = v * ny as f32;
    let sx = smooth(x - x.floor());
    let sy = smooth(y - y.floor());
    let i = (x.floor() as i32).rem_euclid(nx);
    let j = (y.floor() as i32).rem_euclid(ny);
    let row = |k| hash(i, k) * (1. - sx) + hash((i + 1) % nx, k) * sx;
    row(j) * (1. - sy) + row((j + 1) % ny) * sy
}

// Narrow, smooth cut following the nearest integer contour.
fn cut(t: f32, width: f32) -> f32 {
    smooth(1. - (t - t.round()).abs() / width)
}

impl Bark {
    pub fn from_recipe(p: &Value) -> Option<Self> {
        let species = preset_by_name(p["species"].as_str()?)?;
        if !matches!(
            species.kind.as_str(),
            "tree" | "shrub" | "plantation" | "bamboo"
        ) {
            return None;
        }
        let detail = num(p, "barkDetail", 0.7).clamp(0., 1.);
        if detail == 0. {
            return None;
        }
        let family = match p["barkType"]
            .as_str()
            .or_else(|| species.recipe["barkType"].as_str())
            .unwrap_or("smooth")
        {
            "furrowed" | "ironbark" | "box" => Family::Furrow,
            "fibrous" | "stringybark" | "shaggy" | "ribbon" | "rainbow" => Family::Fibre,
            "block" | "plate" | "scaly" | "cork" => Family::Plate,
            "reticulate" | "diamond" => Family::Diamond,
            "paper" | "scroll" => Family::Paper,
            "lenticel" | "satin" => Family::Lenticel,
            "ringed" => Family::Ring,
            "lace" | "spotted" | "mottled" | "scribbly" => Family::Patch,
            "fine" => Family::Fine,
            _ => Family::Smooth,
        };
        Some(Self {
            family,
            detail: (detail * 255.).round() as u8,
            ridges: (num(p, "ridges", 1.).clamp(0., 2.) * 120.).round() as u8,
            weather: (num(p, "weathering", 0.38).clamp(0., 1.) * 255.).round() as u8,
            scale: (num(p, "barkScale", 1.).clamp(0.25, 4.) * 32.).round() as u8,
        })
    }

    /// Shader inputs in family, detail, ridges, weathering and scale order.
    /// Family IDs 0 to 9 correspond to the pattern cases in `maps.wgsl`.
    pub fn parameters(&self) -> [f32; 5] {
        [
            self.family as u8 as f32,
            self.detail as f32 / 255.,
            self.ridges as f32 / 120.,
            self.weather as f32 / 255.,
            self.scale as f32 / 32.,
        ]
    }

    fn pixel(&self, u: f32, v: f32) -> [u8; 4] {
        let period = |n: f32| (n * self.scale as f32 / 32.).round().clamp(2., 80.) as i32;
        let drift = noise(u, v, 5, 5);
        let grain = noise(u, v, 17, 14);
        let chip = noise(u, v, 43, 59);
        let grit = noise(u, v, 107, 127);
        let x = u + 0.023 * drift + 0.011 * grain + 0.004 * chip + 0.0015 * grit;
        let y = v + 0.008 * grain + 0.003 * chip + 0.001 * grit;
        let fibre = noise(x, y, 73, 13);
        let face = noise(x, y, period(21.), period(9.));
        let across = x * period(15.) as f32;
        let along = y * period(19.) as f32;
        let crack = cut(across + 0.22 * face, 0.19);
        let split = cut(across * 2. + 0.5 * grain, 0.16) * smooth(0.35 + chip);
        let pores = cut(y * period(48.) as f32, 0.27) * smooth(0.09 + 1.8 * noise(x, y, 11, 48));
        let pattern = match self.family {
            Family::Furrow => 0.76 * crack + 0.41 * split + 0.20 * (0.5 - fibre) - 0.16 * face,
            Family::Fibre => 0.40 * crack + 0.34 * split + 0.31 * (0.64 - fibre),
            Family::Plate => {
                // Offset transverse fractures on adjacent strips.
                let offset = hash((across.floor() as i32).rem_euclid(period(15.)), 17);
                let cross = cut(along + offset + 0.21 * face, 0.20);
                0.63 * crack.max(cross) + 0.25 * split - 0.22 * face
            }
            Family::Diamond => {
                let a = cut(across + along, 0.22);
                let b = cut(across - along, 0.20);
                0.58 * a.max(b) + 0.22 * split - 0.11 * face
            }
            Family::Paper => 0.84 * pores + 0.38 * cut(along, 0.15) * smooth(chip + 0.38),
            Family::Lenticel => 0.65 * pores + 0.12 * grain,
            Family::Ring => 0.63 * cut(along, 0.2) + 0.27 * pores,
            Family::Patch => 0.37 * smooth(5. * (face + 0.31 * chip - 0.14)) + 0.16 * grain,
            Family::Smooth => 0.13 * drift + 0.13 * face + 0.22 * pores,
            Family::Fine => 0.23 * crack + 0.13 * split - 0.19 * fibre,
        };
        let weather = self.weather as f32 / 255.;
        let ridge = self.ridges as f32 / 120.;
        let wear = (0.07 + 0.13 * weather) * grit + 0.10 * chip + 0.10 * grain;
        let shade = 0.12 + wear + (0.45 + 0.55 * ridge) * pattern;
        let strength = self.detail as f32 / 255.;
        let tint = 0.05 * drift + 0.04 * fibre;
        let channel =
            |hue: f32| (255. * (1. - strength * (shade + hue).clamp(0., 0.93))).round() as u8;
        [channel(-tint), channel(0.), channel(tint), 255]
    }

    /// Row-major, opaque sRGB RGBA8 pixels. Use repeat addressing on both axes.
    pub fn rgba(&self) -> Vec<u8> {
        let mut pixels = Vec::with_capacity(SIZE * SIZE * 4);
        self.write_rgba(&mut pixels);
        pixels
    }

    fn write_rgba(&self, pixels: &mut Vec<u8>) {
        for row in 0..SIZE {
            for col in 0..SIZE {
                let coord = |i: usize| (i as f32 + 0.5) / SIZE as f32;
                pixels.extend_from_slice(&self.pixel(coord(col), coord(row)));
            }
        }
    }

    /// RGBA8 sRGB tile followed by each smaller mip through 1×1, without padding.
    /// RMS approximates linear-light averaging of these opaque sRGB samples.
    pub fn rgba_mips(&self) -> Vec<u8> {
        let mut pixels = Vec::with_capacity(mip_offset(1) + 4);
        self.write_rgba(&mut pixels);
        let mut side = SIZE;
        while side > 1 {
            let start = pixels.len() - 4 * side * side;
            for y in (0..side).step_by(2) {
                for x in (0..side).step_by(2) {
                    let i = start + 4 * (y * side + x);
                    for c in 0..3 {
                        let sum = [i, i + 4, i + side * 4, i + side * 4 + 4]
                            .into_iter()
                            .map(|j| f32::from(pixels[j + c]).powi(2))
                            .sum::<f32>();
                        pixels.push((sum * 0.25).sqrt().round() as u8);
                    }
                    pixels.push(255);
                }
            }
            side /= 2;
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bark_is_periodic_tinted_and_controlled_by_the_recipe() {
        let mut p = json!({"species":"English Oak"});
        let oak = Bark::from_recipe(&p).unwrap();
        let birch = Bark::from_recipe(&json!({"species":"Silver Birch"})).unwrap();
        assert_ne!(oak, birch);
        for tile in [oak, birch] {
            for i in 0..64 {
                let t = i as f32 / 64.;
                let close =
                    |a: [u8; 4], b: [u8; 4]| a.into_iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
                assert!(close(tile.pixel(0., t), tile.pixel(1., t)));
                assert!(close(tile.pixel(t, 0.), tile.pixel(t, 1.)));
            }
        }
        let pixels = oak.rgba();
        assert_eq!(pixels.len(), 4 * SIZE * SIZE);
        assert!(pixels.chunks_exact(4).any(|c| c[0] < 145 && c[3] == 255));
        p["barkDetail"] = 0.into();
        assert!(Bark::from_recipe(&p).is_none());
        assert!(Bark::from_recipe(&json!({"species":"Granite Boulder"})).is_none());
        assert!(Bark::from_recipe(&json!({"species":"Blue Fescue"})).is_none());
    }
}
