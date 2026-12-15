use super::*;
mod atlas;
mod grove;
mod nodes;
mod profile;
type Ui<'w, 's> = Imm<'w, 's, CapsUi>;
const INK: u32 = 0x40544c;
const GREEN: u32 = 0x167653;
const WHITE: u32 = 0xffffff;
fn tint(rgb: u32) -> Color {
    Color::srgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}
fn group(ui: &mut Ui, css: &str, f: impl FnOnce(&mut Ui)) {
    ui.ch()
        .on_spawn_insert(|| (Node::default(), Pickable::IGNORE))
        .on_hash_change_insert("style", &css, || ClassList::new(css))
        .add(f);
}
fn label(ui: &mut Ui, css: &str, text: &str) {
    ui.ch()
        .on_spawn_insert(|| (TextLayout::new_with_no_wrap(), Pickable::IGNORE))
        .on_hash_change_insert("style", &css, || ClassList::new(css))
        .text(text);
}
fn icon(ui: &mut Ui, assets: &AssetServer, name: &str, color: u32, css: &str) {
    ui.ch()
        .on_spawn_insert(|| Pickable::IGNORE)
        .on_hash_change_insert("mask", &(name, color, css), || {
            (
                ClassList::new(css),
                ImageNode {
                    image: assets.load(format!("embedded://treegen/ui_assets/{name}.png")),
                    color: tint(color),
                    ..default()
                },
            )
        });
}
fn inline(ui: &mut Ui, css: &str, style: String) {
    ui.ch()
        .on_spawn_insert(|| (Node::default(), ClassList::new(css), Pickable::IGNORE))
        .on_hash_change_insert("inline", &style, || InlineStyle::new(&style));
}
pub(super) fn capital(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}
fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!(
            "{}…",
            s.chars().take(n.saturating_sub(1)).collect::<String>()
        )
    } else {
        s.into()
    }
}
fn count(value: usize) -> String {
    let mut s = value.to_string();
    for n in (1..s.len()).rev().skip(2).step_by(3) {
        s.insert(n, ',');
    }
    s
}
struct View<'a> {
    profiler: &'a super::profiler::Profiler,
    timing: &'a super::timing::Timing,
    board: &'a Board,
    atlas: &'a super::atlas::AtlasPreview,
    grove: Option<&'a treegen_forest::Forest>,
    assets: &'a AssetServer,
    e: &'a Editor,
    t: &'a mut Tools,
}
impl View<'_> {
    fn button(
        &mut self,
        ui: &mut Ui,
        a: Action,
        css: &str,
        tip: &str,
        inner: impl FnOnce(&mut Ui),
    ) {
        let mut button = ui
            .ch_id(a)
            .on_spawn_insert(|| Button)
            .on_hash_change_insert("class", &css, || ClassList::new(css))
            .add(inner);
        if button.primary_clicked() {
            self.t.pending = Some(a);
        }
        if !tip.is_empty() && button.hovered() {
            self.t.tip = tip.to_owned();
        }
    }
    fn tool(&mut self, ui: &mut Ui, a: Action, css: &str, mask: &str, text: &str, tip: &str) {
        let assets = self.assets;
        let color = if css.contains("primary") {
            WHITE
        } else if css.contains("off") {
            0xadb8b3
        } else if css.contains("selected") {
            GREEN
        } else {
            INK
        };
        self.button(ui, a, css, tip, |ui| {
            if !mask.is_empty() {
                icon(ui, assets, mask, color, "icon");
            }
            if !text.is_empty() {
                label(ui, "button-label", text);
            }
        });
    }
    fn field(
        &mut self,
        ui: &mut Ui,
        f: Field,
        css: &str,
        value: &str,
        mask: &str,
        prompt: &str,
        max: usize,
    ) {
        let assets = self.assets;
        let active = self.t.focus == Some(f);
        let text = if active {
            self.t.entry.display(max)
        } else if value.is_empty() {
            prompt.into()
        } else {
            short(value, max)
        };
        self.button(
            ui,
            Action::Edit(f),
            &format!("field {css} {}", if active { "editing" } else { "" }),
            prompt,
            |ui| {
                if !mask.is_empty() {
                    icon(ui, assets, mask, 0x63766b, "icon");
                }
                label(
                    ui,
                    if !active && value.is_empty() {
                        "muted"
                    } else {
                        "field-text"
                    },
                    &text,
                );
            },
        );
    }
    fn header(&mut self, ui: &mut Ui) {
        let a = self.assets;
        let e = self.e;
        group(ui, "header", |ui| {
            group(ui, "brand", |ui| {
                group(ui, "logo", |ui| icon(ui, a, "leaf", WHITE, "brand-icon"));
                label(ui, "wordmark", "TreeGen");
                label(ui, "studio", "Studio");
            });
            group(ui, "navigation", |ui| {
                for (tab, label) in [
                    (Tab::Shape, "Plant"),
                    (Tab::Nodes, "Nodes"),
                    (Tab::Forest, "Forest"),
                    (Tab::Impostor, "Impostor"),
                    (Tab::Profile, "Profiler"),
                ] {
                    let current = self.t.tab == tab
                        || tab == Tab::Shape && matches!(self.t.tab, Tab::Material | Tab::Scene);
                    self.tool(
                        ui,
                        Action::Tab(tab),
                        if current { "nav active" } else { "nav" },
                        "",
                        label,
                        "Switch workspace",
                    );
                }
            });
            group(ui, "spacer", |_| {});
            group(ui, "row", |ui| {
                self.tool(
                    ui,
                    Action::Undo,
                    if e.history.is_empty() {
                        "square off"
                    } else {
                        "square"
                    },
                    "undo-2",
                    "",
                    "Undo   Ctrl+Z",
                );
                self.tool(
                    ui,
                    Action::Redo,
                    if e.redo.is_empty() {
                        "square off"
                    } else {
                        "square"
                    },
                    "redo-2",
                    "",
                    "Redo   Ctrl+Shift+Z",
                );
                self.tool(
                    ui,
                    Action::Reset,
                    "square",
                    "rotate-ccw",
                    "",
                    "Restore the species preset",
                );
            });
            group(ui, "divider", |_| {});
            group(ui, "row", |ui| {
                label(ui, "muted", "Seed");
                self.field(
                    ui,
                    Field::Seed,
                    "seed",
                    &e.p["seed"].to_string(),
                    "",
                    "Edit the random seed",
                    10,
                );
                self.tool(
                    ui,
                    Action::Shuffle,
                    "square light",
                    "shuffle",
                    "",
                    "Shuffle seed",
                );
            });
            group(ui, "spacer", |_| {});
            self.field(
                ui,
                Field::File,
                "filename",
                &e.base,
                "file-json",
                "Filename without extension",
                17,
            );
            self.tool(
                ui,
                Action::Load,
                "plain",
                "folder-open",
                "Open",
                "Open JSON   Ctrl+O",
            );
            self.tool(
                ui,
                Action::Save("json"),
                "light",
                "save",
                "Save",
                "Save JSON   Ctrl+S",
            );
            self.button(
                ui,
                Action::Menu(Menu::Export),
                "primary",
                "Export mesh or LOD set",
                |ui| {
                    icon(ui, a, "download", WHITE, "icon");
                    label(ui, "button-label", "Export");
                    icon(ui, a, "chevron-down", WHITE, "minor-icon");
                },
            );
        });
    }
    fn library(&mut self, ui: &mut Ui) {
        let a = self.assets;
        let e = self.e;
        let matches = self.t.matches(e);
        let total = matches.len();
        let rows = self.t.rows;
        self.t.first = self.t.first.min(total.saturating_sub(rows));
        let first = self.t.first;
        group(ui, "library", |ui| {
            group(ui, "library-header", |ui| {
                group(ui, "title-row", |ui| {
                    label(ui, "heading", "Asset library");
                    label(ui, "badge", &count(total));
                });
                group(ui, "search-row", |ui| {
                    self.field(
                        ui,
                        Field::Search,
                        "search",
                        &e.search,
                        "search",
                        "Search assets",
                        25,
                    );
                    if !e.search.is_empty() || self.t.focus == Some(Field::Search) {
                        self.tool(ui, Action::Clear, "clear", "x", "", "Clear search");
                    }
                });
                self.button(
                    ui,
                    Action::Menu(Menu::Kind),
                    "filter light",
                    "Filter by asset type",
                    |ui| {
                        icon(ui, a, "list-filter", INK, "icon");
                        label(
                            ui,
                            "field-text",
                            &if e.kind == "All" {
                                "All categories".into()
                            } else {
                                capital(&e.kind)
                            },
                        );
                        group(ui, "spacer", |_| {});
                        icon(ui, a, "chevron-down", INK, "minor-icon");
                    },
                );
                group(ui, "tabs library-kinds", |ui| {
                    for (key, name) in [
                        ("All", "All"),
                        ("tree", "Trees"),
                        ("shrub", "Shrubs"),
                        ("grass", "Grass"),
                    ] {
                        self.tool(
                            ui,
                            Action::Filter(key),
                            if e.kind == key { "tab active" } else { "tab" },
                            "",
                            name,
                            "Show this category",
                        );
                    }
                });
            });
            group(ui, "items", |ui| {
                if matches.is_empty() {
                    label(ui, "muted", "No matching assets");
                }
                for &i in matches.iter().skip(first).take(rows) {
                    let p = &catalog()[i];
                    let chosen = e.p["species"] == p.name;
                    let latin = if p.latin.is_empty() {
                        &p.group
                    } else {
                        &p.latin
                    };
                    self.button(
                        ui,
                        Action::Select(i),
                        if chosen { "item selected" } else { "item" },
                        &format!("{}   /   {}", p.name, latin),
                        |ui| {
                            group(ui, "thumb", |ui| {
                                ui.ch().on_spawn_insert(|| {
                                    let min = Vec2::new((i % 38) as f32, (i / 38) as f32) * 52.;
                                    (
                                        ImageNode {
                                            image: a.load(if cfg!(target_arch = "wasm32") {
                                                "specimens.png"
                                            } else {
                                                "embedded://treegen/specimens.png"
                                            }),
                                            rect: Some(Rect::from_corners(
                                                min,
                                                min + Vec2::splat(52.),
                                            )),
                                            ..default()
                                        },
                                        Pickable::IGNORE,
                                        ClassList::new("specimen"),
                                    )
                                });
                            });
                            group(ui, "item-title", |ui| {
                                label(
                                    ui,
                                    "item-name",
                                    &short(&p.name, if chosen { 20 } else { 23 }),
                                );
                                label(ui, "latin", &short(latin, if chosen { 23 } else { 26 }));
                            });
                            if chosen {
                                icon(ui, a, "check", GREEN, "icon");
                            }
                        },
                    );
                }
            });
            group(ui, "pager", |ui| {
                label(
                    ui,
                    "muted",
                    &format!(
                        "{}–{} of {}",
                        (first + 1).min(total),
                        (first + rows).min(total),
                        count(total)
                    ),
                );
                group(ui, "spacer", |_| {});
                self.tool(
                    ui,
                    Action::Page(-(rows as i32)),
                    "square",
                    "chevron-left",
                    "",
                    "Previous page",
                );
                self.tool(
                    ui,
                    Action::Page(rows as i32),
                    "square",
                    "chevron-right",
                    "",
                    "Next page",
                );
            });
        });
    }
    fn slider(&mut self, ui: &mut Ui, key: Key, name: &str, min: f32, max: f32, integer: bool) {
        self.slider_control(
            ui,
            name,
            Slider {
                target: None,
                key,
                min,
                max,
                integer,
            },
        );
    }
    fn slider_control(&mut self, ui: &mut Ui, name: &str, s: Slider) {
        let Slider {
            target,
            key,
            min,
            max,
            integer,
        } = s;
        self.t.sliders.push(s);
        let v = s.read(self.e, self.t.color);
        let value = if integer {
            format!("{v:.0}")
        } else if max <= 0.5 || min < 0.01 && v.abs() < 0.1 {
            format!("{v:.3}")
        } else {
            format!("{v:.2}")
        };
        let percent = ((v - min) / (max - min)).clamp(0., 1.) * 100.;
        ui.ch_id((key, target, min.to_bits(), max.to_bits()))
            .on_spawn_insert(|| (Node::default(), ClassList::new("control"), Pickable::IGNORE))
            .add(|ui| {
                label(ui, "param", name);
                ui.ch()
                    .on_spawn_insert(|| (Button, s, ClassList::new("slider")))
                    .add(|ui| {
                        group(ui, "track", |ui| {
                            inline(ui, "fill", format!("width: {percent:.3}%"));
                            inline(ui, "knob", format!("left: {percent:.3}%"));
                        });
                    });
                self.field(
                    ui,
                    target
                        .filter(|p| p.name == key)
                        .map(Field::Shader)
                        .unwrap_or(Field::Number(key)),
                    "number",
                    &value,
                    "",
                    "Click to type a value",
                    8,
                );
            });
    }
    fn paint(&mut self, ui: &mut Ui, k: Key, name: &str) {
        let color = self.e.p[k].as_str().unwrap_or("#59852e");
        let open = self.t.color == Some(k);
        ui.ch_id(k)
            .on_spawn_insert(|| (Node::default(), ClassList::new("colors"), Pickable::IGNORE))
            .add(|ui| {
                group(ui, "control", |ui| {
                    label(ui, "param", name);
                    self.button(
                        ui,
                        Action::Color(k),
                        "swatch",
                        "Adjust RGB channels",
                        |ui| {
                            let [r, g, b] = rgb(&self.e.p, k);
                            inline(
                                ui,
                                "sample",
                                format!("background-color: #{r:02x}{g:02x}{b:02x}"),
                            );
                        },
                    );
                    self.field(
                        ui,
                        Field::Hex(k),
                        "hex",
                        &color.to_uppercase(),
                        "",
                        "Enter a hex colour",
                        9,
                    );
                });
                if open {
                    for (key, name) in [("red", "Red"), ("green", "Green"), ("blue", "Blue")] {
                        self.slider(ui, key, name, 0., 255., true);
                    }
                }
            });
    }
    fn inspector(&mut self, ui: &mut Ui) {
        let a = self.assets;
        let e = self.e;
        let p = e.selected();
        let kind = p.kind.as_str();
        let wood = matches!(kind, "tree" | "shrub" | "bamboo" | "plantation");
        let tab = self.t.tab;
        group(ui, "inspector", |ui| {
            group(ui, "side-head", |ui| {
                group(ui, "title-row", |ui| {
                    icon(ui, a, "sliders-horizontal", GREEN, "icon");
                    label(
                        ui,
                        "heading",
                        match tab {
                            Tab::Impostor => "Impostor baker",
                            Tab::Forest => "Forest",
                            _ => "Inspector",
                        },
                    );
                });
                if matches!(tab, Tab::Forest | Tab::Impostor) {
                    return;
                }
                group(ui, "tabs", |ui| {
                    for (id, text) in [
                        (Tab::Shape, "Shape"),
                        (Tab::Material, "Materials"),
                        (Tab::Scene, "Scene"),
                    ] {
                        self.tool(
                            ui,
                            Action::Tab(id),
                            if tab == id { "tab active" } else { "tab" },
                            "",
                            text,
                            "",
                        );
                    }
                });
            });
            ui.ch_id((tab, kind))
                .on_spawn_insert(|| {
                    (
                        Node::default(),
                        ClassList::new("scroll"),
                        ScrollPosition::default(),
                        Inspector,
                    )
                })
                .add(|ui| match tab {
                    Tab::Nodes | Tab::Profile => (),
                    Tab::Impostor => self.atlas_settings(ui),
                    Tab::Forest => {
                        self.forest_settings(ui);
                        if kind == "tree" {
                            self.age_panel(ui);
                        }
                    }
                    Tab::Shape => {
                        if kind == "tree" {
                            self.age_panel(ui);
                        }
                        if kind == "grass" {
                            label(ui, "section", "Grass tuft");
                            self.slider(ui, "blades", "Blades", 4., 160., true);
                            self.slider(ui, "tuftWidth", "Width (m)", 0.04, 1.5, false);
                            self.slider(ui, "bend", "Bend", 0., 1., false);
                        }
                        if kind == "shrub" {
                            label(ui, "section", "Shrub form");
                            self.slider(ui, "stems", "Stems", 2., 14., true);
                            self.slider(ui, "shrubWidth", "Width", 0.3, 2., false);
                        }
                        if kind == "tree" {
                            group(ui, "control", |ui| {
                                label(ui, "param", "Habit");
                                self.button(
                                    ui,
                                    Action::Menu(Menu::Habit),
                                    "light habit",
                                    "Growth habit",
                                    |ui| {
                                        label(
                                            ui,
                                            "field-text",
                                            &capital(e.p["habit"].as_str().unwrap_or("natural")),
                                        );
                                        group(ui, "spacer", |_| {});
                                        icon(ui, a, "chevron-down", INK, "minor-icon");
                                    },
                                );
                            });
                        }
                        label(ui, "section", if wood { "Trunk" } else { "Form" });
                        self.slider(ui, "height", "Height (m)", 0.05, 65., false);
                        if kind == "rock" {
                            self.slider(ui, "width", "Width", 0.1, 4., false);
                            self.slider(ui, "depth", "Depth", 0.1, 4., false);
                            self.slider(ui, "roundness", "Roundness", 0.1, 1., false);
                        } else {
                            self.slider(ui, "spread", "Spread", 0.05, 1.6, false);
                        }
                        if wood {
                            for (key, name, min, max) in [
                                ("radius", "Radius", 0.001, 2.),
                                ("lean", "Lean", -0.6, 0.6),
                                ("bend", "Bend", 0., 2.),
                                ("flare", "Flare", 0., 2.),
                                ("surfaceRoots", "Roots", 0., 1.),
                            ] {
                                self.slider(ui, key, name, min, max, false);
                            }
                            let natural = e.p["heightMode"] == "natural";
                            self.button(
                                ui,
                                Action::Growth,
                                "growth",
                                "Scale crown and leaves with tree height",
                                |ui| {
                                    label(ui, "field-text", "Natural growth");
                                    group(ui, "spacer", |_| {});
                                    group(ui, if natural { "switch on" } else { "switch" }, |ui| {
                                        group(ui, "toggle", |_| {})
                                    });
                                },
                            );
                            group(ui, "rule", |_| {});
                            label(ui, "section", "Branches");
                            self.slider(ui, "branches", "Count", 0., 80., true);
                            self.slider(ui, "forks", "Forks", 0., 14., true);
                            for (key, name, min, max) in [
                                ("start", "Start", 0., 0.97),
                                ("lift", "Lift", -0.2, 1.2),
                                ("twist", "Twist", 0., 1.5),
                                ("droop", "Droop", 0., 1.),
                                ("tipRadius", "Tip radius", 0.005, 0.4),
                            ] {
                                self.slider(ui, key, name, min, max, false);
                            }
                        }
                    }
                    Tab::Material => {
                        if kind == "rock" {
                            label(ui, "section", "Stone");
                            self.paint(ui, "matrix", "Matrix");
                            self.paint(ui, "mineral", "Mineral");
                        } else {
                            if wood {
                                label(ui, "section", "Bark");
                                self.paint(ui, "bark", "Colour");
                                self.slider(ui, "ridges", "Ridges", 0., 2., false);
                                self.slider(ui, "barkDetail", "Bark detail", 0., 1., false);
                                self.slider(ui, "barkScale", "Grain scale", 0.25, 4., false);
                                self.slider(ui, "weathering", "Weathering", 0., 1., false);
                                group(ui, "control", |ui| {
                                    label(ui, "param", "Pattern");
                                    self.tool(
                                        ui,
                                        Action::BarkCycle,
                                        "light habit",
                                        "shuffle",
                                        &capital(e.p["barkType"].as_str().unwrap_or("smooth")),
                                        "Choose the next bark family",
                                    );
                                });
                                self.tool(
                                    ui,
                                    Action::BarkFocus,
                                    "light",
                                    "focus",
                                    "Inspect bark",
                                    "Frame the lower trunk",
                                );
                            }
                            label(ui, "section", "Foliage");
                            self.paint(ui, "leaf", "Leaves");
                            self.paint(ui, "tips", "Tips");
                            if !matches!(
                                kind,
                                "grass"
                                    | "marsh"
                                    | "shore"
                                    | "moss"
                                    | "crop"
                                    | "succulent"
                                    | "cactus"
                                    | "fungus"
                            ) {
                                for (key, name, min, max) in [
                                    ("density", "Density", 0., 2.),
                                    ("leafSize", "Leaf size", 0.02, 1.),
                                    ("leafWidth", "Width", 0.05, 0.9),
                                    ("variation", "Variation", 0., 1.),
                                    ("autumn", "Autumn", 0., 1.),
                                    ("leafRoughness", "Roughness", 0.1, 1.),
                                ] {
                                    self.slider(ui, key, name, min, max, false);
                                }
                                if leaf::Leaf::from_recipe(&e.p).is_some() {
                                    self.slider(ui, "leafFold", "Fold", -0.25, 0.42, false);
                                    self.slider(ui, "leafCurl", "Tip curl", -0.4, 0.4, false);
                                    self.slider(ui, "leafTwist", "Twist", -0.8, 0.8, false);
                                    self.slider(ui, "veins", "Veins", 0., 1., false);
                                    self.slider(ui, "transmission", "Backlight", 0., 2., false);
                                }
                                self.paint(ui, "autumnColour", "Autumn");
                            }
                        }
                        label(ui, "section", "Surface");
                        self.slider(ui, "roughness", "Roughness", 0.1, 1., false);
                    }
                    Tab::Scene => {
                        label(ui, "section", "Lighting & motion");
                        self.slider(ui, "sun", "Sun angle", 0., std::f32::consts::TAU, false);
                        self.slider(ui, "wind", "Wind", 0., 1., false);
                        label(ui, "section", "View controls");
                        for (k, v) in [
                            ("Orbit", "Left drag"),
                            ("Pan", "Right drag"),
                            ("Zoom", "Mouse wheel"),
                            ("Fit view", "F"),
                            ("Draw branch", "B"),
                            ("Search", "Ctrl + F"),
                        ] {
                            group(ui, "control", |ui| {
                                label(ui, "param", k);
                                label(ui, "muted", v);
                            });
                        }
                    }
                });
        });
    }
    fn viewport(&mut self, ui: &mut Ui) {
        let e = self.e;
        group(ui, "center", |ui| {
            ui.ch().on_spawn_insert(|| {
                (
                    Node::default(),
                    ClassList::new("canvas"),
                    Interaction::None,
                    Canvas,
                )
            });
            group(ui, "toolbar", |ui| {
                if self.t.forest() {
                    group(ui, "cluster forest-label", |ui| {
                        icon(ui, self.assets, "trees", GREEN, "icon");
                        label(
                            ui,
                            "button-label",
                            &format!("{} instances", self.grove.map_or(0, |g| g.instances.len())),
                        );
                    });
                } else {
                    group(ui, "cluster", |ui| {
                        for (i, n) in ["Fine", "Balanced", "Low"].iter().enumerate() {
                            self.tool(
                                ui,
                                Action::Lod(i as u8),
                                if e.lod == i as u8 {
                                    "mode selected"
                                } else {
                                    "mode"
                                },
                                "",
                                n,
                                "Mesh detail",
                            );
                        }
                    });
                }
                group(ui, "spacer", |_| {});
                if matches!(self.t.tab, Tab::Shape | Tab::Material | Tab::Scene)
                    && matches!(
                        e.selected().kind.as_str(),
                        "tree" | "shrub" | "bamboo" | "plantation" | "grass"
                    )
                {
                    self.tool(
                        ui,
                        Action::FoliageFocus,
                        if e.canopy.is_some() {
                            "float selected"
                        } else {
                            "float"
                        },
                        "leaf",
                        "Inspect leaves",
                        "Orbit a shoot up close   L",
                    );
                }
                self.tool(ui, Action::Fit, "float", "focus", "Fit", "Reset camera   F");
                if e.selected().kind == "tree" && !self.t.forest() && self.t.tab != Tab::Impostor {
                    self.tool(
                        ui,
                        Action::Draw,
                        if e.draw { "float selected" } else { "float" },
                        "pencil",
                        "Draw branch",
                        "Draw branch   B",
                    );
                }
            });
            if e.draw {
                ui.ch_id("draw-options")
                    .on_spawn_insert(|| {
                        (
                            Node::default(),
                            ClassList::new("draw-options"),
                            Pickable::IGNORE,
                        )
                    })
                    .add(|ui| self.slider(ui, "anchor", "Attach at", 0.02, 0.98, false));
            }
            let p = e.selected();
            group(ui, "caption", |ui| {
                label(ui, "species", &short(&p.name, 36));
                label(ui, "botanical", &short(&p.latin, 45));
            });
        });
    }
    fn menu(&mut self, ui: &mut Ui) {
        let m = self.t.menu;
        if m == Menu::None {
            return;
        }
        self.button(ui, Action::Close, "backdrop", "", |_| {});
        let css = match m {
            Menu::Palette => "popup palette",
            Menu::Kind => "popup categories",
            Menu::Habit => "popup habits",
            Menu::Style => "popup styles",
            _ => "popup exports",
        };
        ui.ch_id(m)
            .on_spawn_insert(|| (Node::default(), ClassList::new(css)))
            .add(|ui| match m {
                Menu::Palette => self.palette(ui),
                Menu::Style => self.style_choices(ui),
                Menu::Kind => {
                    let kinds = catalog()
                        .iter()
                        .map(|p| p.kind.as_str())
                        .collect::<std::collections::BTreeSet<_>>();
                    for k in std::iter::once("All").chain(kinds) {
                        self.tool(
                            ui,
                            Action::Filter(k),
                            if self.e.kind == k {
                                "choice selected"
                            } else {
                                "choice"
                            },
                            "",
                            &capital(k),
                            "",
                        );
                    }
                }
                Menu::Habit => {
                    for h in HABITS {
                        self.tool(
                            ui,
                            Action::Habit(h),
                            if self.e.p["habit"] == h {
                                "choice selected"
                            } else {
                                "choice"
                            },
                            "",
                            &capital(h),
                            "",
                        );
                    }
                }
                Menu::Export => {
                    for (id, mask, text) in [
                        ("glb", "box", "Plant GLB"),
                        ("forest", "trees", "Forest GLB"),
                        ("atlas", "image", "Impostor maps (.zip)"),
                        ("obj", "move-3d", "Wavefront (.obj)"),
                        ("levels", "layers", "All LODs + recipe"),
                        #[cfg(target_arch = "wasm32")]
                        ("rust", "file-json", "Rust workspace (.zip)"),
                    ] {
                        if id != "rust" || option_env!("TREEGEN_BUNDLE_SOURCE") != Some("0") {
                            self.tool(ui, Action::Save(id), "choice", mask, text, "");
                        }
                    }
                }
                Menu::None => (),
            });
    }
}
pub(super) fn render(
    ctx: ImmCtx<CapsUi>,
    e: Res<Editor>,
    mut t: ResMut<Tools>,
    assets: Res<AssetServer>,
    profiler: Res<super::profiler::Profiler>,
    timing: Res<super::timing::Timing>,
    scale: Res<UiScale>,
    plant: Single<&Plant, With<Specimen>>,
    board: Res<Board>,
    atlas: Res<super::atlas::AtlasPreview>,
    grove: Query<&treegen_render::forest::Grove>,

    win: Single<&Window>,
) {
    let triangles = profiler.stats.triangles;
    t.tip.clear();
    t.sliders.clear();
    let mut view = View {
        profiler: &profiler,
        timing: &timing,
        board: &board,
        atlas: &atlas,
        grove: grove.single().ok().map(|g| &g.0),
        e: &e,
        t: &mut t,
        assets: &assets,
    };
    ctx.build_immediate_root("treegen")
        .ch()
        .on_spawn_insert(|| {
            (
                Node::default(),
                ClassList::new("app"),
                NodeStyleSheet::new(assets.load("embedded://treegen/studio.css")),
            )
        })
        .add(|ui| {
            view.header(ui);
            let page = match view.t.tab {
                Tab::Forest if view.grove.is_some() => 1,
                Tab::Forest => 4,
                Tab::Nodes => 2,
                Tab::Profile if view.t.forest() => 7,
                Tab::Profile => 6,
                Tab::Impostor if view.t.atlas_grid() => 3,
                Tab::Impostor => 5,
                _ => 0,
            };
            ui.ch_id(("workspace", page))
                .on_spawn_insert(|| {
                    (
                        Node::default(),
                        ClassList::new("workspace"),
                        Pickable::IGNORE,
                    )
                })
                .add(|ui| {
                    if view.t.tab == Tab::Profile {
                        view.performance(ui);
                    } else if view.t.graph() {
                        view.graph_board(ui);
                    } else {
                        view.library(ui);
                        if view.t.atlas_grid() {
                            view.atlas_view(ui);
                        } else {
                            view.viewport(ui);
                        }
                        view.inspector(ui);
                    }
                });
            group(ui, "status", |ui| {
                icon(ui, &assets, "box", INK, "minor-icon");
                let live = view.t.billboard() && atlas.live();
                label(
                    ui,
                    "small",
                    &format!("{} triangles", count(if live { 2 } else { triangles })),
                );
                label(
                    ui,
                    "small",
                    &if live {
                        "  /   Impostor".to_owned()
                    } else {
                        format!("  /   LOD {}", if view.t.forest() { 2 } else { plant.lod })
                    },
                );
                group(ui, "spacer", |_| {});
                let info = if view.t.notice_time > 0. {
                    &e.status
                } else if !view.t.tip.is_empty() {
                    &view.t.tip
                } else if view.t.tab == Tab::Profile {
                    &view.profiler.adapter_label
                } else if view.t.graph() {
                    "Drag sockets to connect   ·   Right-click input to unlink   ·   Scroll to zoom"
                } else if view.t.tab == Tab::Impostor && atlas.updating {
                    "Baking views…"
                } else if view.t.atlas_grid() {
                    "Select a tile to inspect a view"
                } else if e.draw {
                    "Drag a stroke from the trunk    /    Esc to exit"
                } else {
                    "Drag to orbit      ·      Right drag to pan      ·      Scroll to zoom"
                };
                label(ui, "small", &short(info, 78));
                group(ui, "spacer", |_| {});
                // Preserve sibling identity when readbacks begin or the active tab changes.
                let rate = if view.t.tab != Tab::Profile && timing.samples > 0 {
                    let backend = if live {
                        ""
                    } else if profiler.stats.gpu.instances == 0 {
                        "Mesh   ·   "
                    } else if profiler.stats.gpu.instances == profiler.stats.instances {
                        "GPU   ·   "
                    } else {
                        "Mixed   ·   "
                    };
                    format!(
                        "{backend}{:.1} ms    ·    {:.1} fps     ",
                        timing.frame_ms, timing.fps
                    )
                } else {
                    String::new()
                };
                label(ui, "small", &rate);
                icon(ui, &assets, "wind", INK, "minor-icon");
                if live {
                    label(ui, "small", "Baked pose");
                } else {
                    label(ui, "small", &format!("Wind   {:.0}%", e.wind * 100.));
                }
            });
            if let Some(Drag::Draw(origin)) = &view.t.drag {
                let rot = Quat::from_rotation_y(e.yaw) * Quat::from_rotation_x(-e.pitch);
                for point in &e.stroke {
                    let v = rot.inverse() * Vec3::from(*point);
                    let p = *origin / scale.0
                        + Vec2::new(v.x, -v.y) * 10. * e.zoom * win.height() / scale.0 / 19.88;
                    inline(ui, "dot", format!("left: {}px; top: {}px", p.x, p.y));
                }
            }
            view.menu(ui);
        });
}
