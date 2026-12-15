//! The preview and zoomed views sample the same atlas via pixel rectangles.
use super::*;
use crate::studio::atlas::{CHANNELS, channel, settings};

impl View<'_> {
    fn atlas_choices(
        &mut self,
        ui: &mut Ui,
        key: Key,
        values: &[usize],
        current: usize,
        unit: &str,
    ) {
        group(ui, "atlas-options", |ui| {
            for &n in values {
                self.tool(
                    ui,
                    Action::Set(key, n as u32),
                    if n == current {
                        "atlas-option selected"
                    } else {
                        "atlas-option"
                    },
                    "",
                    &format!("{n}{unit}"),
                    "",
                );
            }
        });
    }

    pub(super) fn atlas_settings(&mut self, ui: &mut Ui) {
        let e = self.e;
        let config = settings(&e.p);
        let map = channel(&e.p);
        use crate::studio::atlas::Mode;
        group(ui, "atlas-options", |ui| {
            for (mode, name, tip) in [
                (Mode::Atlas, "Atlas", "Inspect all captured views"),
                (
                    Mode::Billboard,
                    "Billboard",
                    "Orbit the two-triangle impostor",
                ),
                (
                    Mode::Mesh,
                    "Mesh",
                    "Compare the original mesh at this angle",
                ),
            ] {
                self.tool(
                    ui,
                    Action::Preview(mode),
                    if self.t.comparison == mode {
                        "atlas-option selected"
                    } else {
                        "atlas-option"
                    },
                    "",
                    name,
                    tip,
                );
            }
        });
        label(ui, "section", "Views around the trunk");
        self.atlas_choices(ui, "views", &[4, 8, 16], config.views, "");
        label(ui, "section", "Tile size");
        self.atlas_choices(ui, "tileSize", &[128, 256, 512], config.size, " px");
        self.slider(ui, "elevation", "Elevation °", -45., 75., true);
        group(ui, "rule", |_| {});
        label(ui, "section", "Preview map");
        for range in [0..3, 3..5] {
            group(ui, "atlas-options", |ui| {
                for i in range {
                    self.tool(
                        ui,
                        Action::Set("map", i as u32),
                        if i == map {
                            "atlas-option selected"
                        } else {
                            "atlas-option"
                        },
                        "",
                        CHANNELS[i],
                        "Inspect this map without rebaking",
                    );
                }
            });
        }
        label(
            ui,
            "atlas-note",
            match map {
                1 => "Object-space normals encoded as RGB.",
                2 => "Darker pixels are nearer the camera.",
                3 => "White pixels are fully covered.",
                4 => "Lighter pixels have a rougher surface.",
                _ => "Unlit colour with transparent edges.",
            },
        );
        group(ui, "rule", |_| {});
        label(ui, "section", "Output");
        for (name, value) in [
            (
                "Atlas",
                format!(
                    "{} × {} px",
                    config.size * 4,
                    config.size * config.views / 4
                ),
            ),
            ("Angle step", format!("{}°", 360. / config.views as f32)),
            ("Sampling", "2 × 2 per pixel".to_owned()),
        ] {
            group(ui, "atlas-fact", |ui| {
                label(ui, "param", name);
                label(ui, "field-text", &value);
            });
        }
        self.tool(
            ui,
            Action::Save("atlas"),
            "primary atlas-save",
            "download",
            "Export atlas ZIP",
            "Save all five PNG maps and camera metadata",
        );
        label(ui, "atlas-note", "Includes all five maps and camera data.");
    }

    pub(super) fn atlas_view(&mut self, ui: &mut Ui) {
        let preview = self.atlas;
        let e = self.e;
        let a = self.assets;
        ui.ch_id("atlas-center")
            .on_spawn_insert(|| {
                (
                    Node::default(),
                    ClassList::new("center atlas-center"),
                    Pickable::IGNORE,
                )
            })
            .add(|ui| {
                group(ui, "atlas-top", |ui| {
                    icon(ui, a, "layers", GREEN, "icon");
                    label(ui, "heading", "Impostor atlas");
                    group(ui, "spacer", |_| {});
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
                                "Source mesh detail",
                            );
                        }
                    });
                });
                let (Some(config), Some(image)) = (preview.displayed(), preview.image.as_ref())
                else {
                    group(ui, "atlas-grid", |ui| label(ui, "muted", "Baking views…"));
                    return;
                };
                let selected = (num(&e.p, "atlasFrame", 0.) as usize).min(config.views);
                let (cols, rows, start) = if selected == 0 {
                    (4, config.views / 4, 0)
                } else {
                    (1, 1, selected - 1)
                };
                let max_w = (preview.viewport.x - 44.) / cols as f32 - 18.;
                let max_h = (preview.viewport.y - 162.) / rows as f32 - 41.;
                let side = max_w.min(max_h).clamp(45., 620.).floor() as u32;
                group(ui, "atlas-grid", |ui| {
                    for row in 0..rows {
                        ui.ch_id(("atlas-row", row))
                            .on_spawn_insert(|| {
                                (
                                    Node::default(),
                                    ClassList::new("atlas-row"),
                                    Pickable::IGNORE,
                                )
                            })
                            .add(|ui| {
                                for col in 0..cols {
                                    let index = start + row * cols + col;
                                    let angle = 360. * index as f32 / config.views as f32;
                                    let origin = Vec2::new((index % 4) as f32, (index / 4) as f32)
                                        * config.size as f32;
                                    let (action, tip) = if selected == 0 {
                                        (index + 1, "Inspect this view")
                                    } else {
                                        (0, "Return to all views")
                                    };
                                    self.button(
                                        ui,
                                        Action::Set("atlasFrame", action as u32),
                                        "atlas-frame",
                                        tip,
                                        |ui| {
                                            ui.ch()
                                                .on_spawn_insert(|| Pickable::IGNORE)
                                                .on_hash_change_insert(
                                                    "tile",
                                                    &(image.id(), index, side),
                                                    || {
                                                        (
                                                            ImageNode {
                                                                image: image.clone(),
                                                                rect: Some(Rect::from_corners(
                                                                    origin,
                                                                    origin
                                                                        + Vec2::splat(
                                                                            config.size as f32,
                                                                        ),
                                                                )),
                                                                ..default()
                                                            },
                                                            InlineStyle::new(&format!(
                                                                "width: {side}px; height: {side}px"
                                                            )),
                                                        )
                                                    },
                                                );
                                            label(ui, "atlas-angle", &format!("{angle}°"));
                                        },
                                    );
                                }
                            });
                    }
                    if selected != 0 {
                        group(ui, "atlas-row", |ui| {
                            let previous = if selected == 1 {
                                config.views
                            } else {
                                selected - 1
                            };
                            let next = selected % config.views + 1;
                            self.tool(
                                ui,
                                Action::Set("atlasFrame", previous as u32),
                                "light square",
                                "chevron-left",
                                "",
                                "Previous view",
                            );
                            self.tool(
                                ui,
                                Action::Set("atlasFrame", 0),
                                "light",
                                "layers",
                                "All views",
                                "Return to atlas",
                            );
                            self.tool(
                                ui,
                                Action::Set("atlasFrame", next as u32),
                                "light square",
                                "chevron-right",
                                "",
                                "Next view",
                            );
                        });
                    }
                });
                group(ui, "atlas-foot", |ui| {
                    group(ui, "atlas-text", |ui| {
                        label(ui, "species", &short(&e.selected().name, 26));
                        label(
                            ui,
                            "botanical",
                            &format!(
                                "{}   /   {} views   /   {}° elevation",
                                CHANNELS[preview.map], config.views, config.elevation
                            ),
                        );
                    });
                    group(ui, "spacer", |_| {});
                    label(
                        ui,
                        "badge",
                        if preview.updating {
                            "Updating…"
                        } else if selected == 0 {
                            "Click a view to enlarge"
                        } else {
                            "Click to return"
                        },
                    );
                });
            });
    }
}
