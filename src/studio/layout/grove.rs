//! Stand composition and shared tree growth controls in the inspector.
use super::*;
use treegen_core::growth::{SITES, summary};

impl View<'_> {
    pub(super) fn forest_settings(&mut self, ui: &mut Ui) {
        let p = &self.e.p;
        let filtered = p["pool"].as_array().is_some_and(|pool| !pool.is_empty());
        let trail = p["trail"].as_bool().unwrap_or(true);
        let trees = self.e.selected().kind == "tree";
        group(ui, "control row", |ui| {
            self.tool(
                ui,
                Action::Pool,
                if filtered {
                    "tab selected"
                } else {
                    "tab light"
                },
                if filtered { "x" } else { "list-filter" },
                if filtered {
                    "Clear filter"
                } else {
                    "Use library filter"
                },
                if filtered {
                    "Choose companion species automatically"
                } else {
                    "Choose companion species from the current library results"
                },
            );
            self.tool(
                ui,
                Action::Save("forest"),
                "tab primary",
                "download",
                "Forest GLB",
                "Export the full stand with shared meshes",
            );
        });

        label(ui, "section", "Forest layout");
        self.slider(
            ui,
            "trees",
            if trees { "Trees" } else { "Main count" },
            5.,
            100.,
            true,
        );
        self.slider(ui, "mix", "Species", 1., 5., true);
        self.slider(ui, "spacing", "Spacing (m)", 0.5, 20., false);
        self.slider(ui, "grouping", "Grouping", 0., 1., false);
        self.button(
            ui,
            Action::Toggle("trail"),
            "growth",
            "Keep a winding path clear through the stand",
            |ui| {
                label(ui, "field-text", "Walking trail");
                group(ui, "spacer", |_| {});
                group(ui, if trail { "switch on" } else { "switch" }, |ui| {
                    group(ui, "toggle", |_| {});
                });
            },
        );

        group(ui, "rule", |_| {});
        label(ui, "section", "Ground cover");
        self.slider(ui, "shrubs", "Shrubs", 0., 1., false);
        self.slider(ui, "grass", "Grass", 0., 1., false);
        group(ui, "rule", |_| {});

        if let Some(forest) = self.grove {
            let mut counts = vec![0usize; forest.prototypes.len()];
            for plant in &forest.instances {
                if let Some(n) = counts.get_mut(plant.prototype) {
                    *n += 1;
                }
            }
            label(
                ui,
                "section",
                &format!(
                    "{} species  ·  {} instances",
                    counts.len(),
                    count(forest.instances.len())
                ),
            );
            let assets = self.assets;
            group(ui, "colors", |ui| {
                for (index, (recipe, total)) in forest.prototypes.iter().zip(counts).enumerate() {
                    let species = recipe["species"].as_str().unwrap_or("Unknown");
                    let primary = index == 0;
                    group(ui, "title-row", |ui| {
                        icon(
                            ui,
                            assets,
                            if primary { "trees" } else { "leaf" },
                            if primary { GREEN } else { 0x82978a },
                            "minor-icon",
                        );
                        label(
                            ui,
                            if primary { "item-name" } else { "field-text" },
                            &short(species, 24),
                        );
                        group(ui, "spacer", |_| {});
                        label(ui, "badge", &count(total));
                    });
                }
            });
        }
    }

    pub(super) fn age_panel(&mut self, ui: &mut Ui) {
        let playing = self.t.growing;
        let p = &self.e.p;
        let site = p["site"].as_str();
        let active = SITES
            .iter()
            .position(|(key, _)| Some(*key) == site)
            .or_else(|| (!p["growth"].is_object()).then_some(0));
        let prev = (active.unwrap_or_default() + SITES.len() - 1) % SITES.len();
        let next = active.map_or(0, |i| (i + 1) % SITES.len());

        group(ui, "control row", |ui| {
            label(ui, "item-name", "Tree growth");
            group(ui, "spacer", |_| {});
            label(ui, "badge", &summary(p));
        });
        self.slider(ui, "age", "Age (years)", 0., 500., true);
        group(ui, "control row", |ui| {
            label(ui, "field-text", "Site");
            group(ui, "spacer", |_| {});
            self.tool(
                ui,
                Action::Site(SITES[prev].0),
                "square",
                "chevron-left",
                "",
                SITES[prev].1,
            );
            label(ui, "button-label", active.map_or("Custom", |i| SITES[i].1));
            self.tool(
                ui,
                Action::Site(SITES[next].0),
                "square",
                "chevron-right",
                "",
                SITES[next].1,
            );
        });
        group(ui, "control row", |ui| {
            self.tool(
                ui,
                Action::Grow,
                if playing {
                    "tab selected"
                } else {
                    "tab primary"
                },
                "sprout",
                if playing {
                    "Pause growth"
                } else {
                    "Play growth"
                },
                if playing {
                    "Pause at this age"
                } else {
                    "Animate tree growth over time"
                },
            );
            self.tool(
                ui,
                Action::Set("age", 0),
                "tab light",
                "rotate-ccw",
                "Reset age",
                "Turn growth off and restore the adult form",
            );
        });
        group(ui, "rule", |_| {});
    }
}
