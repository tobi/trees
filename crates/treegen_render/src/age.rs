//! Per-entity growth in Bevy. Attach [`Growth`] to a [`Plant`] to drive
//! its adult recipe, then optionally add [`GrowthPlayback`] to advance time.
//! The generator evaluates the resulting recipe without replacing adult traits.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use treegen_render::{Plant, age::{Growth, GrowthPlayback}};
//!
//! fn plant(mut commands: Commands) {
//!     let oak = treegen_core::preset_by_name("English Oak").unwrap();
//!     commands.spawn((
//!         Plant::new(oak.recipe.clone(), 1),
//!         Growth { years: 7, site: Some("valley".into()) },
//!         GrowthPlayback { running: true, ..default() },
//!     ));
//! }
//! ```
use super::Plant;
use bevy::prelude::*;
use serde_json::Value;
use treegen_core::growth;

/// Age zero displays the unmodified adult specimen. A site slug selects a
/// preset from [`growth::SITES`]. With `None`, imported soil and weather
/// settings take effect, falling back to the default site when absent.
#[derive(Component, Clone, Debug, Default, PartialEq, Eq)]
pub struct Growth {
    pub years: u32,
    pub site: Option<String>,
}

impl Growth {
    /// Initialize from either flat controls or an imported nested growth model.
    pub fn from_recipe(recipe: &Value) -> Self {
        Self {
            years: growth::age(recipe),
            site: recipe["site"].as_str().map(str::to_owned),
        }
    }
}

impl Growth {
    // Use the same authority rules for single plants and stand prototypes.
    pub(crate) fn update_recipe(&self, recipe: &mut Value) {
        if growth::max_age(recipe) == 0 {
            return;
        }
        if growth::age(recipe) != self.years {
            recipe["age"] = self.years.into();
        }
        if recipe["site"].as_str() != self.site.as_deref() {
            match &self.site {
                Some(site) => recipe["site"] = site.clone().into(),
                None => {
                    if let Some(fields) = recipe.as_object_mut() {
                        fields.remove("site");
                    }
                }
            }
        }
    }
}

/// Independent clock in Bevy virtual time. Pausing preserves the partial step.
/// An entity with just this component and [`Growth`] can drive a group of plants.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct GrowthPlayback {
    pub running: bool,
    pub seconds_per_step: f32,
    pub elapsed: f32,
}

impl Default for GrowthPlayback {
    fn default() -> Self {
        Self {
            running: false,
            seconds_per_step: 0.25,
            elapsed: 0.,
        }
    }
}

/// In `Update`, order input before this set and read updated recipes after it.
#[derive(SystemSet, Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct GrowthSet;

/// Installed by [`super::TreePlugin`]. Can run independently in a headless app.
pub struct GrowthPlugin;

impl Plugin for GrowthPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Time>()
            .configure_sets(Update, GrowthSet.before(super::rebuild))
            .add_systems(Update, (advance, sync_recipe).chain().in_set(GrowthSet));
    }
}

fn advance(time: Res<Time>, mut clocks: Query<(&mut Growth, &mut GrowthPlayback, Option<&Plant>)>) {
    for (mut age, mut clock, plant) in &mut clocks {
        if !clock.running {
            continue;
        }
        let limit = plant.map_or(500, |p| growth::max_age(&p.recipe));
        let mut years = age.years.min(limit);
        let step = if clock.seconds_per_step.is_finite() && clock.seconds_per_step > 0. {
            clock.seconds_per_step
        } else {
            GrowthPlayback::default().seconds_per_step
        };
        let mut elapsed = clock.elapsed.max(0.) + time.delta_secs();
        // Only the final age reaches the renderer, even after a long frame.
        // The finite age limit bounds this loop for arbitrarily small intervals.
        while years < limit && elapsed >= step {
            elapsed -= step;
            years = (years
                + match years {
                    0..30 => 1,
                    30..100 => 2,
                    _ => 5,
                })
            .min(limit);
        }
        if years != age.years {
            age.years = years;
        }
        if years == limit {
            clock.running = false;
            elapsed = 0.;
        }
        if clock.elapsed != elapsed {
            clock.elapsed = elapsed;
        }
    }
}

// Growth stays authoritative if the adult recipe or species is replaced.
// Avoid triggering Changed<Plant> for unchanged years, sites, and LOD updates.
fn sync_recipe(
    mut plants: Query<(&mut Plant, &mut Growth), Or<(Changed<Growth>, Changed<Plant>)>>,
) {
    for (mut plant, mut age) in &mut plants {
        let limit = growth::max_age(&plant.recipe);
        if age.years > limit {
            age.years = limit;
        }
        if limit > 0
            && (growth::age(&plant.recipe) != age.years
                || plant.recipe["site"].as_str() != age.site.as_deref())
        {
            age.update_recipe(&mut plant.recipe);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(GrowthPlugin);
        app
    }

    fn tick(app: &mut App, ms: u64) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(ms));
        app.update();
    }

    fn playing() -> GrowthPlayback {
        GrowthPlayback {
            running: true,
            ..default()
        }
    }

    #[test]
    fn ages_advance_independently_across_thresholds_and_pause() {
        let mut app = app();
        let plant = || Plant::new(json!({"species":"English Oak", "height":12}), 1);
        let a = app
            .world_mut()
            .spawn((
                plant(),
                Growth {
                    years: 29,
                    site: Some("ridge".into()),
                },
                playing(),
            ))
            .id();
        let b = app
            .world_mut()
            .spawn((
                plant(),
                Growth {
                    years: 98,
                    ..default()
                },
                GrowthPlayback {
                    seconds_per_step: 0.5,
                    ..playing()
                },
            ))
            .id();
        tick(&mut app, 625);
        let r = &app.world().get::<Plant>(a).unwrap().recipe;
        assert_eq!(
            r,
            &json!({"species":"English Oak","height":12,"age":32,"site":"ridge"})
        );
        assert_eq!(app.world().get::<Growth>(b).unwrap().years, 100);
        app.world_mut()
            .get_mut::<GrowthPlayback>(a)
            .unwrap()
            .running = false;
        tick(&mut app, 375);
        assert_eq!(app.world().get::<Growth>(a).unwrap().years, 32);
        assert_eq!(app.world().get::<Growth>(b).unwrap().years, 105);
        app.world_mut()
            .get_mut::<GrowthPlayback>(a)
            .unwrap()
            .running = true;
        tick(&mut app, 125);
        assert_eq!(app.world().get::<Growth>(a).unwrap().years, 34);
    }

    #[test]
    fn stops_at_species_limit_or_end_of_standalone_clock() {
        let mut app = app();
        let tree = app
            .world_mut()
            .spawn((
                Plant::new(json!({"species":"Blue Spruce"}), 2),
                Growth {
                    years: 499,
                    ..default()
                },
                playing(),
            ))
            .id();
        let rock = app
            .world_mut()
            .spawn((
                Plant::new(json!({"species":"Granite Boulder"}), 0),
                Growth::default(),
                playing(),
            ))
            .id();
        let clock = app.world_mut().spawn((Growth::default(), playing())).id();
        tick(&mut app, 60_000);
        for (id, years) in [(tree, 500), (rock, 0), (clock, 500)] {
            assert_eq!(app.world().get::<Growth>(id).unwrap().years, years);
            let state = app.world().get::<GrowthPlayback>(id).unwrap();
            assert!(!state.running);
            assert_eq!(state.elapsed, 0.);
        }
        assert_eq!(
            app.world().get::<Plant>(rock).unwrap().recipe,
            json!({"species":"Granite Boulder"})
        );
    }

    #[test]
    fn changing_site_restores_imported_settings_without_rebuilding_idle_trees() {
        #[derive(Resource, Default)]
        struct Changes(usize);
        let mut app = app();
        app.init_resource::<Changes>().add_systems(
            Update,
            (|mut count: ResMut<Changes>, plants: Query<(), Changed<Plant>>| {
                count.0 += plants.iter().count();
            })
            .after(GrowthSet),
        );
        let p = json!({"species":"English Oak","growth":{"age":9,"soil":"sand"},"site":"ridge"});
        let age = Growth::from_recipe(&p);
        assert_eq!(age.years, 9);
        let id = app.world_mut().spawn((Plant::new(p, 0), age)).id();
        tick(&mut app, 0);
        *app.world_mut().get_mut::<Growth>(id).unwrap() = Growth::default();
        tick(&mut app, 0);
        let recipe = &app.world().get::<Plant>(id).unwrap().recipe;
        assert!(recipe.get("site").is_none());
        assert_eq!(recipe["growth"]["soil"], "sand");
        assert_eq!(recipe["age"], 0);
        app.world_mut()
            .entity_mut(id)
            .insert((Growth::default(), playing()));
        tick(&mut app, 100);
        assert_eq!(app.world().resource::<Changes>().0, 2);
    }
}
