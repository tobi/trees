//! The same schema the compiler validates drives the editable controls.
use super::*;
use treegen_nodes::{PRESETS, preset, schema};

impl View<'_> {
    pub(super) fn style_choices(&mut self, ui: &mut Ui) {
        let graph = graph(&self.e.p);
        for (slug, name) in std::iter::once(("", "Original")).chain(PRESETS.iter().copied()) {
            let active = if slug.is_empty() {
                self.e.p["shader"].is_null() || self.e.p["shader"] == false
            } else {
                preset(slug).is_some_and(|v| v["name"] == graph["name"])
            };
            self.tool(
                ui,
                Action::Style(slug),
                if active { "choice selected" } else { "choice" },
                "",
                name,
                "Apply this shader graph",
            );
        }
    }
    pub(super) fn palette(&mut self, ui: &mut Ui) {
        let stage = self.t.stage.unwrap_or("leaf");
        let table = treegen_nodes::schema().as_object().unwrap();
        let groups = [
            &["Inputs", "Constants"][..],
            &["Math", "Pattern"][..],
            &["Colour", "Material"][..],
        ];
        for sets in groups {
            group(ui, "picker-column", |ui| {
                for category in sets {
                    let mut title = false;
                    for (name, s) in table {
                        if s["category"] != *category
                            || !treegen_nodes::edit::available(stage, name)
                        {
                            continue;
                        }
                        if !title {
                            label(ui, "picker-title", category);
                            title = true;
                        }
                        self.tool(
                            ui,
                            Action::Graph(Cmd::Add(name.as_str())),
                            "choice picker-choice",
                            "plus",
                            s["label"].as_str().unwrap_or(name),
                            "Add a node to this stage",
                        );
                    }
                }
            });
        }
    }
    pub(super) fn graph_board(&mut self, ui: &mut Ui) {
        let a = self.assets;
        let p = board::active(&self.e.p);
        let stage = self.t.stage.unwrap_or("leaf");
        let list = p[stage].as_array().map(Vec::as_slice).unwrap_or_default();
        let muted = p["output"][stage] == false;
        let board = self.board;
        group(ui, "graph-work", |ui| {
            group(ui, "graph-toolbar", |ui| {
                icon(ui, a, "layers", GREEN, "icon");
                label(ui, "heading", "Shader graph");
                group(ui, "tabs board-tabs", |ui| {
                    for (key, name) in [("leaf", "Leaves"), ("bark", "Bark"), ("vertex", "Vertex")]
                    {
                        self.tool(
                            ui,
                            Action::Stage(key),
                            if key == stage { "tab active" } else { "tab" },
                            "",
                            name,
                            "Switch graph stage",
                        );
                    }
                });
                group(ui, "spacer", |_| {});
                self.tool(
                    ui,
                    Action::Graph(Cmd::Mute),
                    if muted { "light selected" } else { "plain" },
                    "",
                    if muted { "Enable stage" } else { "Bypass" },
                    "Toggle this stage",
                );
                self.tool(
                    ui,
                    Action::Graph(Cmd::Arrange),
                    "light",
                    "layers",
                    "Arrange",
                    "Automatically lay out the graph",
                );
                self.tool(
                    ui,
                    Action::Menu(Menu::Palette),
                    "primary",
                    "plus",
                    "Add node",
                    "Browse nodes   A",
                );
            });
            group(ui, "board-plane", |ui| {
                ui.ch_id("wire-image").on_spawn_insert(|| {
                    (
                        ImageNode::new(board.image.clone()),
                        ClassList::new("board-image"),
                        Pickable::IGNORE,
                    )
                });
                if list.is_empty() {
                    label(ui, "section", "Empty stage. Add a node to begin.");
                }
                group(ui, "cluster board-zoom", |ui| {
                    self.tool(
                        ui,
                        Action::Graph(Cmd::Zoom(false)),
                        "square",
                        "minus",
                        "",
                        "Zoom out",
                    );
                    label(ui, "zoom-value", &format!("{:.0}%", board.zoom * 100.));
                    self.tool(
                        ui,
                        Action::Graph(Cmd::Zoom(true)),
                        "square",
                        "plus",
                        "",
                        "Zoom in",
                    );
                    group(ui, "divider", |_| {});
                    self.tool(
                        ui,
                        Action::Graph(Cmd::Fit),
                        "square",
                        "focus",
                        "",
                        "Fit graph   F",
                    );
                });
                group(ui, "cluster legend", |ui| {
                    if muted {
                        label(ui, "button-label", "Stage bypassed");
                    }
                    group(ui, "legend-color", |_| {});
                    label(ui, "small", "Colour");
                    group(ui, "legend-value", |_| {});
                    label(ui, "small", "Value");
                    group(ui, "divider", |_| {});
                    label(ui, "small", &format!("{} nodes", list.len()));
                });
            });
        });
        group(ui, "graph-dock", |ui| {
            group(ui, "graph-toolbar", |ui| {
                let name = if self.e.p["shader"].is_null() {
                    "Original"
                } else {
                    p["name"].as_str().unwrap_or("Custom")
                };
                self.button(
                    ui,
                    Action::Menu(Menu::Style),
                    "light graph-picker",
                    "Choose a shader graph",
                    |ui| {
                        icon(ui, a, "layers", GREEN, "icon");
                        label(ui, "button-label", name);
                        group(ui, "spacer", |_| {});
                        icon(ui, a, "chevron-down", INK, "minor-icon");
                    },
                );
            });
            group(ui, "graph-live", |ui| {
                ui.ch_id("live").on_spawn_insert(|| {
                    (
                        Node::default(),
                        ClassList::new("canvas"),
                        Interaction::None,
                        Canvas,
                    )
                });
                group(ui, "preview-tools", |ui| {
                    self.tool(ui, Action::Fit, "square light", "focus", "", "Fit preview");
                    if stage == "bark" {
                        self.tool(
                            ui,
                            Action::BarkFocus,
                            "square light",
                            "search",
                            "",
                            "Inspect bark",
                        );
                    }
                });
                group(ui, "preview-caption", |ui| {
                    label(ui, "small", &short(&self.e.selected().name, 31))
                });
            });
            ui.ch_id(("node-scroll", stage, self.t.expanded))
                .on_spawn_insert(|| {
                    (
                        Node::default(),
                        ClassList::new("scroll props"),
                        ScrollPosition::default(),
                        Inspector,
                    )
                })
                .add(|ui| {
                    self.properties(ui);
                    group(ui, "rule", |_| {});
                    self.button(
                        ui,
                        Action::Graph(Cmd::Unlit),
                        "growth",
                        "Use baked colour without scene lighting",
                        |ui| {
                            label(ui, "field-text", "Unlit material");
                            group(ui, "spacer", |_| {});
                            group(
                                ui,
                                if p["output"]["unlit"] == true {
                                    "switch on"
                                } else {
                                    "switch"
                                },
                                |ui| group(ui, "toggle", |_| {}),
                            );
                        },
                    );
                    if stage == "bark" {
                        self.slider(ui, "barkDetail", "Bark detail", 0., 1., false);
                    }
                    self.tool(
                        ui,
                        Action::Graph(Cmd::New),
                        "light graph-new",
                        "plus",
                        "New graph",
                        "Start with a neutral graph",
                    );
                });
        });
    }
    fn properties(&mut self, ui: &mut Ui) {
        let stage = self.t.stage.unwrap_or("leaf");
        let g = board::active(&self.e.p);
        let list = g[stage].as_array().map(Vec::as_slice).unwrap_or_default();
        let Some(index) = self.t.expanded.filter(|i| *i < list.len()) else {
            label(ui, "section", "Node inspector");
            label(ui, "muted", "Select a node to edit its properties.");
            return;
        };
        let node = &list[index];
        let kind = node["type"].as_str().unwrap_or_default();
        let spec = &schema()[kind];
        let title = node["label"]
            .as_str()
            .or_else(|| spec["label"].as_str())
            .unwrap_or(kind);
        label(ui, "section", "Node properties");
        group(ui, "control", |ui| {
            label(ui, "heading", &short(title, 22));
            group(ui, "spacer", |_| {});
            if !spec["output"].is_null() {
                self.tool(
                    ui,
                    Action::Graph(Cmd::Duplicate),
                    "square",
                    "layers",
                    "",
                    "Duplicate node   Ctrl+D",
                );
                self.tool(
                    ui,
                    Action::Graph(Cmd::Delete),
                    "square",
                    "x",
                    "",
                    "Delete node   Del",
                );
            }
        });
        ui.ch_id(("params", stage, index, kind))
            .on_spawn_insert(|| (Node::default(), ClassList::new("colors"), Pickable::IGNORE))
            .add(|ui| {
                let mut count = 0;
                if let Some(params) = spec["params"].as_object() {
                    for (key, settings) in params {
                        let param = Param {
                            stage,
                            index,
                            name: key.as_str(),
                        };
                        count += 1;
                        if settings["value"].is_string() {
                            self.shader_color(ui, param);
                        } else {
                            self.slider_control(
                                ui,
                                &capital(key),
                                Slider {
                                    target: Some(param),
                                    key: param.name,
                                    integer: settings["step"] == 1,
                                    min: num(settings, "min", 0.),
                                    max: num(settings, "max", 1.),
                                },
                            );
                        }
                    }
                }
                if let Some(inputs) = spec["inputs"].as_object() {
                    for (port, required) in inputs {
                        let Some(source) = node["inputs"][port].as_str() else {
                            continue;
                        };
                        count += 1;
                        // Allow switching an existing socket to another earlier node of the same type.
                        let choices: Vec<_> = list[..index]
                            .iter()
                            .enumerate()
                            .filter(|(_, n)| {
                                let k = n["type"].as_str().unwrap_or_default();
                                schema()[k]["output"] == *required
                            })
                            .collect();
                        let current = choices.iter().position(|(_, n)| n["id"] == source);
                        group(ui, "control", |ui| {
                            label(ui, "param", &capital(port));
                            if let Some(at) = current
                                && choices.len() > 1
                            {
                                let addr = Param {
                                    stage,
                                    index,
                                    name: port,
                                };
                                self.tool(
                                    ui,
                                    Action::Link(addr, choices[(at + 1) % choices.len()].0),
                                    "light habit",
                                    "shuffle",
                                    &short(source, 14),
                                    "Cycle compatible input nodes",
                                );
                            } else {
                                label(ui, "muted", &short(source, 20));
                            }
                        });
                    }
                }
                if count == 0 {
                    label(ui, "node-hint", "Source from the generated mesh");
                }
            });
    }
    fn shader_color(&mut self, ui: &mut Ui, param: Param) {
        let [r, g, b] = param.rgb(&self.e.p);
        let value = format!("#{r:02X}{g:02X}{b:02X}");
        ui.ch_id(param)
            .on_spawn_insert(|| (Node::default(), ClassList::new("colors"), Pickable::IGNORE))
            .add(|ui| {
                group(ui, "control", |ui| {
                    label(ui, "param", &capital(param.name));
                    self.button(
                        ui,
                        Action::ShaderColor(param),
                        "swatch",
                        "Adjust RGB channels",
                        |ui| {
                            inline(ui, "sample", format!("background-color: {value}"));
                        },
                    );
                    self.field(
                        ui,
                        Field::Shader(param),
                        "hex",
                        &value,
                        "",
                        "Enter a hex colour",
                        9,
                    );
                });
                if self.t.shader_color == Some(param) {
                    for key in ["red", "green", "blue"] {
                        self.slider_control(
                            ui,
                            &capital(key),
                            Slider {
                                target: Some(param),
                                key,
                                min: 0.,
                                max: 255.,
                                integer: true,
                            },
                        );
                    }
                }
            });
    }
}
