//! Live editor measurements and the separate CPU-only preview benchmark.
use super::*;
use crate::studio::profiler::{Cmd as ProfileCmd, Frame, Profiler};

const RESOLUTIONS: [&str; 3] = ["1280 × 720", "1920 × 1080", "2560 × 1440"];
const DETAIL: [&str; 3] = ["Fine", "Balanced", "Low"];
const EMPTY: &str = "—";

fn ms(value: f64) -> String {
    match value {
        n if !n.is_finite() => EMPTY.into(),
        n if n >= 1000. => format!("{n:.0}"),
        n if n >= 100. => format!("{n:.1}"),
        0. => "0.00".into(),
        n if n < 0.01 => "<0.01".into(),
        n => format!("{n:.2}"),
    }
}

fn mib(bytes: usize) -> String {
    format!("{:.2}", bytes as f64 / 1_048_576.)
}

fn fact(ui: &mut Ui, name: &str, value: &str) {
    group(ui, "perf-fact", |ui| {
        label(ui, "perf-caption", name);
        label(ui, "perf-number", value);
    });
}

fn cell(ui: &mut Ui, value: &str) {
    group(ui, "perf-cell", |ui| label(ui, "perf-number", value));
}

fn usage(ui: &mut Ui, ratio: Option<f64>) {
    let ratio = ratio.filter(|r| r.is_finite());
    group(ui, "perf-usage", |ui| {
        let fraction = ratio.unwrap_or(0.);
        // A full bar means the entire target frame interval was consumed.
        let over = fraction > 1.;
        group(ui, "perf-meter", |ui| {
            inline(
                ui,
                "perf-fill",
                format!(
                    "width: {:.1}%; background-color: {}",
                    100. * fraction.clamp(0., 1.),
                    if over { "#cf7847" } else { "#31926a" }
                ),
            );
        });
        label(
            ui,
            if over {
                "perf-percent perf-above"
            } else {
                "perf-percent"
            },
            &ratio.map_or_else(|| EMPTY.into(), |r| format!("{:.0}%", r * 100.)),
        );
    });
}

impl View<'_> {
    pub(super) fn performance(&mut self, ui: &mut Ui) {
        group(ui, "perf-side", |ui| self.profile_preview(ui));
        group(ui, "perf-main", |ui| {
            group(ui, "perf-panel", |ui| self.frame_table(ui));
            group(ui, "perf-divider", |_| {});
            group(ui, "perf-panel", |ui| self.cpu_table(ui));
        });
    }

    fn profile_preview(&mut self, ui: &mut Ui) {
        let p = self.profiler;
        let forest = self.t.forest();
        let stats = &p.stats;
        let timing = self.timing;
        let indirect = stats.gpu.groups != 0;
        group(ui, "perf-top", |ui| {
            label(ui, "heading", "Live preview");
            group(ui, "spacer", |_| {});
            group(ui, "tabs perf-mode", |ui| {
                for (stand, title) in [(false, "Plant"), (true, "Forest")] {
                    self.tool(
                        ui,
                        Action::Profile(ProfileCmd::Scene(stand)),
                        if forest == stand { "tab active" } else { "tab" },
                        "",
                        title,
                        "Choose the scene to measure in the resolution sweep",
                    );
                }
            });
        });

        group(ui, "perf-preview", |ui| {
            group(ui, "canvas", |ui| {
                if let Some(target) = &p.target {
                    ui.ch_id("profile-image")
                        .on_spawn_insert(|| (ClassList::new("canvas"), Interaction::None, Canvas))
                        .on_hash_change_insert("image", &target.id(), || {
                            ImageNode::new(target.clone())
                        });
                }
            });
            group(ui, "preview-tools", |ui| {
                self.tool(
                    ui,
                    Action::Fit,
                    "square light",
                    "focus",
                    "",
                    "Fit preview   F",
                );
            });
            group(ui, "preview-caption", |ui| {
                let title = if forest {
                    format!("{} instances", count(stats.instances))
                } else {
                    short(&self.e.selected().name, 30)
                };
                label(ui, "small", &title);
            });
        });

        ui.ch_id(("preview-detail", forest))
            .on_spawn_insert(|| {
                (
                    Node::default(),
                    ClassList::new("perf-detail"),
                    Pickable::IGNORE,
                )
            })
            .add(|ui| {
                label(ui, "field-text", "Mesh detail");
                group(ui, "spacer", |_| {});
                if forest {
                    label(ui, "badge", "Forest uses Low · LOD 2");
                } else {
                    group(ui, "tabs perf-lods", |ui| {
                        for (index, name) in DETAIL.iter().enumerate() {
                            self.tool(
                                ui,
                                Action::Lod(index as u8),
                                if index == self.e.lod as usize {
                                    "tab active"
                                } else {
                                    "tab"
                                },
                                "",
                                name,
                                "Change the live plant detail and reset the sweep",
                            );
                        }
                    });
                }
            });

        let live = !p.cpu && timing.samples > 0;
        group(ui, "perf-live", |ui| {
            for (name, value) in [
                ("Frames per second", format!("{:.1}", timing.fps)),
                ("Mean frame time", format!("{} ms", ms(timing.frame_ms))),
            ] {
                group(ui, "perf-value", |ui| {
                    label(ui, "perf-caption", name);
                    label(ui, "perf-large", if live { &value } else { EMPTY });
                });
            }
        });
        group(ui, "perf-stats", |ui| {
            let gpu = timing
                .gpu_ms
                .filter(|_| live)
                .map_or_else(|| EMPTY.into(), |v| format!("{} ms", ms(v)));
            let p95 = if live {
                format!("{} ms", ms(timing.p95_ms))
            } else {
                EMPTY.into()
            };
            for (left, a, right, b) in [
                ("P95 frame", p95, "GPU time", gpu),
                (
                    "Triangles",
                    count(stats.triangles),
                    "Vertices",
                    count(stats.vertices),
                ),
                (
                    "Meshes",
                    count(stats.unique_meshes),
                    "Parts",
                    count(stats.parts),
                ),
                (
                    "Mesh data",
                    format!("{} MiB", mib(stats.mesh_bytes)),
                    "Textures",
                    format!("{} MiB", mib(stats.texture_bytes)),
                ),
                if indirect {
                    (
                        "CPU plan",
                        format!("{} ms", ms(stats.gpu.plan_ms)),
                        "Upload",
                        format!("{} MiB", mib(stats.gpu.upload_bytes)),
                    )
                } else {
                    (
                        "Generation",
                        format!("{} ms", ms(stats.generation_ms)),
                        "CPU prep",
                        format!("{} ms", ms(stats.prepare_ms)),
                    )
                },
                if indirect {
                    (
                        "Instances",
                        count(stats.instances),
                        "GPU build",
                        stats
                            .gpu_build_ms
                            .map_or_else(|| EMPTY.into(), |v| format!("{} ms", ms(v))),
                    )
                } else {
                    (
                        "Instances",
                        count(stats.instances),
                        "Cache hits",
                        count(stats.hits),
                    )
                },
            ] {
                group(ui, "perf-pair", |ui| {
                    fact(ui, left, &a);
                    fact(ui, right, &b);
                });
            }
        });
        let note = if indirect {
            format!(
                "Plan, upload and build cover {} GPU {}.",
                count(stats.gpu.instances),
                if stats.gpu.instances == 1 {
                    "plant"
                } else {
                    "plants"
                }
            )
        } else {
            "CPU prep includes generation. Memory uses unique assets.".into()
        };
        label(ui, "perf-caption", &note);
    }

    fn frame_table(&mut self, ui: &mut Ui) {
        let p: &Profiler = self.profiler;
        let live = self.timing;
        let budget = 1000. / p.budget.max(1) as f64;
        group(ui, "perf-top", |ui| {
            label(ui, "perf-heading", "Frame timing");
            label(ui, "badge", p.stats.backend());
            group(ui, "spacer", |_| {});
            self.tool(
                ui,
                Action::Profile(ProfileCmd::Save),
                "light",
                "file-json",
                "Save report",
                "Save the scene metrics, frame timings and CPU results as JSON",
            );
            self.tool(
                ui,
                Action::Profile(ProfileCmd::Sweep),
                "primary perf-run",
                "",
                if p.sweeping {
                    "Stop sweep"
                } else {
                    "Run sweep"
                },
                "Compare three render resolutions using 48 frames each after 8 warmup frames",
            );
        });
        group(ui, "perf-budget", |ui| {
            label(ui, "field-text", "Target FPS");
            group(ui, "tabs perf-rates", |ui| {
                for fps in [60, 90, 120, 144] {
                    self.tool(
                        ui,
                        Action::Profile(ProfileCmd::Budget(fps)),
                        if fps == p.budget { "tab active" } else { "tab" },
                        "",
                        &fps.to_string(),
                        "Set the time budget used to assess each measured frame interval",
                    );
                }
            });
            label(ui, "perf-number", &format!("{budget:.2} ms budget"));
            group(ui, "spacer", |_| {});
            let status = if p.sweeping {
                format!("Sweep  {} / 3   ·   {}%", p.resolution + 1, p.progress)
            } else if p.cpu {
                "Live timing paused".into()
            } else if p.rows.iter().all(Option::is_some) {
                "48 frames per resolution".into()
            } else if p.rows.iter().any(Option::is_some) {
                "Partial sweep".into()
            } else {
                format!("Live   ·   {} frames", live.samples)
            };
            label(ui, "badge", &status);
        });
        group(ui, "perf-table", |ui| {
            group(ui, "perf-head", |ui| {
                group(ui, "perf-resolution", |ui| {
                    label(ui, "perf-key", "Resolution")
                });
                for title in ["Mean ms", "P95 ms", "FPS", "GPU ms", "Plant ms"] {
                    group(ui, "perf-cell", |ui| label(ui, "perf-key", title));
                }
                group(ui, "perf-usage", |ui| label(ui, "perf-key", "Budget used"));
            });
            for (index, name) in RESOLUTIONS.iter().enumerate() {
                let active = p.resolution == index;
                let result = p.rows[index].or_else(|| {
                    (active
                        && !p.cpu
                        && !p.sweeping
                        && live.samples > 0
                        && p.rows.iter().all(Option::is_none))
                    .then(|| Frame::from(live))
                });
                group(
                    ui,
                    if active {
                        "perf-line perf-current"
                    } else {
                        "perf-line"
                    },
                    |ui| {
                        group(ui, "perf-resolution", |ui| {
                            self.tool(
                                ui,
                                Action::Profile(ProfileCmd::Resolution(index)),
                                if active {
                                    "selected perf-size"
                                } else {
                                    "light perf-size"
                                },
                                "",
                                name,
                                "Set the 3D render size. The editor keeps its current resolution.",
                            );
                        });
                        if let Some(row) = result {
                            cell(ui, &ms(row.frame_ms));
                            cell(ui, &ms(row.p95_ms));
                            cell(ui, &format!("{:.1}", row.fps));
                            cell(ui, &row.gpu_ms.map_or_else(|| EMPTY.into(), ms));
                            cell(ui, &row.vegetation_ms.map_or_else(|| EMPTY.into(), ms));
                        } else {
                            for _ in 0..5 {
                                cell(ui, EMPTY);
                            }
                        }
                        usage(ui, result.map(|r| r.frame_ms / budget));
                    },
                );
            }
        });
        let gpu = live.gpu_ms.is_some() || p.rows.iter().flatten().any(|r| r.gpu_ms.is_some());
        let note = if p.sweeping {
            "Keep the view still during the sweep. Orbiting cancels the measurement."
        } else if !gpu
            && live.vegetation_ms.is_none()
            && p.rows.iter().flatten().all(|r| r.vegetation_ms.is_none())
        {
            "Frames include the editor and display waits. GPU timestamps are unavailable."
        } else if p.stats.gpu.groups != 0 {
            "GPU ms includes all cameras and UI. Plant ms is the portion spent on GPU vegetation."
        } else {
            "Frames include editor and display waits. GPU time covers scene cameras, shadows and UI."
        };
        label(ui, "perf-note", note);
    }

    fn cpu_table(&mut self, ui: &mut Ui) {
        let p = self.profiler;
        group(ui, "perf-top", |ui| {
            label(ui, "perf-heading", "CPU benchmark");
            label(ui, "badge", &short(&self.e.selected().name, 28));
            group(ui, "spacer", |_| {});
            self.tool(
                ui,
                Action::Profile(ProfileCmd::Cpu),
                "primary perf-run",
                "",
                if p.cpu {
                    "Stop CPU test"
                } else {
                    "Run CPU test"
                },
                "Measure the selected plant at all three detail levels with the software renderer",
            );
        });
        let progress = p.reports.iter().flatten().count();
        group(ui, "perf-subhead", |ui| {
            label(
                ui,
                "muted",
                "Single plant   ·   Median CPU times in milliseconds",
            );
            group(ui, "spacer", |_| {});
            let status = if p.cpu {
                format!("Testing   ·   {} / 3", (progress + 1).min(3))
            } else if progress == 3 {
                "Complete".into()
            } else if progress > 0 {
                format!("{} / 3 measured", progress)
            } else {
                "3 runs per test".into()
            };
            label(ui, "badge", &status);
        });
        group(ui, "perf-table", |ui| {
            group(ui, "perf-head", |ui| {
                group(ui, "perf-detail-name", |ui| label(ui, "perf-key", "Detail"));
                for title in [
                    "Mesh MiB", "Build", "Texture", "128 px", "256 px", "512 px", "1024 px",
                ] {
                    group(ui, "perf-cell", |ui| label(ui, "perf-key", title));
                }
            });
            for (i, title) in DETAIL.iter().enumerate() {
                group(ui, "perf-line", |ui| {
                    group(ui, "perf-detail-name", |ui| label(ui, "item-name", title));
                    if let Some(r) = p.reports[i].as_ref() {
                        cell(ui, &mib(r.mesh_bytes));
                        cell(ui, &ms(r.generation_ms));
                        cell(ui, &ms(r.texture_ms));
                        for t in r.render_ms {
                            cell(ui, &ms(t));
                        }
                    } else {
                        for _ in 0..7 {
                            cell(ui, EMPTY);
                        }
                    }
                });
            }
        });
        label(
            ui,
            "perf-note",
            "Build measures mesh generation. Pixel columns time a square preview of the prepared mesh.",
        );
    }
}
