//! Standalone editor. Immediate owns the Bevy UI hierarchy, Flair lays it out.
use super::*;
use crate::entry::{Entry, Outcome};
use bevy::input::{
    keyboard::KeyboardInput,
    mouse::{MouseScrollUnit, MouseWheel},
};
use bevy_flair::prelude::{ClassList, FlairPlugin, InlineStyle, NodeStyleSheet};
use bevy_immediate::{
    BevyImmediatePlugin, Imm, ImmCtx,
    ui::{CapsUi, clicked::ImmUiClicked, interaction::ImmUiInteraction, text::ImmUiText},
};
mod arrange;
pub(crate) mod atlas;
mod board;
mod graph;
mod ink;
mod modes;
mod profiler;
pub(crate) mod soil;
mod vegetation;
use board::{Board, Cmd};
use graph::{Param, graph};
use treegen_render::timing;
mod layout;
#[cfg(target_arch = "wasm32")]
#[path = "web_io.rs"]
mod web_io;
pub struct StudioPlugin;
impl Plugin for StudioPlugin {
    fn build(&self, app: &mut App) {
        ui_assets::embed(app);
        bevy::asset::embedded_asset!(app, "studio.css");
        #[cfg(not(target_arch = "wasm32"))]
        bevy::asset::embedded_asset!(app, "specimens.png");
        app.add_plugins((FlairPlugin, BevyImmediatePlugin::<CapsUi>::new()))
            .init_resource::<Tools>()
            .add_plugins((
                board::GraphPlugin,
                modes::ModesPlugin,
                vegetation::VegetationPlugin,
                atlas::AtlasPlugin,
                soil::SoilPlugin,
                timing::TimingPlugin,
                profiler::ProfilerPlugin,
            ))
            .add_systems(Startup, initial_tab)
            .add_systems(
                Update,
                (resize, keyboard, pointer, layout::render, apply)
                    .chain()
                    .before(animate),
            );
    }
}
fn initial_tab(mut editor: ResMut<Editor>, mut tools: ResMut<Tools>) {
    modes::initial(&mut tools, &mut editor);
}
type Key = &'static str;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Field {
    Search,
    File,
    Seed,
    Number(Key),
    Hex(Key),
    Shader(Param),
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Menu {
    #[default]
    None,
    Export,
    Kind,
    Palette,
    Habit,
    Style,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Tab {
    #[default]
    Shape,
    Material,
    Nodes,
    Scene,
    Forest,
    Impostor,
    Profile,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Action {
    Profile(profiler::Cmd),
    Preview(atlas::Mode),
    Graph(Cmd),
    BarkFocus,
    FoliageFocus,
    BarkCycle,
    Set(Key, u32),
    Toggle(Key),
    Site(Key),
    Pool,
    Grow,
    Undo,
    Redo,
    Reset,
    Shuffle,
    Save(Key),
    Load,
    Select(usize),
    Filter(Key),
    Habit(Key),
    Style(Key),
    Stage(Key),
    ShaderColor(Param),
    Link(Param, usize),
    Menu(Menu),
    Edit(Field),
    Clear,
    Lod(u8),
    Fit,
    Draw,
    Tab(Tab),
    Growth,
    Color(Key),
    Page(i32),
    Close,
}
#[derive(Clone, Copy, Component)]
struct Slider {
    target: Option<Param>,
    key: Key,
    min: f32,
    max: f32,
    integer: bool,
}
impl Slider {
    fn value(&self, e: &Editor) -> f32 {
        match self.key {
            "sun" => e.sun,
            "wind" => e.wind,
            "anchor" => e.anchor,
            "red" | "green" | "blue" => 0.,
            "leafWidth" => num(
                &e.p,
                self.key,
                leaf::Leaf::from_recipe(&e.p).map_or_else(
                    || match e.p["shape"].as_str() {
                        Some("needle" | "pine" | "scale") => 0.105,
                        Some("lance" | "sword" | "frond") => 0.16,
                        Some("maple" | "round" | "fan") => 0.54,
                        _ => 0.33,
                    },
                    |t| t.half_width(),
                ),
            ),
            "age" => growth::age(&e.p) as f32,
            "trees" => num(&e.p, self.key, 24.),
            "mix" => num(&e.p, self.key, 3.),
            "spacing" => num(&e.p, self.key, 11.),
            "grouping" => num(&e.p, self.key, 0.8),
            "grass" => num(&e.p, self.key, 0.65),
            "shrubs" => num(&e.p, self.key, 0.42),
            "blades" => num(&e.p, self.key, 48.),
            "tuftWidth" => num(&e.p, self.key, 0.38),
            "stems" => num(&e.p, self.key, 5.),
            "shrubWidth" => num(&e.p, self.key, 1.),
            "weathering" => num(&e.p, self.key, 0.38),
            "barkScale" => num(&e.p, self.key, 1.),
            "barkDetail" => num(&e.p, self.key, 0.7),
            "elevation" => num(&e.p, self.key, 10.),
            "leafFold" => num(&e.p, self.key, 0.07),
            "leafCurl" => num(&e.p, self.key, 0.06),
            "veins" => num(&e.p, self.key, 0.65),
            "transmission" => num(&e.p, self.key, 1.),
            "leafRoughness" => num(&e.p, self.key, 0.52),
            k => num(&e.p, k, 0.),
        }
    }
    fn set(self, e: &mut Editor, value: f32, color: Option<Key>) {
        let v = value.clamp(self.min, self.max);
        if let Some(target) = self.target {
            target.set(&mut e.p, self.key, v, self.integer);
            return;
        }
        match self.key {
            "sun" => e.sun = v,
            "wind" => e.wind = v,
            "anchor" => e.anchor = v,
            k @ ("red" | "green" | "blue") => {
                if let Some(key) = color {
                    let mut c = rgb(&e.p, key);
                    c[channel(k)] = v.round() as u8;
                    e.p[key] = json!(format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]));
                }
            }
            k => {
                e.p[k] = if self.integer {
                    json!(v.round() as i32)
                } else {
                    json!(v)
                }
            }
        }
    }
    fn read(self, e: &Editor, color: Option<Key>) -> f32 {
        if let Some(target) = self.target {
            if self.key != target.name {
                return target.rgb(&e.p)[channel(self.key)] as f32;
            }
            return target.value(&e.p).as_f64().unwrap_or_default() as f32;
        }
        if let Some(key) = color
            && matches!(self.key, "red" | "green" | "blue")
        {
            return rgb(&e.p, key)[channel(self.key)] as f32;
        }
        self.value(e)
    }
}
fn channel(k: Key) -> usize {
    match k {
        "red" => 0,
        "green" => 1,
        _ => 2,
    }
}
#[derive(Component)]
struct Inspector;
#[derive(Component)]
struct Canvas;
enum Drag {
    Slider {
        bar: Slider,
        left: f32,
        width: f32,
        previous: Value,
    },
    Orbit(Vec2),
    Pan(Vec2),
    Draw(Vec2),
}
#[derive(Resource, Default)]
pub(super) struct Tools {
    growing: bool,
    frame_leaf: bool,
    profile_stand: bool,
    comparison: atlas::Mode,
    menu: Menu,
    tab: Tab,
    color: Option<Key>,
    stage: Option<Key>,
    expanded: Option<usize>,
    shader_color: Option<Param>,
    first: usize,
    rows: usize,
    focus: Option<Field>,
    entry: Entry,
    drag: Option<Drag>,
    pending: Option<Action>,
    reset_scroll: bool,
    sliders: Vec<Slider>,
    tip: String,
    notice_time: f32,
    search_cache: (String, String, std::sync::Arc<[usize]>),
}
impl Editor {
    fn selected(&self) -> &'static Preset {
        preset_by_name(self.p["species"].as_str().unwrap_or_default()).unwrap_or(&catalog()[0])
    }
    fn record(&mut self, before: Value) {
        if self.p != before {
            self.history.push(before);
            if self.history.len() > 100 {
                self.history.remove(0);
            }
            self.redo.clear();
        }
    }
    fn fit(&mut self) {
        self.canopy = None;
        self.pan = Vec2::ZERO;
        self.zoom = 1.;
        self.pitch = 0.13;
        self.yaw = 0.45;
    }
}
impl Tools {
    pub(super) fn forest(&self) -> bool {
        self.tab == Tab::Forest || (self.tab == Tab::Profile && self.profile_stand)
    }
    fn atlas_grid(&self) -> bool {
        self.tab == Tab::Impostor && self.comparison == atlas::Mode::Atlas
    }
    fn billboard(&self) -> bool {
        self.tab == Tab::Impostor && self.comparison == atlas::Mode::Billboard
    }
    pub(super) fn profiling(&self) -> bool {
        self.tab == Tab::Profile
    }
    pub(super) fn graph(&self) -> bool {
        self.tab == Tab::Nodes
    }
    fn tab(&mut self, e: &mut Editor, tab: Tab) {
        let was_forest = self.forest();
        if tab == Tab::Profile {
            self.profile_stand = was_forest;
        }
        self.tab = tab;
        self.reset_scroll = true;
        self.color = None;
        self.growing = false;
        self.shader_color = None;
        e.draw = false;
        e.stroke.clear();
        if was_forest != self.forest()
            || tab == Tab::Profile
            || self.tab == Tab::Forest
            || (e.canopy.is_some() && matches!(tab, Tab::Nodes | Tab::Impostor))
        {
            modes::fit(e, if self.forest() { Tab::Forest } else { tab });
        }
        let target = match tab {
            Tab::Profile => "profile",
            Tab::Nodes => "shader",
            Tab::Forest => "forest",
            Tab::Impostor => "impostor",
            _ => "tree",
        };
        if e.p["workspace"].is_string() || target != "tree" {
            e.p["workspace"] = target.into();
        }
    }

    fn matches(&mut self, e: &Editor) -> std::sync::Arc<[usize]> {
        let q = if self.focus == Some(Field::Search) {
            self.entry.value()
        } else {
            &e.search
        }
        .to_lowercase();
        if self.search_cache.0 == e.kind && self.search_cache.1 == q {
            return self.search_cache.2.clone();
        }
        let words: Vec<_> = q.split_whitespace().collect();
        let filtered: std::sync::Arc<[usize]> = catalog()
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                (e.kind == "All" || s.kind == e.kind) && words.iter().all(|w| s.search.contains(w))
            })
            .map(|(i, _)| i)
            .collect();
        self.search_cache = (e.kind.clone(), q, filtered.clone());
        filtered
    }
    fn draft(&self, f: Field, e: &Editor) -> String {
        match f {
            Field::File => e.base.clone(),
            Field::Seed => e.p["seed"].to_string(),
            Field::Search => e.search.clone(),
            Field::Number(k) => self
                .sliders
                .iter()
                .find(|s| s.key == k)
                .map(|s| s.read(e, self.color).to_string())
                .unwrap_or_default(),
            Field::Hex(k) => e.p[k].as_str().unwrap_or_default().to_owned(),
            Field::Shader(param) => {
                let v = param.value(&e.p);
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            }
        }
    }
    fn commit(&mut self, e: &mut Editor) {
        let Some(field) = self.focus.take() else {
            return;
        };
        let v = self.entry.value().trim();
        let before = e.p.clone();
        match field {
            Field::File if !v.is_empty() => e.base = v.to_owned(),
            Field::Seed if let Ok(n) = v.parse::<u32>() => e.p["seed"] = n.into(),
            Field::Search => e.search = v.to_owned(),
            Field::Number(k)
                if let Ok(n) = v.parse::<f32>()
                    && n.is_finite() =>
            {
                if let Some(s) = self.sliders.iter().find(|s| s.key == k) {
                    s.set(e, n, self.color)
                }
            }
            Field::Shader(param)
                if param.value(&e.p).is_string()
                    && v.trim_start_matches('#').len() == 6
                    && Srgba::hex(v).is_ok() =>
            {
                param.write(&mut e.p, json!(format!("#{}", v.trim_start_matches('#'))));
            }
            Field::Shader(param)
                if param.value(&e.p).is_number()
                    && let Ok(n) = v.parse::<f32>()
                    && n.is_finite() =>
            {
                if let Some(s) = self
                    .sliders
                    .iter()
                    .find(|s| s.target == Some(param) && s.key == param.name)
                {
                    s.set(e, n, None);
                }
            }
            Field::Hex(k) if v.trim_start_matches('#').len() == 6 && Srgba::hex(v).is_ok() => {
                e.p[k] = json!(format!("#{}", v.trim_start_matches('#')))
            }
            _ => {
                e.status = "Invalid value · previous setting kept".into();
                self.notice_time = 4.;
            }
        }
        e.record(before);
    }
    fn page(&mut self, n: i32) {
        self.first = self.first.saturating_add_signed(n as isize);
    }
    fn end_drag(&mut self, e: &mut Editor) {
        match self.drag.take() {
            Some(Drag::Slider { previous, .. }) => e.record(previous),
            Some(Drag::Draw(_)) if !e.stroke.is_empty() => {
                let before = e.p.clone();
                let mut list = e.p["branchSketch"]["branches"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                if list.len() < 96 {
                    let id = list
                        .iter()
                        .filter_map(|s| s["id"].as_u64())
                        .max()
                        .unwrap_or(0)
                        .saturating_add(1);
                    list.push(json!({"id":id,"t":e.anchor,"parent":0,"points":e.stroke}));
                    e.p["branchSketch"]["branches"] = json!(list);
                    e.record(before);
                } else {
                    e.status = "Branch limit reached".into();
                    self.notice_time = 3.;
                }
                e.stroke.clear();
            }
            _ => (),
        }
    }
}
fn resize(win: Single<&Window>, mut scale: ResMut<UiScale>, mut t: ResMut<Tools>) {
    let factor = (win.width() / 1290.)
        .min(win.height() / 798.)
        .clamp(0.25, 1.);
    if factor != scale.0 {
        scale.0 = factor
    }
    t.rows = (((win.height() / factor - 361.) / 62.).floor() as usize).max(1);
}
fn keyboard(
    mut board: ResMut<Board>,
    mut ev: MessageReader<KeyboardInput>,
    mut keys: Local<ButtonInput<KeyCode>>,
    win: Single<&Window>,
    mut t: ResMut<Tools>,
    mut e: ResMut<Editor>,
) {
    if !win.focused {
        keys.reset_all();
    }
    // Preserve modifier ordering when a whole key chord arrives in one frame.
    for key in ev.read() {
        if !key.state.is_pressed() {
            keys.release(key.key_code);
            continue;
        }
        keys.press(key.key_code);
        let ctrl = keys.any_pressed([
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ]);
        let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        if t.focus.is_some() {
            match t.entry.handle(key, ctrl, shift) {
                Outcome::Changed if t.focus == Some(Field::Search) => t.first = 0,
                Outcome::Commit => t.commit(&mut e),
                Outcome::Cancel => t.focus = None,
                _ => (),
            }
            continue;
        }
        use KeyCode::*;
        t.pending = match (ctrl, key.key_code) {
            (_, Escape) => {
                board.cancel();
                t.menu = Menu::None;
                e.stroke.clear();
                t.end_drag(&mut e);
                e.draw = false;
                None
            }
            (true, KeyZ) => Some(if shift { Action::Redo } else { Action::Undo }),
            (true, KeyY) => Some(Action::Redo),
            (true, KeyS) => Some(Action::Save("json")),
            (true, KeyO) => Some(Action::Load),
            (false, Delete | Backspace) if t.graph() => Some(Action::Graph(Cmd::Delete)),
            (true, KeyD) if t.graph() => Some(Action::Graph(Cmd::Duplicate)),
            (false, KeyA) if t.graph() => Some(Action::Menu(Menu::Palette)),
            (false, KeyF) if t.graph() => Some(Action::Graph(Cmd::Fit)),
            (true, KeyF) if t.graph() => Some(Action::Tab(self::Tab::Shape)),
            (true, KeyF) => Some(Action::Edit(Field::Search)),
            (false, KeyB) if t.tab == self::Tab::Shape && e.selected().kind == "tree" => {
                Some(Action::Draw)
            }
            (false, KeyL)
                if matches!(
                    t.tab,
                    self::Tab::Shape | self::Tab::Material | self::Tab::Scene
                ) =>
            {
                Some(Action::FoliageFocus)
            }
            (false, KeyF) => Some(Action::Fit),
            (_, PageDown) => Some(Action::Page(t.rows as i32)),
            (_, PageUp) => Some(Action::Page(-(t.rows as i32))),
            _ => t.pending,
        };
    }
}
fn pointer(
    mut board: ResMut<Board>,
    mut cards: Query<(&board::Block, &mut board::Position)>,
    win: Single<&Window>,
    scale: Res<UiScale>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    bars: Query<(&Interaction, &Slider, &ComputedNode, &UiGlobalTransform)>,
    canvas: Query<&Interaction, With<Canvas>>,
    mut inspector: Query<(&ComputedNode, &mut ScrollPosition), With<Inspector>>,
    mut t: ResMut<Tools>,
    mut e: ResMut<Editor>,
    time: Res<Time>,
) {
    t.notice_time = (t.notice_time - time.delta_secs()).max(0.);
    let dy: f32 = wheel
        .read()
        .map(|w| {
            w.y * if w.unit == MouseScrollUnit::Line {
                42.
            } else {
                1.
            }
        })
        .sum();
    let pos = win.cursor_position().unwrap_or(Vec2::splat(-1.));
    let left = buttons.just_pressed(MouseButton::Left);
    let right = buttons.just_pressed(MouseButton::Right);
    let modal = t.menu != Menu::None;
    let graph = t.graph();
    let q = pos / scale.0;
    let in_right = pos.x > win.width() - (if graph { board::DOCK } else { 310. }) * scale.0;
    let preview = graph
        && in_right
        && (68. + board::TOPBAR..68. + board::TOPBAR + board::PREVIEW).contains(&q.y);
    if graph && t.drag.is_none() && board.pointer(&mut t, &mut e, q, dy, &buttons, &mut cards) {
        return;
    }

    if !modal
        && dy != 0.
        && t.drag.is_none()
        && pos.y > 68. * scale.0
        && pos.y < win.height() - 36. * scale.0
    {
        if t.tab == Tab::Profile {
            if canvas.iter().any(|i| *i != Interaction::None) {
                e.zoom = (e.zoom * (dy * 0.0025).exp()).clamp(0.18, 9.);
            }
        } else if !graph && pos.x < 278. * scale.0 {
            t.page(-((dy.abs() / 42.).round().max(1.) * dy.signum()) as i32)
        } else if (!graph && !in_right && !t.atlas_grid()) || preview {
            e.zoom = (e.zoom * (dy * 0.0025).exp())
                .clamp(0.18, if e.canopy.is_some() { 48. } else { 9. });
        }
    }
    for (node, mut scroll) in &mut inspector {
        let max = (node.content_size().y - node.size().y).max(0.) * node.inverse_scale_factor();
        let delta = if !modal && in_right && !preview && pos.y > 120. * scale.0 {
            dy
        } else {
            0.
        };
        let offset = if t.reset_scroll {
            0.
        } else {
            (scroll.y - delta).clamp(0., max)
        };
        if scroll.y != offset {
            scroll.y = offset;
        }
    }
    t.reset_scroll = false;
    if !modal && (left || right) {
        if left {
            for (interaction, bar, node, transform) in &bars {
                if *interaction == Interaction::Pressed {
                    t.commit(&mut e);
                    let width = node.size().x / win.scale_factor();
                    let x = transform.translation.x / win.scale_factor();
                    t.drag = Some(Drag::Slider {
                        bar: *bar,
                        left: x - width * 0.5,
                        width,
                        previous: e.p.clone(),
                    });
                    break;
                }
            }
        }
        if canvas.iter().any(|i| *i != Interaction::None) {
            t.commit(&mut e);
            t.drag = Some(if right {
                Drag::Pan(pos)
            } else if e.draw {
                e.stroke.clear();
                Drag::Draw(pos)
            } else {
                Drag::Orbit(pos)
            });
        }
    }
    // Convert a screen delta at the orbit target to world units at 45° vertical FOV.
    let unit = (2. * std::f32::consts::FRAC_PI_8.tan()) * e.camera_distance(&win, &scale)
        / win.height().max(1.);
    let unit = if graph {
        2. * std::f32::consts::FRAC_PI_8.tan() * 27. / e.zoom / (board::PREVIEW * scale.0)
    } else {
        unit
    };
    let color = t.color;
    if win.cursor_position().is_some() {
        match &mut t.drag {
            Some(Drag::Slider {
                bar, left, width, ..
            }) => {
                let ratio = ((pos.x - *left) / width.max(1.)).clamp(0., 1.);
                let n = bar.min + ratio * (bar.max - bar.min);
                bar.set(&mut e, (n * 1000.).round() / 1000., color);
            }
            Some(Drag::Pan(previous)) => {
                let d = pos - *previous;
                e.pan += Vec2::new(-d.x, d.y) * unit;
                *previous = pos;
            }
            Some(Drag::Orbit(previous)) => {
                let d = pos - *previous;
                e.yaw -= d.x * 0.008;
                e.pitch = (e.pitch + d.y * 0.008).clamp(-1.45, 1.45);
                *previous = pos;
            }
            Some(Drag::Draw(origin)) => {
                let diff = pos - *origin;
                let offset = (Quat::from_rotation_y(e.yaw) * Quat::from_rotation_x(-e.pitch))
                    * Vec3::new(diff.x, -diff.y, 0.)
                    * unit
                    * 0.1;
                if e.stroke.len() < 32
                    && offset.distance(Vec3::from(*e.stroke.last().unwrap_or(&[0.; 3]))) > 0.012
                {
                    e.stroke.push(offset.to_array());
                }
            }
            None => (),
        }
    }
    if !buttons.pressed(MouseButton::Left) && !buttons.pressed(MouseButton::Right) {
        t.end_drag(&mut e);
    }
}
fn apply(
    mut profile: MessageWriter<profiler::Cmd>,
    mut t: ResMut<Tools>,
    mut e: ResMut<Editor>,
    mut plant: Single<&mut Plant, With<Specimen>>,
    mut board: ResMut<Board>,
    mut last: Local<Value>,
) {
    #[cfg(target_arch = "wasm32")]
    if let Some(result) = web_io::receive() {
        match result {
            Ok((stem, recipe)) => {
                let before = std::mem::replace(&mut e.p, recipe);
                e.record(before);
                e.base = stem;
                e.draw = false;
                e.stroke.clear();
                e.fit();
                t.drag = None;
                t.focus = None;
                t.color = None;
                t.reset_scroll = true;
                modes::initial(&mut t, &mut e);
                board.reset();
                e.status = "Recipe loaded".into();
            }
            Err(error) => e.status = error,
        }
        t.notice_time = 5.;
    }
    if let Some(a) = t.pending.take() {
        t.commit(&mut e);
        let before = e.p.clone();
        t.menu = Menu::None;
        if !matches!(
            a,
            Action::Grow | Action::Save(_) | Action::Fit | Action::Close
        ) {
            t.growing = false;
        }
        match a {
            Action::Profile(cmd) => {
                profile.write(cmd);
            }
            Action::Preview(mode) => t.comparison = mode,
            Action::BarkCycle => {
                let patterns = [
                    "furrowed", "fibrous", "plate", "diamond", "paper", "lenticel", "ringed",
                    "spotted", "fine", "smooth",
                ];
                let i = patterns
                    .iter()
                    .position(|&x| e.p["barkType"] == x)
                    .map_or(0, |i| (i + 1) % patterns.len());
                e.p["barkType"] = patterns[i].into();
            }
            Action::FoliageFocus => {
                t.frame_leaf = true;
                e.draw = false;
                e.stroke.clear();
            }
            Action::BarkFocus => {
                e.fit();
                e.pitch = 0.03;
                e.yaw = 0.2;
                e.pan.y = -3.4;
                e.zoom = 7.8;
            }
            Action::Graph(cmd) => {
                if let Err(msg) = board.handle(&mut t, &mut e, cmd) {
                    e.status = msg;
                    t.notice_time = 4.;
                }
            }
            Action::Grow => {
                t.growing = !t.growing;
                if t.growing {
                    if e.canopy.is_some() {
                        e.fit();
                    }
                    if matches!(growth::age(&e.p), 0 | 500) {
                        e.p["age"] = json!(1);
                    }
                    if e.p == before {
                        e.history.push(before.clone());
                        e.redo.clear();
                    }
                }
            }
            Action::Set(k, v) => {
                if k == "map" {
                    t.comparison = atlas::Mode::Atlas;
                }
                e.p[k] = v.into();
            }
            Action::Toggle(k) => e.p[k] = (!e.p[k].as_bool().unwrap_or(k == "trail")).into(),
            Action::Site(site) => {
                e.p["site"] = site.into();
                if growth::age(&e.p) == 0 {
                    e.p["age"] = 35.into();
                }
            }
            Action::Pool => {
                if e.p["pool"].is_array() {
                    e.p.as_object_mut().unwrap().remove("pool");
                } else {
                    let names: Vec<_> = t
                        .matches(&e)
                        .iter()
                        .map(|&i| &catalog()[i])
                        .filter(|x| matches!(x.kind.as_str(), "tree" | "shrub" | "grass"))
                        .map(|x| x.name.clone())
                        .take(128)
                        .collect();
                    if names.is_empty() {
                        e.status = "No trees, shrubs or grasses match the filter".into();
                        t.notice_time = 4.;
                    } else {
                        e.p["pool"] = json!(names);
                    }
                }
            }
            Action::Undo => {
                if let Some(p) = e.history.pop() {
                    e.redo.push(before.clone());
                    e.p = p;
                }
            }
            Action::Redo => {
                if let Some(p) = e.redo.pop() {
                    e.history.push(before.clone());
                    e.p = p;
                }
            }
            Action::Reset => {
                e.p = e.selected().recipe.clone();
                board.reset();
                let tab = t.tab;
                t.tab(&mut e, tab);
            }
            Action::Shuffle => {
                let seed = e.p["seed"].as_u64().unwrap_or_default() as u32;
                e.p["seed"] = json!(seed.wrapping_mul(1664525).wrapping_add(1013904223) % 1000000);
            }
            #[cfg(target_arch = "wasm32")]
            Action::Load => {
                e.status = web_io::open();
                t.notice_time = 5.;
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::Load => {
                match load(&format!("{}.json", e.base)) {
                    Ok(p) => {
                        e.p = p;
                        modes::initial(&mut t, &mut e);
                        board.reset();
                        e.status = "Recipe loaded".into()
                    }
                    Err(err) => e.status = err,
                }
                t.notice_time = 5.;
            }
            #[cfg(target_arch = "wasm32")]
            Action::Save(ext) => {
                e.status = web_io::save_status(&e, ext);
                t.notice_time = 5.;
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::Save(ext) => {
                let path = match ext {
                    "forest" => format!("{}-forest.glb", e.base),
                    "atlas" => format!("{}-impostor.zip", e.base),
                    _ => format!("{}.{ext}", e.base),
                };
                let r = if ext == "forest" {
                    treegen_forest::glb(&treegen_forest::plan(&e.p))
                        .and_then(|bytes| fs::write(&path, bytes))
                } else if ext == "atlas" {
                    atlas_zip(&e.p, e.lod).and_then(|bytes| fs::write(&path, bytes))
                } else if ext == "levels" {
                    export::levels(&e.base, &e.p)
                } else {
                    export::save(&path, &e.p, e.lod)
                };
                e.status = match r {
                    Ok(()) if ext == "levels" => "Saved LOD 0–2 and recipe".into(),
                    Ok(()) => format!("Saved {path}"),
                    Err(err) => err.to_string(),
                };
                t.notice_time = 5.;
            }
            Action::Select(i) => {
                t.frame_leaf = e.canopy.is_some();
                e.p = catalog()[i].recipe.clone();
                for k in [
                    "workspace",
                    "views",
                    "tileSize",
                    "elevation",
                    "map",
                    "trees",
                    "spacing",
                    "mix",
                    "pool",
                    "shrubs",
                    "grass",
                    "trail",
                    "grouping",
                ] {
                    if let Some(v) = before.get(k) {
                        e.p[k] = v.clone();
                    }
                }
                if t.forest() {
                    for key in ["age", "site"] {
                        if let Some(v) = before.get(key) {
                            e.p[key] = v.clone();
                        }
                    }
                }
                modes::fit(&mut e, t.tab);
                e.draw = false;
            }
            Action::Filter(kind) => {
                e.kind = kind.to_string();
                t.first = 0;
            }
            Action::Style(slug) => {
                board.reset();
                if let Some(preset) = treegen_nodes::preset(slug) {
                    e.p["shader"] = preset.clone();
                } else if let Some(p) = e.p.as_object_mut() {
                    p.remove("shader");
                }
                t.stage = None;
                t.expanded = None;
                t.shader_color = None;
                t.reset_scroll = true;
            }
            Action::Stage(key) => {
                t.stage = Some(key);
                t.expanded = None;
                t.shader_color = None;
                t.reset_scroll = true;
            }
            Action::ShaderColor(p) => {
                t.shader_color = if t.shader_color == Some(p) {
                    None
                } else {
                    Some(p)
                }
            }
            Action::Link(param, index) => {
                if let Err(err) = param.rewire(&mut e.p, index) {
                    e.status = err;
                    t.notice_time = 5.;
                }
            }
            Action::Habit(h) => e.p["habit"] = json!(h),
            Action::Menu(m) => t.menu = m,
            Action::Edit(f) => {
                t.entry = Entry::new(&t.draft(f, &e), f != Field::Search);
                t.focus = Some(f);
            }
            Action::Clear => {
                e.search.clear();
                t.first = 0;
            }
            Action::Fit => modes::fit(&mut e, if t.forest() { Tab::Forest } else { t.tab }),
            Action::Draw => {
                if e.canopy.is_some() {
                    e.fit();
                }
                e.draw = !e.draw;
            }
            Action::Lod(i) => e.lod = i,
            Action::Tab(tab) => t.tab(&mut e, tab),
            Action::Growth => {
                e.p["heightMode"] = json!(if e.p["heightMode"] == "natural" {
                    "scale"
                } else {
                    "natural"
                })
            }
            Action::Color(k) => t.color = if t.color == Some(k) { None } else { Some(k) },
            Action::Page(i) => t.page(i),
            Action::Close => (),
        }
        if before["species"] != e.p["species"] {
            t.reset_scroll = true;
            t.color = None;
            e.draw = false;
        }
        if matches!(a, Action::Undo | Action::Redo) {
            let tab = t.tab;
            let workspace = e.p["workspace"].clone();
            if before["workspace"] != workspace {
                t.tab(&mut e, tab);
            }
            if before["shader"]["name"] != e.p["shader"]["name"] {
                board.reset();
            }
        }
        if !matches!(a, Action::Undo | Action::Redo | Action::Tab(_)) {
            e.record(before);
        }
    }
    // While dragging a geometry control, redraw a cheaper preview. Returning
    // to the requested detail is a single update on pointer release.
    let lod = if t.growing
        || matches!(t.drag, Some(Drag::Slider { bar: Slider { key, .. }, .. }) if !matches!(key, "sun" | "wind" | "anchor"))
    {
        2
    } else {
        e.lod
    };
    if !t.forest() && *last != e.p {
        *last = e.p.clone();
        let recipe = modes::render_recipe(&e.p);
        if plant.recipe != recipe {
            plant.recipe = recipe;
        }
    }
    if e.canopy.is_some() && (plant.lod != lod || plant.is_changed()) {
        t.frame_leaf = true;
    }
    if plant.lod != lod {
        plant.lod = lod;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oak() -> Editor {
        Editor::new(catalog()[0].recipe.clone(), 1)
    }

    #[test]
    fn library_filters_live_without_changing_the_selected_plant() {
        let mut e = oak();
        let mut tools = Tools::default();
        e.kind = "tree".to_owned();
        tools.focus = Some(Field::Search);
        tools.entry = Entry::new("japanese MAPLE", false);
        let indices = tools.matches(&e);
        assert!(
            indices
                .iter()
                .any(|&i| catalog()[i].name == "Japanese Maple")
        );
        assert!(indices.iter().all(|&i| catalog()[i].kind == "tree"));
        assert_eq!(e.selected().name, "English Oak");
        tools.commit(&mut e);
        assert_eq!(tools.matches(&e), indices);
    }

    #[test]
    fn drag_is_one_undo_step_and_clears_redo() {
        let mut e = oak();
        let mut tools = Tools::default();
        let before = e.p.clone();
        e.redo.push(before.clone());
        let bar = Slider {
            target: None,
            key: "branches",
            min: 0.,
            max: 80.,
            integer: true,
        };
        tools.drag = Some(Drag::Slider {
            bar,
            left: 0.,
            width: 100.,
            previous: before.clone(),
        });
        for n in [22., 53., 97.] {
            bar.set(&mut e, n, None);
        }
        tools.end_drag(&mut e);
        assert_eq!(e.p["branches"], 80);
        assert_eq!(e.history, [before]);
        assert!(e.redo.is_empty());
    }

    #[test]
    fn malformed_edits_do_not_corrupt_recipe() {
        let mut e = oak();
        let mut tools = Tools::default();
        tools.sliders.push(Slider {
            target: None,
            key: "radius",
            min: 0.001,
            max: 2.,
            integer: false,
        });
        let before = e.p.clone();
        for (field, text) in [
            (Field::Seed, "-1"),
            (Field::Number("radius"), "NaN"),
            (Field::Hex("leaf"), "#zzzzzz"),
        ] {
            tools.focus = Some(field);
            tools.entry = Entry::new(text, false);
            tools.commit(&mut e);
            assert_eq!(before, e.p);
        }
        assert!(e.history.is_empty());
    }

    #[test]
    fn drawing_appends_strokes_and_preserves_original_sketch() {
        let mut e = oak();
        e.p["branchSketch"] = json!({"trunk":{"points":[[0.,1.,0.]]},"branches":[{"id":7}]});
        let mut t = Tools::default();
        t.drag = Some(Drag::Draw(Vec2::ZERO));
        e.stroke.push([0.1, 0.2, 0.3]);
        t.end_drag(&mut e);
        assert!(e.p["branchSketch"]["trunk"].is_object());
        assert_eq!(e.p["branchSketch"]["branches"][1]["id"], 8);
        assert_eq!(e.history.len(), 1);
    }
}
