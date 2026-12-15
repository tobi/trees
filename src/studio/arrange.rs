//! Layout in unscaled graph coordinates. The editor applies saved positions and
//! the viewport transform separately, so arranging a graph is deterministic.
use super::*;

pub const WIDTH: f32 = 170.;
pub const TOP: f32 = 46.;
pub const STEP: f32 = 23.;
const GAP_X: f32 = 48.;
const GAP_Y: f32 = 24.;
const MARGIN: f32 = 20.;

/// Follow the shader's socket order, rather than JSON object key ordering.
pub fn ports(kind: &str, stage: &str) -> Vec<&'static str> {
    let order: &[&str] = match kind {
        "surface" => &[
            "albedo",
            "roughness",
            "relief",
            "normal",
            "metallic",
            "ao",
            "height",
            "opacity",
        ],
        "vertex" => &["tint", "bend", "sweep", "twist", "spread", "blade"],
        "rgb" => &["red", "green", "blue"],
        _ => &["a", "b", "mask", "x", "y", "color"],
    };
    let Some(inputs) = treegen_nodes::schema()[kind]["inputs"].as_object() else {
        return Vec::new();
    };
    let mut names: Vec<_> = inputs
        .keys()
        .map(String::as_str)
        .filter(|k| stage != "bark" || *k != "opacity")
        .collect();
    names.sort_by_key(|name| order.iter().position(|k| k == name).unwrap_or(usize::MAX));
    names
}

pub fn height(kind: &str, stage: &str) -> f32 {
    TOP + ports(kind, stage).len().max(1) as f32 * STEP + 14.
}

#[derive(Default)]
struct Card {
    inputs: Vec<(usize, f32)>, // source index and vertical offset to the input socket
    consumers: Vec<(usize, f32)>,
    h: f32,
    rank: usize, // longest path to a sink
    y: f32,
}

// Project preferred positions onto the nonoverlap constraints in one layer.
// Subtracting the cumulative height turns this into isotonic regression:
// merge adjacent runs when their weighted means are out of order.
fn align(layer: &[usize], cards: &mut [Card], both_sides: bool) {
    struct Run {
        end: usize,
        weight: f32,
        sum: f32,
    }
    let mut runs: Vec<Run> = Vec::with_capacity(layer.len());
    let mut floor = 0.;
    for (row, &index) in layer.iter().enumerate() {
        let c = &cards[index];
        let mut sum = 0.;
        let mut weight = 0.;
        for &(dst, offset) in &c.consumers {
            sum += cards[dst].y + offset;
            weight += 1.;
        }
        if both_sides {
            for &(src, offset) in &c.inputs {
                sum += cards[src].y - offset;
                weight += 1.;
            }
        }
        if weight == 0. {
            weight = 1.;
            sum = c.y;
        }
        let mut run = Run {
            end: row + 1,
            weight,
            sum: sum - floor * weight,
        };
        while let Some(prev) = runs.last() {
            if prev.sum * run.weight <= run.sum * prev.weight {
                break;
            }
            run.sum += prev.sum;
            run.weight += prev.weight;
            runs.pop();
        }
        runs.push(run);
        floor += c.h + GAP_Y;
    }
    let mut start = 0;
    floor = 0.;
    for run in runs {
        let top = run.sum / run.weight;
        for &index in &layer[start..run.end] {
            cards[index].y = top + floor;
            floor += cards[index].h + GAP_Y;
        }
        start = run.end;
    }
}

// Long wires skip one or more columns. Leave a lane through each skipped
// column so a direct connection does not disappear under an intermediate card.
fn clear_lanes(layers: &[Vec<usize>], cards: &mut [Card]) {
    for (rank, layer) in layers.iter().enumerate() {
        for &source in layer {
            for index in 0..cards[source].consumers.len() {
                let (dest, dy) = cards[source].consumers[index];
                let end = cards[dest].rank;
                for (r, column) in layers.iter().enumerate().take(rank).skip(end + 1) {
                    let t = (rank - r) as f32 / (rank - end) as f32;
                    let wire =
                        cards[source].y * (1. - t) + (cards[dest].y + dy) * t + TOP + STEP / 2.;
                    let split = column.partition_point(|&i| cards[i].y + cards[i].h / 2. < wire);
                    let mut ceiling = wire - GAP_Y / 2.;
                    for &i in column[..split].iter().rev() {
                        cards[i].y = cards[i].y.min(ceiling - cards[i].h);
                        ceiling = cards[i].y - GAP_Y;
                    }
                    let mut floor = wire + GAP_Y / 2.;
                    for &i in &column[split..] {
                        cards[i].y = cards[i].y.max(floor);
                        floor = cards[i].y + cards[i].h + GAP_Y;
                    }
                }
            }
        }
    }
}

fn component(indices: &[usize], cards: &mut [Card], out: &mut [Vec2]) -> Vec2 {
    // Reverse Kahn pass. All consumers precede a source regardless of the
    // declaration order. A partially edited cycle stays in bounded columns.
    let mut pending = vec![0; cards.len()];
    let mut order = Vec::new();
    for &i in indices {
        pending[i] = cards[i].consumers.len();
        if pending[i] == 0 {
            order.push(i);
        }
    }
    let mut cursor = 0;
    while cursor < order.len() {
        let i = order[cursor];
        cursor += 1;
        for n in 0..cards[i].inputs.len() {
            let src = cards[i].inputs[n].0;
            cards[src].rank = cards[src].rank.max(cards[i].rank + 1);
            pending[src] -= 1;
            if pending[src] == 0 {
                order.push(src);
            }
        }
    }
    let last = indices.iter().map(|&i| cards[i].rank).max().unwrap_or(0);
    let mut layers = vec![vec![]; last + 1];
    for &i in indices {
        layers[cards[i].rank].push(i);
    }
    // A shared branch belongs between its consumers. Sort on the receiving
    // socket, not the card centre, to preserve the order of adjacent wires.
    for layer in &mut layers {
        layer.sort_by(|&a, &b| {
            let target = |i: usize| {
                let destinations = &cards[i].consumers;
                destinations
                    .iter()
                    .map(|&(j, dy)| cards[j].y + dy)
                    .sum::<f32>()
                    / destinations.len().max(1) as f32
            };
            target(a).total_cmp(&target(b))
        });
        align(layer, cards, false);
    }
    // Alternate sweeps to shorten bends without disturbing the ordering.
    for _ in 0..4 {
        for layer in layers.iter().rev().chain(layers.iter()) {
            align(layer, cards, true);
        }
    }
    clear_lanes(&layers, cards);
    let top = indices
        .iter()
        .map(|&i| cards[i].y)
        .fold(f32::INFINITY, f32::min);
    let mut bottom = 0.0_f32;
    for layer in layers {
        let mut floor = 0.0_f32;
        for i in layer {
            let card = &cards[i];
            let y = (card.y - top).round().max(floor);
            out[i] = Vec2::new((last - card.rank) as f32 * (WIDTH + GAP_X), y);
            bottom = bottom.max(y + card.h);
            floor = y + card.h + GAP_Y;
        }
    }
    Vec2::new(last as f32 * (WIDTH + GAP_X) + WIDTH, bottom)
}

/// Local top-left corner of each card in the original recipe order.
pub fn layout(nodes: &[Value], stage: &str) -> Vec<Vec2> {
    let ids: std::collections::BTreeMap<_, _> = nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some((n["id"].as_str()?, i)))
        .collect();
    let mut cards: Vec<_> = (0..nodes.len()).map(|_| Card::default()).collect();
    let mut sink = None;
    for (i, n) in nodes.iter().enumerate() {
        let kind = n["type"].as_str().unwrap_or_default();
        if matches!(kind, "surface" | "vertex") {
            sink = Some(i);
        }
        let sockets = ports(kind, stage);
        cards[i].h = TOP + sockets.len().max(1) as f32 * STEP + 14.;
        for (row, key) in sockets.iter().enumerate() {
            let Some(id) = n["inputs"][*key].as_str() else {
                continue;
            };
            let name = match id.split_once(':') {
                Some((prefix, name)) if prefix == stage => name,
                Some(_) => continue,
                None => id,
            };
            if let Some(&src) = ids.get(name) {
                let offset = row as f32 * STEP;
                cards[i].inputs.push((src, offset));
                cards[src].consumers.push((i, offset));
            }
        }
    }
    let mut out = vec![Vec2::ZERO; nodes.len()];
    let mut visited = vec![false; nodes.len()];
    let mut origin = Vec2::splat(MARGIN);
    let mut row_height = 0.0_f32;
    let mut available = 4. * WIDTH + 3. * GAP_X;
    // Keep spare cards out of the live graph. Each distinct connected group
    // forms a block and loose blocks fill shelves beneath the main output.
    for first in sink.into_iter().chain(0..nodes.len()) {
        if visited[first] {
            continue;
        }
        let mut indices = vec![];
        let mut pending = vec![first];
        while let Some(i) = pending.pop() {
            if std::mem::replace(&mut visited[i], true) {
                continue;
            }
            indices.push(i);
            pending.extend(
                cards[i]
                    .consumers
                    .iter()
                    .chain(&cards[i].inputs)
                    .map(|p| p.0),
            );
        }
        let size = component(&indices, &mut cards, &mut out);
        if origin.x > MARGIN && origin.x + size.x > MARGIN + available {
            origin.x = MARGIN;
            origin.y += row_height + GAP_Y;
            row_height = 0.;
        }
        for i in indices {
            out[i] += origin;
        }
        row_height = row_height.max(size.y);
        origin.x += size.x + GAP_X;
        if sink == Some(first) {
            available = available.max(size.x);
            origin = Vec2::new(MARGIN, MARGIN + size.y + 2. * GAP_Y);
            row_height = 0.;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(nodes: &[Value], stage: &str) {
        let p = layout(nodes, stage);
        assert_eq!(p.len(), nodes.len());
        assert_eq!(p, layout(nodes, stage));
        for (i, n) in nodes.iter().enumerate() {
            assert!(p[i].is_finite() && p[i].min_element() >= 0.);
            for (j, m) in nodes.iter().enumerate() {
                if i == j {
                    continue;
                }
                let h = height(n["type"].as_str().unwrap(), stage);
                let k = height(m["type"].as_str().unwrap(), stage);
                assert!(
                    (p[i].x - p[j].x).abs() >= WIDTH + GAP_X
                        || p[i].y + h + GAP_Y <= p[j].y
                        || p[j].y + k + GAP_Y <= p[i].y
                );
                if n["inputs"]
                    .as_object()
                    .is_some_and(|v| v.values().any(|id| id == &m["id"]))
                {
                    assert!(p[j].x + WIDTH < p[i].x);
                }
            }
        }
    }

    #[test]
    fn every_preset_has_separated_forward_layers() {
        for &(slug, _) in treegen_nodes::PRESETS {
            for stage in ["leaf", "bark", "vertex"] {
                let graph = treegen_nodes::preset(slug).unwrap();
                check(graph[stage].as_array().unwrap(), stage);
            }
        }
    }

    #[test]
    fn spare_nodes_and_cross_stage_ids() {
        assert_eq!(ports("mix", "leaf"), ["a", "b", "mask"]);
        assert_eq!(ports("rgb", "vertex"), ["red", "green", "blue"]);
        assert!(!ports("surface", "bark").contains(&"opacity"));
        let mut list = vec![
            json!({"id":"out","type":"surface","inputs":{"albedo":"leaf:ink","roughness":"bark:spare"}}),
            json!({"id":"ink","type":"color","x":-1000}),
        ];
        for n in 0..20 {
            list.push(json!({"id":format!("spare{n}"),"type":"value"}));
        }
        list[2]["id"] = json!("spare");
        check(&list, "leaf");
        let p = layout(&list, "leaf");
        assert!(p[1].x < p[0].x && p[2].y > p[0].y + height("surface", "leaf"));
    }
}
