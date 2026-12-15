//! Rasterise only when the viewport, selection or editable graph changes.
use super::*;
use crate::studio::ink::Ink;
use bevy::{
    asset::RenderAssetUsages,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
const GREEN: u32 = 0x187354;
const TEXT: u32 = 0x1d362e;
const MUTED: u32 = 0x64756e;
const WIRE: u32 = 0x9361c4;
const COLOUR: u32 = 0x059776;
const PAPER: u32 = 0xf5f8f6;
fn hue(color: bool) -> u32 {
    if color { COLOUR } else { WIRE }
}
fn shade(node: &Value, key: &str) -> u32 {
    let spec = &schema()[kind(node)]["params"][key]["value"];
    let v = node["params"][key]
        .as_str()
        .or_else(|| spec.as_str())
        .unwrap_or("#668878");
    u32::from_str_radix(v.trim_start_matches('#'), 16).unwrap_or(0x668878)
}
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let c = |i: u32| {
        let x = ((a >> i) & 255) as f32;
        let y = ((b >> i) & 255) as f32;
        ((x + (y - x) * t) as u32) << i
    };
    c(16) | c(8) | c(0)
}
fn draw_card(ink: &mut Ink, b: &Board, card: &Block, location: Vec2, selected: bool) {
    let z = b.zoom * b.dpi;
    let p = (location * b.zoom + b.pan) * b.dpi;
    let at = |x, y| p + Vec2::new(x, y) * z;
    let size = card.size * z;
    if (p + size).min_element() < -8. || p.x > b.size.x * b.dpi + 8. || p.y > b.size.y * b.dpi + 8.
    {
        return;
    }
    let node = &card.node;
    let k = kind(node);
    let desc = &schema()[k];
    let label = node["label"]
        .as_str()
        .or_else(|| desc["label"].as_str())
        .unwrap_or(k);
    let output = card.output.is_none();
    let (soft, accent) = match desc["category"].as_str().unwrap_or("") {
        "Output" => (0x195d48, 0xffffff),
        "Constants" => (0xfff2d9, 0xb8781d),
        "Inputs" => (0xe7efff, 0x4975b7),
        "Colour" => (0xe0f5ec, 0x158361),
        "Math" => (0xefeafa, 0x8c61b5),
        _ => (0xffebe4, 0xc7674f),
    };
    ink.rect(at(-1., 3.), size + Vec2::splat(2. * z), 12. * z, 0xdde5e1);
    if selected {
        ink.rect(at(-4., -4.), size + Vec2::splat(8. * z), 15. * z, 0xb9e4d1);
    }
    let border = if selected { GREEN } else { 0xc4d2cb };
    let stroke = if selected { 2. * z } else { z.max(1.) };
    ink.rect(p, size, 11. * z, border);
    ink.rect(
        p + Vec2::splat(stroke),
        size - Vec2::splat(2. * stroke),
        10. * z,
        0xffffff,
    );
    ink.rect(
        p + Vec2::splat(stroke),
        Vec2::new(size.x - 2. * stroke, 34. * z),
        9. * z,
        soft,
    );
    ink.rect(
        at(0., 22.) + Vec2::X * stroke,
        Vec2::new(size.x - 2. * stroke, 14. * z),
        0.,
        soft,
    );
    ink.circle(at(14., 18.), 3.5 * z, accent);
    ink.text(
        at(25., 9.5),
        13.8 * z,
        true,
        if output { 0xffffff } else { TEXT },
        label,
        137. * z,
    );
    let socket = |ink: &mut Ink, port: Option<Key>, ty: &str, connected: bool| {
        let point = p + card.socket(port) * z;
        let color = hue(ty == "color");
        let hot = b.hover
            == Some(Jack {
                index: card.i,
                port,
            });
        if hot {
            ink.circle(
                point,
                10. * z,
                if ty == "color" { 0xb2e5d3 } else { 0xe4d0fc },
            );
        }
        ink.circle(point, 7. * z, 0xffffff);
        ink.circle(point, if hot { 6.6 * z } else { 5.6 * z }, color);
        if !connected {
            ink.circle(point, 3.7 * z, 0xffffff);
        }
    };
    for (j, &name) in card.ports.iter().enumerate() {
        let ty = desc["inputs"][name].as_str().unwrap_or("");
        let connected = node["inputs"][name].is_string();
        let title = match name {
            "ao" => "AO".into(),
            "color" => "Colour".into(),
            other => layout::capital(other),
        };
        let y = TOP + STEP * j as f32;
        let inkcolor = if connected { TEXT } else { MUTED };
        ink.text(at(13., y + 3.), 13. * z, false, inkcolor, &title, 88. * z);
        if output && connected {
            let source = node["inputs"][name].as_str().unwrap_or("");
            ink.text(at(99., y + 3.5), 12. * z, false, GREEN, source, 61. * z);
        }
        socket(ink, Some(name), ty, connected);
    }
    if let Some(ty) = card.output {
        if k == "ramp" || k == "color" {
            let a = shade(node, if k == "ramp" { "shadows" } else { "color" });
            let mid = if k == "ramp" {
                shade(node, "midtones")
            } else {
                a
            };
            let end = if k == "ramp" {
                shade(node, "lights")
            } else {
                a
            };
            let begin = if k == "ramp" { 48. } else { 13. };
            let split = num(&node["params"], "midpoint", 0.5).clamp(0.01, 0.99);
            for j in 0..86 {
                let t = j as f32 / 85.;
                let col = if t < split {
                    mix(a, mid, t / split)
                } else {
                    mix(mid, end, (t - split) / (1. - split))
                };
                let w = (WIDTH - begin - 14.) / 86.;
                ink.rect(
                    at(begin + w * j as f32, TOP + 2.),
                    Vec2::new(w * z + 0.8, 19. * z),
                    0.,
                    col,
                );
            }
        } else if card.ports.is_empty() {
            let value = if let Some((name, v)) = node["params"]
                .as_object()
                .and_then(|p| p.iter().find(|(_, v)| v.is_number()))
            {
                let n = v.as_f64().unwrap_or(0.);
                let nice = if n.fract() == 0. {
                    format!("{n:.0}")
                } else {
                    format!("{n:.2}")
                };
                if k == "value" {
                    nice
                } else {
                    format!("{}  {nice}", layout::capital(name))
                }
            } else {
                card.id.clone()
            };
            ink.text(at(13., TOP + 3.), 13. * z, false, TEXT, &value, 92. * z);
        }
        if k != "color" && k != "ramp" {
            let (tag, color) = if ty == "color" {
                ("RGB", COLOUR)
            } else {
                ("Value", WIRE)
            };
            ink.text(at(116., TOP + 4.), 12. * z, true, color, tag, 44. * z);
        }
        socket(ink, None, ty, true);
    }
}
pub(super) fn draw(
    mut board: ResMut<Board>,
    mut images: ResMut<Assets<Image>>,
    nodes: Query<(&Block, &Position)>,
    wires: Query<&Wire>,
) {
    let b = &mut *board;
    if b.stage == "" || !b.dirty {
        return;
    }
    b.dirty = false;
    let pixels = (b.size * b.dpi).round().max(Vec2::ONE).as_uvec2();
    let mut ink = Ink::new(pixels.x, pixels.y, PAPER);
    let step = (22. * b.zoom).clamp(13., 42.) * b.dpi;
    let offset = (b.pan * b.dpi).rem_euclid(Vec2::splat(step));
    for y in 0..=(pixels.y as f32 / step) as u32 {
        for x in 0..=(pixels.x as f32 / step) as u32 {
            ink.circle(
                offset + Vec2::new(x as f32, y as f32) * step,
                1.05 * b.dpi,
                0xcad7cf,
            );
        }
    }
    let map = |v: Vec2| (v * b.zoom + b.pan) * b.dpi;
    for wire in &wires {
        let (Ok((a, x)), Ok((c, y))) = (nodes.get(wire.from), nodes.get(wire.to)) else {
            continue;
        };
        let from = map(x.0 + a.socket(None));
        let to = map(y.0 + c.socket(Some(wire.port)));
        let highlight = b.focus == Some(a.i) || b.focus == Some(c.i);
        let color = hue(a.output == Some("color"));
        ink.wire(
            from,
            to,
            if highlight { 3.1 * b.dpi } else { 2.35 * b.dpi },
            if highlight {
                color
            } else {
                mix(color, 0xffffff, 0.18)
            },
        );
    }
    if let Some(Motion::Wire(j, _)) = b.motion
        && let Some((n, p)) = nodes.iter().find(|(n, _)| n.i == j.index)
    {
        let fixed = map(p.0 + n.socket(j.port));
        let end = b.pointer * b.dpi;
        let (a, c) = if j.port.is_some() {
            (end, fixed)
        } else {
            (fixed, end)
        };
        ink.wire(a, c, 3. * b.dpi, GREEN);
        ink.circle(end, 6. * b.dpi, GREEN);
    }
    let mut ordered: Vec<_> = nodes.iter().collect();
    ordered.sort_by_key(|(n, _)| (Some(n.i) == b.focus, n.i));
    for (n, p) in ordered {
        draw_card(&mut ink, b, n, p.0, Some(n.i) == b.focus);
    }
    let texture = Image::new(
        Extent3d {
            width: pixels.x,
            height: pixels.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        ink.rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    if let Some(image) = images.get_mut(&b.image) {
        *image = texture;
    }
}
