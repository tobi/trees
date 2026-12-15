//! Live graph. Each card and cable is a Bevy entity. The recipe is the
//! persistent document, so editing, loading and undo share one reconciliation path.
use super::*;
use arrange::{STEP, TOP, WIDTH};
use treegen_nodes::{edit, schema};
mod paint;
pub(super) struct GraphPlugin;
impl Plugin for GraphPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Board>()
            .add_systems(Startup, setup)
            .add_systems(Update, (sync, paint::draw).chain().after(apply));
    }
}
fn setup(mut b: ResMut<Board>, mut images: ResMut<Assets<Image>>) {
    b.image = images.add(Image::default());
}
pub(super) const DOCK: f32 = 356.;
pub(super) const TOPBAR: f32 = 62.;
pub(super) const PREVIEW: f32 = 286.;
const ORIGIN: f32 = 68. + TOPBAR;
pub(super) use super::graph::graph as active;
fn list<'a>(g: &'a Value, stage: &str) -> &'a [Value] {
    g[stage].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn kind(n: &Value) -> &str {
    n["type"].as_str().unwrap_or("")
}
#[derive(Component)]
pub(super) struct Block {
    i: usize,
    id: String,
    node: Value,
    ports: Vec<Key>,
    output: Option<Key>,
    size: Vec2,
}
impl Block {
    fn socket(&self, port: Option<Key>) -> Vec2 {
        match port {
            Some(name) => Vec2::new(
                0.,
                TOP + (self.ports.iter().position(|p| *p == name).unwrap_or(0) as f32 + 0.5) * STEP,
            ),
            None => Vec2::new(WIDTH, TOP + STEP * 0.5),
        }
    }
}
#[derive(Component, Clone, Copy, PartialEq)]
pub(super) struct Position(Vec2);
#[derive(Component, PartialEq)]
struct Wire {
    from: Entity,
    to: Entity,
    port: Key,
}
#[derive(Clone, Copy, PartialEq, Debug)]
struct Jack {
    index: usize,
    port: Option<Key>,
}
#[derive(Clone, Copy)]
enum Motion {
    Pan(Vec2, Vec2),
    Move(usize, Vec2, Vec2),
    Wire(Jack, Vec2),
}
#[derive(Resource, Default)]
pub(super) struct Board {
    pub image: Handle<Image>,
    pub zoom: f32,
    pub size: Vec2,
    pub stage: Key,
    pan: Vec2,
    focus: Option<usize>,
    hover: Option<Jack>,
    motion: Option<Motion>,
    pointer: Vec2,
    dirty: bool,
    reset: bool,
    source: Value,
    dpi: f32,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Cmd {
    Add(Key),
    Duplicate,
    Delete,
    Link(Option<usize>, usize, Key),
    Arrange,
    Fit,
    Zoom(bool),
    Move(usize, i32, i32),
    Mute,
    Unlit,
    New,
}
fn placed(nodes: &[Value], stage: &str) -> Vec<Vec2> {
    let mut positions = arrange::layout(nodes, stage);
    for (n, p) in nodes.iter().zip(&mut positions) {
        if let (Some(x), Some(y)) = (n["x"].as_f64(), n["y"].as_f64()) {
            *p = Vec2::new(x as f32, y as f32)
        }
    }
    positions
}
fn store(n: &mut Value, p: Vec2) {
    n["x"] = json!(p.x.round().clamp(-20000., 20000.) as i32);
    n["y"] = json!(p.y.round().clamp(-20000., 20000.) as i32);
}
fn fit(b: &mut Board, nodes: &[Value], positions: &[Vec2]) {
    if nodes.is_empty() {
        b.zoom = 1.;
        b.pan = b.size / 2.;
        return;
    }
    let mut lo = Vec2::splat(f32::MAX);
    let mut hi = Vec2::splat(f32::MIN);
    for (node, &p) in nodes.iter().zip(positions) {
        lo = lo.min(p);
        hi = hi.max(p + Vec2::new(WIDTH, arrange::height(kind(node), b.stage)));
    }
    b.zoom = ((b.size - Vec2::new(92., 130.)) / (hi - lo))
        .min_element()
        .clamp(0.12, 1.28);
    b.pan = (b.size - (lo + hi) * b.zoom) * 0.5 - Vec2::Y * 12.;
}
fn sync(
    mut commands: Commands,
    mut board: ResMut<Board>,
    mut t: ResMut<Tools>,
    e: Res<Editor>,
    win: Single<&Window>,
    scale: Res<UiScale>,
    blocks: Query<(Entity, &Block, &Position)>,
    wires: Query<(Entity, &Wire)>,
) {
    let b = &mut *board;
    if t.tab != Tab::Nodes {
        if b.stage != "" {
            for (id, ..) in &blocks {
                commands.entity(id).despawn();
            }
            for (id, _) in &wires {
                commands.entity(id).despawn();
            }
            b.stage = "";
            b.motion = None;
            b.source = Value::Null;
        }
        return;
    }
    let stage = t.stage.unwrap_or("leaf");
    let g = active(&e.p);
    let size = (Vec2::new(win.width(), win.height()) / scale.0 - Vec2::new(DOCK, ORIGIN + 36.))
        .max(Vec2::ONE);
    let dpi = (win.scale_factor() * scale.0)
        .min(2440. / size.max_element())
        .max(0.25);
    let change = b.stage != stage || b.reset;
    let frame = change || size != b.size || dpi != b.dpi;
    if !frame && b.source == *g {
        if b.focus != t.expanded {
            b.focus = t.expanded;
            b.dirty = true;
        }
        return;
    }
    b.size = size;
    b.dpi = dpi;
    b.stage = stage;
    b.reset = false;
    b.dirty = true;
    b.source = g.clone();
    let nodes = list(g, stage);
    if change || t.expanded.is_some_and(|i| i >= nodes.len()) {
        b.motion = None;
        b.hover = None;
        t.expanded = nodes
            .iter()
            .position(|n| matches!(kind(n), "ramp" | "grade" | "mix"))
            .or_else(|| (!nodes.is_empty()).then_some(0));
        t.shader_color = None;
        t.reset_scroll = true;
    }
    b.focus = t.expanded;
    let positions = placed(nodes, stage);
    if frame {
        fit(b, nodes, &positions);
    }
    let mut by_id = std::collections::HashMap::new();
    for (i, (node, &pos)) in nodes.iter().zip(&positions).enumerate() {
        let id = node["id"].as_str().unwrap_or_default();
        let k = kind(node);
        let desc = || Block {
            i,
            id: id.to_owned(),
            node: node.clone(),
            ports: arrange::ports(k, stage),
            output: schema()[k]["output"].as_str(),
            size: Vec2::new(WIDTH, arrange::height(k, stage)),
        };
        let entity =
            if let Some((entity, old, location)) = blocks.iter().find(|(_, n, _)| n.id == id) {
                if old.node != *node || old.i != i || change {
                    commands.entity(entity).insert(desc());
                }
                if location.0 != pos {
                    commands.entity(entity).insert(Position(pos));
                }
                entity
            } else {
                commands.spawn((desc(), Position(pos))).id()
            };
        by_id.insert(id, entity);
    }
    for (id, block, _) in &blocks {
        if !by_id.contains_key(block.id.as_str()) {
            commands.entity(id).despawn();
        }
    }
    let mut next = vec![];
    for n in nodes {
        let Some(&to) = n["id"].as_str().and_then(|id| by_id.get(id)) else {
            continue;
        };
        for port in arrange::ports(kind(n), stage) {
            let Some(src) = n["inputs"][port].as_str() else {
                continue;
            };
            let src = src
                .split_once(':')
                .filter(|(s, _)| *s == stage)
                .map_or(src, |(_, id)| id);
            if let Some(&from) = by_id.get(src) {
                next.push(Wire { from, to, port });
            }
        }
    }
    for (id, w) in &wires {
        if let Some(i) = next.iter().position(|n| n == w) {
            next.swap_remove(i);
        } else {
            commands.entity(id).despawn();
        }
    }
    for wire in next {
        commands.spawn(wire);
    }
}
impl Board {
    pub fn reset(&mut self) {
        self.reset = true;
        self.motion = None;
        self.hover = None;
    }
    pub fn cancel(&mut self) {
        if let Some(Motion::Move(..)) = self.motion {
            self.source = Value::Null;
        }
        self.motion = None;
        self.dirty = true;
    }
    fn scale_at(&mut self, at: Vec2, factor: f32) {
        let old = self.zoom.max(0.01);
        self.zoom = (old * factor).clamp(0.1, 2.5);
        self.pan = at - (at - self.pan) * (self.zoom / old);
        self.dirty = true;
    }
    pub fn pointer(
        &mut self,
        t: &mut Tools,
        e: &mut Editor,
        screen: Vec2,
        dy: f32,
        buttons: &ButtonInput<MouseButton>,
        cards: &mut Query<(&Block, &mut Position)>,
    ) -> bool {
        if t.menu != Menu::None || self.stage == "" {
            return false;
        }
        let pt = screen - Vec2::Y * ORIGIN;
        let inside = pt.min_element() >= 0. && pt.cmplt(self.size).all();
        if !inside && self.motion.is_none() {
            if self.hover.take().is_some() {
                self.dirty = true;
            }
            return false;
        }
        if dy != 0. && self.motion.is_none() {
            self.scale_at(pt, (dy * 0.003).exp());
        }
        let world = (pt - self.pan) / self.zoom;
        let mut hit = None;
        let mut jack = None;
        let radius = (11. / self.zoom).clamp(8., 17.);
        for (card, pos) in cards.iter() {
            let offset = world - pos.0;
            if offset.min_element() >= 0.
                && offset.cmple(card.size).all()
                && hit.is_none_or(|(i, _)| Some(i) != t.expanded)
            {
                hit = Some((card.i, pos.0));
            }
            if card.output.is_some() && offset.distance(card.socket(None)) <= radius {
                jack = Some(Jack {
                    index: card.i,
                    port: None,
                });
            }
            for &port in &card.ports {
                if offset.distance(card.socket(Some(port))) <= radius {
                    jack = Some(Jack {
                        index: card.i,
                        port: Some(port),
                    });
                }
            }
        }
        if self.hover != jack {
            self.hover = jack;
            self.dirty = true;
        }
        let left = buttons.just_pressed(MouseButton::Left);
        let right = buttons.just_pressed(MouseButton::Right);
        if (left || right || buttons.just_pressed(MouseButton::Middle)) && inside {
            t.commit(e);
            if right
                && let Some(Jack {
                    index,
                    port: Some(port),
                }) = jack
            {
                t.pending = Some(Action::Graph(Cmd::Link(None, index, port)));
                return true;
            }
            self.motion = Some(if left && let Some(j) = jack {
                Motion::Wire(j, pt)
            } else if left && let Some((i, base)) = hit {
                t.expanded = Some(i);
                t.reset_scroll = true;
                t.shader_color = None;
                Motion::Move(i, pt, base)
            } else {
                Motion::Pan(pt, self.pan)
            });
            self.dirty = true;
        }
        let released =
            !buttons.any_pressed([MouseButton::Left, MouseButton::Right, MouseButton::Middle]);
        if let Some(m) = self.motion {
            if pt != self.pointer {
                self.dirty = true;
            }
            match m {
                Motion::Pan(start, base) => self.pan = base + pt - start,
                Motion::Move(i, start, base) => {
                    if pt.distance(start) > 2. {
                        let pos = (base + (pt - start) / self.zoom)
                            .round()
                            .clamp(Vec2::splat(-20000.), Vec2::splat(20000.));
                        if let Some((_, mut p)) = cards.iter_mut().find(|(c, _)| c.i == i) {
                            p.0 = pos;
                        }
                        if released {
                            t.pending =
                                Some(Action::Graph(Cmd::Move(i, pos.x as i32, pos.y as i32)));
                        }
                    } else if released {
                        self.source = Value::Null;
                    }
                }
                Motion::Wire(j, start) if released => {
                    t.pending = match (j.port, jack) {
                        (
                            None,
                            Some(Jack {
                                index,
                                port: Some(port),
                            }),
                        ) => Some(Action::Graph(Cmd::Link(Some(j.index), index, port))),
                        (Some(port), Some(Jack { index, port: None })) => {
                            Some(Action::Graph(Cmd::Link(Some(index), j.index, port)))
                        }
                        (Some(port), None) if pt.distance(start) > 16. && inside => {
                            Some(Action::Graph(Cmd::Link(None, j.index, port)))
                        }
                        _ => None,
                    }
                }
                _ => (),
            }
            if released {
                self.motion = None;
                self.dirty = true;
            }
        }
        self.pointer = pt;
        true
    }
    pub fn handle(&mut self, t: &mut Tools, e: &mut Editor, cmd: Cmd) -> Result<(), String> {
        let stage = t.stage.unwrap_or("leaf");
        let mut g = active(&e.p).clone();
        let nodes = list(&g, stage);
        let origin = self.size * 0.5;
        let mut select = t.expanded;
        let selected = || t.expanded.ok_or("Select a node first");
        match cmd {
            Cmd::Zoom(more) => {
                self.scale_at(origin, if more { 1.2 } else { 1. / 1.2 });
                return Ok(());
            }
            Cmd::Fit => {
                let positions = placed(nodes, stage);
                fit(self, nodes, &positions);
                self.dirty = true;
                return Ok(());
            }
            Cmd::New => {
                g = edit::starter();
                self.reset();
            }
            Cmd::Mute => {
                let mute = g["output"][stage] != false;
                edit::set_muted(&mut g, stage, mute)?;
            }
            Cmd::Unlit => g["output"]["unlit"] = json!(g["output"]["unlit"] != true),
            Cmd::Arrange => {
                for (i, p) in arrange::layout(nodes, stage).into_iter().enumerate() {
                    store(&mut g[stage][i], p);
                }
                self.reset();
            }
            _ => {
                let positions = placed(nodes, stage);
                let sizes: Vec<_> = nodes
                    .iter()
                    .map(|n| arrange::height(kind(n), stage))
                    .collect();
                for (i, &p) in positions.iter().enumerate() {
                    store(&mut g[stage][i], p);
                }
                match cmd {
                    Cmd::Move(i, x, y) => {
                        store(
                            g[stage].get_mut(i).ok_or("Node was removed")?,
                            Vec2::new(x as f32, y as f32),
                        );
                    }
                    Cmd::Delete => {
                        edit::remove(&mut g, stage, selected()?)?;
                        select = None;
                    }
                    Cmd::Link(source, to, port) => {
                        edit::wire(&mut g, stage, source, to, port)?;
                        select = Some(to);
                    }
                    Cmd::Duplicate | Cmd::Add(_) => {
                        let anchor = (origin - self.pan) / self.zoom - Vec2::new(WIDTH / 2., 40.);
                        let mut p = anchor;
                        let mut best = f32::MAX;
                        for a in -7..=7 {
                            for b in -10..=10 {
                                let q = anchor + Vec2::new(a as f32 * 55., b as f32 * 54.);
                                if positions.iter().zip(&sizes).any(|(r, h)| {
                                    (q.x - r.x).abs() < WIDTH + 24.
                                        && q.y < r.y + h + 18.
                                        && r.y < q.y + 145.
                                }) {
                                    continue;
                                }
                                let d = q.distance_squared(anchor);
                                if d < best {
                                    best = d;
                                    p = q;
                                }
                            }
                        }
                        let id = if let Cmd::Add(k) = cmd {
                            edit::add(&mut g, stage, k, p.x, p.y)?
                        } else {
                            edit::duplicate(&mut g, stage, selected()?, p.x, p.y)?
                        };
                        let center = (p + Vec2::new(WIDTH / 2., 56.)) * self.zoom + self.pan;
                        self.pan += center.clamp(
                            Vec2::splat(120.),
                            (self.size - Vec2::splat(120.)).max(Vec2::splat(120.)),
                        ) - center;
                        select = Some(id);
                    }
                    _ => (),
                }
            }
        }
        if select != t.expanded {
            t.expanded = select;
            t.shader_color = None;
            t.reset_scroll = true;
        }
        e.p["shader"] = g;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_a_node_preserves_entities_and_does_not_dirty_the_mesh() {
        let mut app = App::new();
        let mut editor = Editor::new(catalog()[0].recipe.clone(), 1);
        editor.p["shader"] = edit::starter();
        let original = modes::render_recipe(&editor.p);
        app.insert_resource(editor)
            .insert_resource(Tools {
                tab: Tab::Nodes,
                ..default()
            })
            .init_resource::<Board>()
            .init_resource::<UiScale>()
            .add_systems(Update, sync);
        app.world_mut().spawn(Window::default());
        app.update();
        let cards = |world: &mut World| {
            world
                .query_filtered::<Entity, With<Block>>()
                .iter(world)
                .collect::<Vec<_>>()
        };
        let wires = |world: &mut World| {
            world
                .query_filtered::<Entity, With<Wire>>()
                .iter(world)
                .collect::<Vec<_>>()
        };
        let old_cards = cards(app.world_mut());
        let old_wires = wires(app.world_mut());
        assert_eq!((old_cards.len(), old_wires.len()), (3, 2));
        store(
            &mut app.world_mut().resource_mut::<Editor>().p["shader"]["leaf"][0],
            Vec2::new(144., 211.),
        );
        app.update();
        assert_eq!(cards(app.world_mut()), old_cards);
        assert_eq!(wires(app.world_mut()), old_wires);
        assert_eq!(
            modes::render_recipe(&app.world().resource::<Editor>().p),
            original
        );
        app.world_mut().resource_mut::<Tools>().tab = Tab::Forest;
        app.update();
        assert!(cards(app.world_mut()).is_empty());
        assert!(wires(app.world_mut()).is_empty());
    }
}
