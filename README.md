# TreeGen for Bevy

A Rust workspace for growing, rendering and exporting procedural plants. The editor runs on the desktop and as a Bevy WebGL 2 application. A second, much smaller WebAssembly module lets you embed the generator without the editor. Both use the same Rust geometry, node evaluator and GLB writer. This is a partial port of [TreeGen Studio 2.15.0](https://github.com/SamG-Coder/ProcThreeTree/tree/bab6219ecce28b774a1096cab95cd4c7b350b0dd).

![The English Oak in the native editor](Studio.png)

## Desktop

Use current stable Rust and Cargo. The tested toolchain was Rust 1.100.1 on Debian 13 x86-64. Linux builds use X11 and need a Vulkan driver for the interactive editor. The first build downloads dependencies and compiles Bevy. The default development profile is faster to build. Release builds are recommended for interactive use.

```sh
cargo run --locked --release -- --species "English Oak" --seed 42
cargo run --locked --release --example grove
cargo test --locked --workspace
```

The separate Linux executable is a stripped development build. Run it with `./treegen` from its folder. On a shared machine run it from a writable working directory so you can save your work.

## WebAssembly

The script requires Bash, Cargo, gzip, zip and the exact wasm-bindgen CLI version in Cargo.lock. The optional test uses Node 24. Run these commands at the workspace root.

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
./build-web.sh dist
node web/check.mjs dist --catalog
```

Serve the contents of `dist/` over HTTPS with a static file server. Preserve `snippets/` and `assets/`. The two .bin files are gzip streams. Serve them as binary files without adding a Content-Encoding header. The loader decompresses them with DecompressionStream. No Node server or backend is needed at runtime.

- Link to a specimen with `?species=English+Oak&seed=42&shader=sakura&lod=1`. A shader link opens the Nodes canvas. Try `?mode=editor&view=leaves&lod=0` to inspect the crown or `?mode=editor&view=profile` for performance tests. Other entry points include `?view=forest&species=Red+Maple&count=24`, `?view=impostor` and `?age=25&site=valley`.
- The main page loads the desktop editor on larger screens with WebGL 2. Use `?mode=editor` to request it on a smaller display.
- The compact viewer loads automatically on small screens or without WebGL 2. Use `?mode=compact` to force it. Drag or use arrow keys to rotate. Search species, change the seed, age, growing site, shader or resolution and download JSON, a transparent PNG or GLB.
- Browser files stay local. Open selects a JSON recipe and Save downloads one. Export can also download OBJ, GLB, a ZIP with all three levels and the recipe, a forest GLB, an impostor ZIP or the Rust workspace. The browser controls filenames and save location.
- For standalone integration, import the generated `treegen_web.js`, initialize it with the decompressed viewer module, and use `species()`, `styles()` and `new Specimen(recipeJSON, lod)`. Each specimen provides `triangles()`, `rgba(size, yaw, pitch)`, `rgba_zoom(size, yaw, pitch, zoom)`, `recipe()` and `glb()`. Call `free()` when done. See [web/check.mjs](web/check.mjs) for an executable example.

## Editor

- Search the library by common name, scientific name, region or tag. Click **Search assets** or press Ctrl+F. Filter by category and scroll the library or use Page Up and Page Down. Each thumbnail shows the default recipe at low detail.
- Drag to orbit, right-drag to pan and scroll over the scene to zoom. Fit or F restores the default camera. The preview scales each plant to a reference height. Exports use metres.
- Choose Fine, Balanced or Low for LOD 0, 1 or 2. Start with Balanced. Large fork counts and dense foliage can allocate millions of vertices at Fine and stall the editor during regeneration.
- Change the seed or use Shuffle. Open Shape, Materials or Scene in the inspector. Drag a slider or click its value to type a number. Click a colour swatch to open RGB sliders or edit the hexadecimal value. Enter commits a field and Escape cancels it. Habit applies a reversible condition to tree settings. Winter removes foliage. Snow and moss use normal-based vertex colour masks.
- For trees, enable Draw branch with B and select an attachment height as a fraction of the trunk. Drag a stroke in the view. Its displacement is relative to the selected trunk point. Drawing uses a plane parallel to the camera. Undo (Ctrl+Z) and Redo (Ctrl+Shift+Z) step through recipe changes. A slider drag counts as one change. Reset restores the selected preset.
- On desktop, enter a base filename without an extension, such as `maple`. Save (Ctrl+S) writes `maple.json`. Open (Ctrl+O) reads that file. Under Export, choose glTF binary or Wavefront for the selected detail level. All LODs + recipe writes three independent GLBs plus the JSON. The directory must exist. **Saving replaces files with the same name.**

### Plant and age

Choose **Trees**, **Shrubs** or **Grass** above the library list. Tree age ranges from 1 to 500 years. Zero restores the adult recipe. Pick a growing site and press **Play growth** to animate a tree, then pause to restore the chosen mesh detail. The badge shows the growth stage and estimated height. This visual model approximates growth for art direction. The adult parameters remain editable throughout.

![The oak crown viewed up close in Bevy](LeafDetail.png)

Press **L** or choose **Inspect leaves** to frame a point on the outer crown. Scroll to move closer and press **F** to return. For supported species, adjust fold, tip curl, twist, veins and backlighting. Fine uses curved blades and smoother wood geometry. Leaf shapes include lobed oak, maple, toothed broadleaf, leaflets and needle sprays. Species with the same shape can share a procedural 256 px tile. Its alpha mip chain preserves coverage as the leaves recede. The compact viewer also redraws the geometry when you zoom.

**Materials → Inspect bark** frames the trunk. Change Pattern, Grain scale, Weathering, Ridges and Bark detail. Setting Bark detail to zero disables the texture. The same seamless tile modulates vertex colour on the GPU, in the compact CPU viewer, in impostor captures and in exported GLB materials. The shader graph can still tint the bark.

Shrub controls include stem count and width. Grass uses a tuft of bent blades with editable count and width. Try Blue Blossom and Blue Fescue.

### Nodes

![Editing the Cherry blossom preset on an English Oak](Nodes.png)

- Pick a shader using the upper-right selector or create a new graph. Switch between leaf, bark and vertex stages. The live preview has its own orbit and zoom controls.
- Drag cards to move them. Drag between compatible sockets to connect them. Right-click an input to disconnect. An invalid edit leaves the previous graph intact.
- Drag blank space to pan and scroll to zoom. Press F to fit, A to add a node, Ctrl+D to duplicate and Delete to remove. **Arrange** lays out the active stage. **Bypass** keeps a stage's wiring for later.
- Click a node to edit numbers, links and colours in its inspector. Save JSON to preserve the graph and layout. See the [node crate guide](crates/treegen_nodes/README.md) for a custom graph example.

### Forest

![A maple stand with a trail and two ground cover layers](Forest.png)

Choose the primary species, the number of main plants, species mix, spacing and grouping. **Use library filter** restricts companion species to the current search results. **Walking trail** reserves a winding corridor. Shrubs and grass have independent density controls. Scroll the inspector down for growth controls. The stand clock ages trees without relocating them or changing ground cover.

**Forest GLB** exports the plants at LOD 2. Each unique prototype has one mesh and each placement references it with its own transform. The round turntable, path texture, preview lighting and wind stay in the editor. Coordinates are Y-up in metres.

### Impostor

![Red Maple ring capture](Impostor.png)

Bake 4, 8 or 16 views at a fixed elevation. Choose a tile size of 128, 256 or 512 pixels. **Atlas** shows the complete ring. Select a tile to enlarge it, then select it again to return. **Billboard** draws the nearest azimuth on a camera-facing quad. Switch to **Mesh** to compare at the same angle. The billboard uses unlit albedo with alpha testing. It works best near the elevation used for the bake.

**Export atlas ZIP** writes albedo, object-space normals, coverage, depth and roughness PNGs, plus `metadata.json` and `recipe.json`. Camera bases, pivot, UV rectangles and depth scale are in the metadata. Changing the displayed map or tile reuses the capture. Native baking runs in a compute task. WebAssembly baking runs on the browser's main thread.

### Profiler

![The native profiler measuring an oak with a software Vulkan adapter](Profiler.png)

The [example frame sweep](examples/software-sweep.json) above used Mesa lavapipe, a software Vulkan renderer. It demonstrates the capture format on a CPU-only host. The separate CPU table below uses an isolated headless run. For hardware results run the sweep on your target GPU.

Choose **Profiler** from Plant or Forest. The live preview is the scene Bevy actually draws to a separate image. The camera feeds the smaller preview without changing the size of the measured render. Drag to orbit, scroll to zoom and press F to reset. Choose Plant to compare mesh detail, or Forest to test the current stand including grass and shrubs at Low.

- **Run sweep** renders the same view at 1280 × 720, 1920 × 1080 and 2560 × 1440. Each size gets eight warm-up frames and 48 timed intervals. Keep the window in the foreground. Moving the camera, changing the configuration or resizing the window clears the comparison. Click a resolution to inspect it live.
- **Mean ms** and **P95 ms** use Bevy real time between frames. The 95th percentile is the nearest rank. FPS is 1,000 divided by mean milliseconds. The live readout covers the latest 120 intervals at most. UI, simulation in this editor, driver stalls, vsync and display waits affect these numbers. The percentage is the mean divided by the full target frame interval. Changing the FPS target only changes this comparison.
- **GPU ms** averages fresh timestamp pairs around Bevy's camera graph. The span includes shadows, the offscreen view and editor UI. It excludes presentation and work outside that graph. Results arrive asynchronously. WebGL 2 and devices without encoder timestamps show a dash and export null. A software Vulkan adapter can provide timestamps even though it uses the CPU.
- **Generation** times procedural geometry and graph evaluation. **CPU prep** includes generation, map lookup or creation, conversion and registration in Bevy assets. Both report the original preparation for each distinct prototype. Cache hits reflect the last plant requests. Asset bytes count distinct mesh and texture handles, including mip levels. These are payload sizes and exclude driver overhead, temporary buffers and unused cache entries. Geometry counts include every placement before culling. Parts count surfaces, separate from draw calls.
- **Run CPU test** measures the selected plant alone at all three LODs, even while viewing a forest. The test measures fresh mesh generation, fresh texture generation and orthographic CPU rendering of the prepared mesh at four square sizes. Each operation gets one warm-up followed by three samples. The table shows medians. The native build uses Bevy's async compute pool. The browser runs one operation per step, so large meshes can still stall a frame.
- **Save report** writes `<name>-profile.json` with the recipe, renderer, camera, asset costs, completed rows, sample counts and measurement methods. Run both tests for the full report. Desktop saves replace the same filename. Use a unique name for each run.

For repeatable CPU tests, close other workloads and run the CLI. It accepts 1 to 15 samples. Keep the build profile, machine, recipe and seed fixed when comparing versions.

```sh
cargo run --locked --release -- --species "English Oak" --seed 334 --profile oak.json --samples 5
cargo run --locked --release -- --load myplant.json --profile myplant-cost.json --samples 7
```

This [sample CPU report](examples/English-Oak-profile.json) used an English Oak, seed 334, on a Linux x86-64 Xeon Platinum 8573C host. The development build optimizes the generator, renderer and nodes at level 3. Times are medians of five runs in milliseconds. Preview times reuse the maps and exclude the editor.

| Detail | Triangles | Mesh MiB | Build | Textures | 128 px | 256 px | 512 px | 1024 px |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Fine | 590,544 | 30.76 | 28.97 | 26.16 | 46.41 | 75.84 | 161.48 | 462.51 |
| Balanced | 157,181 | 9.00 | 5.75 | 27.61 | 19.83 | 40.13 | 107.07 | 338.94 |
| Low | 34,820 | 2.14 | 1.37 | 25.55 | 8.23 | 21.05 | 63.46 | 220.95 |

For a racing sim, prepare a small set of variants before entering the track and share their assets. A new seed that uses the same bark and leaf tiles can reuse the textures. At 120 FPS the entire simulation and renderer have 8.33 ms per frame. Compare identical camera paths with vegetation enabled and disabled on target hardware to isolate its incremental cost. Include shadows, mirrors and worst-case corners with overlapping foliage. Check the slow frames as well as the average. Neither the CPU preview table nor the editor's total frame interval predicts lap performance.

### Trackside example

Open `?mode=editor&view=trackside`, run `./treegen --view trackside` or build `cargo run --locked --release --example trackside` for a moving-camera comparison with 224 roadside oaks and maples. Hold **Space** for a fixed view, toggle **V** to hide or restore the trees and hold **Down** to reduce speed from 144 to 36 km/h. Wait for the frame window to fill after each switch. The HUD uses the same `treegen_render::timing::{TimingPlugin, Timing}` as the profiler. Visibility changes keep assets and entity systems resident, so this comparison focuses on drawing the trees.

This fixed demonstration scene is independent of your editor recipe. See [TracksidePlugin](src/trackside.rs). The example uses Bevy `VisibilityRange` on each generated mesh child. Dithered transitions blend Fine into Balanced over 18–23 m, Balanced into Low over 42–52 m and Low into an eight-view impostor over 86–102 m. Cards fade out by 220 m. These are example distances for a single driver camera. Tune them to your display, field of view and tree dimensions. The demo builds all levels and bakes the rings at startup. Production tracks can bake ahead of time. The unlit cards face one camera, so mirror views need separate treatment.

## Headless workflow

Arguments are applied in order. Start with a species or recipe, then override the seed and parameters. Values after the equals sign use JSON syntax. An export command exits without creating a window or GPU device.

```sh
cargo run --locked -- --list
cargo run --locked -- --species "English Oak" --seed 42 --levels oak42
cargo run --locked -- --load oak42.json --set autumn=0.85 --lod 1 --export autumn.glb
cargo run --locked -- --species "Blue Spruce" --set 'habit="snow"' --lod 2 --export spruce.obj
cargo run --locked -- --species "English Oak" --age 35 --site loam --export young.glb
cargo run --locked -- --species "Blue Fescue" --set blades=90 --export grass.glb
cargo run --locked -- --species "Blue Blossom" --set stems=8 --export shrub.glb
cargo run --locked -- --species "Red Maple" --set trees=40 --set grass=0.7 --forest maples.glb
cargo run --locked -- --species "Red Maple" --set views=8 --set tileSize=256 --atlas maple.zip
```

Use `--view tree|leaves|shader|forest|impostor|profile` to open a desktop workspace. The site names are `default`, `ridge`, `loam`, `valley`, `slope` and `peat`.

GLB uses two-sided PBR materials, normals, linear vertex colours, UVs and indexed triangles. Its node extras contain the resolved recipe. Textured foliage uses embedded RGBA PNGs with an alpha cutoff of 0.43 for opaque blades. Translucent styles use blending. Standalone OBJ falls back to geometric outlines because it lacks the material textures. OBJ stores vertex colours using the common RGB extension. Some OBJ readers ignore these colours. Models are static. Preview wind, camera and lighting are excluded.

## Reusable crates

| Crate | Purpose |
| --- | --- |
| [treegen_core](crates/treegen_core) | Catalog, recipe resolution, seeded generation, indexed CPU geometry, CPU preview. Uses Bevy math and colour types without a rendering engine. |
| [treegen_nodes](crates/treegen_nodes) | Validated shader graphs and typed CPU operations. Only depends on serde and serde_json. |
| [treegen_render](crates/treegen_render) | Bevy 0.17 plugin, mesh conversion, plant and stand entities, growth clocks, shared assets, camera-facing impostors and GPU wind. |
| [treegen_export](crates/treegen_export) | GLB, OBJ, JSON and native multi-file export. No window or GPU required. |
| [treegen_forest](crates/treegen_forest) | Seeded placement, species palettes, trail clearance, ground cover and shared-mesh GLB export. |
| [treegen_impostor](crates/treegen_impostor) | CPU orthographic ring capture, multisample coverage, five texture maps and metadata. |
| [treegen_web](crates/treegen_web) | Standalone WebAssembly bindings for compact previews and export. |

The root package hosts the desktop and web editors, CLI and compatibility re-exports. Keep the sibling crates together when using Cargo path dependencies. See [examples/grove.rs](examples/grove.rs) for a scene importing the renderer and generator directly.

```rust
use bevy::prelude::*;
use treegen_core::resolve;
use treegen_render::{Plant, TreePlugin, Wind};

fn plant(mut commands: Commands) {
    let recipe = resolve(serde_json::json!({
        "species": "English Oak", "seed": 42, "shader": "sakura"
    })).unwrap();
    commands.spawn((Plant::new(recipe, 1), Transform::from_xyz(3., 0., 0.)));
}
```

Register `TreePlugin` after `DefaultPlugins`. Add the startup system, a light and a camera. A Plant automatically requires Transform and Visibility. Change its recipe or LOD to update mesh and material handles in place. Removing Plant cleans up its generated children and keeps unrelated children. Change the global Wind resource from 0 to 1 to animate them. Mesh conversion moves the vertex and index buffers. Equal recipes at the same detail level can reuse mesh and material handles. PlantCache defaults to 96 MiB on desktop or 24 MiB on the web, with a cap of 32 entries. Its budget covers cached CPU geometry. Live instances can keep evicted assets alive.

### ECS integration

Attach `treegen_render::age::Growth` to a Plant for per-entity control and add `GrowthPlayback` to advance years automatically. TreePlugin installs the growth systems. For a stand, register `treegen_render::forest::ForestPlugin` and spawn a `Grove` on a root entity.

```rust
use bevy::prelude::*;
use treegen_render::{age::{Growth, GrowthPlayback}, forest::Grove};

fn stand(mut commands: Commands) {
    let plan = treegen_forest::plan(&serde_json::json!({
        "species":"Red Maple", "seed":87, "trees":24, "trail":true
    }));
    commands.spawn((
        Grove(plan),
        Growth { years: 30, site: Some("loam".into()) },
        GrowthPlayback { running: true, ..default() },
    ));
}
```

`GrowthSet` advances clocks. `ForestSet` propagates stand changes to its Plant children before `PlantRenderSet` updates mesh handles. Children retain their identities as the stand ages. A standalone scene can omit the editor and use these plugins independently. For distant plants, install `treegen_render::impostor::ImpostorPlugin` and spawn clones of an `Impostor` component created from an atlas. Its texture, material and view meshes are shared. The highest-order active 3D camera determines the frame.

Query `&treegen_render::PlantCost` on each Plant entity after `PlantRenderSet`. Its `parts` contain asset IDs and logical sizes. Deduplicate those IDs to estimate a stand's payload. The component updates on a rebuild or cache lookup and is removed with Plant. The reusable `treegen_render::bench` module exposes both blocking and incremental CPU tests. In the editor, `ProfilerPlugin` coordinates typed Bevy messages, image targets and asset queries. `TimingPlugin` collects clock samples and adds native render graph nodes around the camera driver.

The live graph uses Block, Position and Wire components. The graph document is stored with the recipe, while Board holds pan, zoom, selection and a cached canvas. Changing only card coordinates does not regenerate a mesh. Geometry, placement, shader evaluation and export remain pure Rust APIs so they also work in headless tools.

### How the UI works

The binary registers StudioPlugin alongside TreePlugin. Bevy Immediate 0.4 builds and reuses native Bevy UI entities. The library keeps only one page of asset rows alive. Bevy Flair 0.6 styles those same entities, including button states, text, spacing, sliders and colours. Both versions target Bevy 0.17.3.

- `src/studio/layout.rs` defines controls, the asset browser, menus and inspector.
- `src/studio/layout/nodes.rs` and `src/studio/graph.rs` connect the graph schema to the inspector.
- `src/studio.css` sets the theme and layout. Rebuild after changing it.
- `src/studio.rs` dispatches commands and handles history, keyboard shortcuts and viewport drags.
- `src/entry.rs` handles single-line text editing, cursor movement and selection. Clipboard and IME composition are unsupported.
- `cargo run --locked --example thumbnails` regenerates the 38 by 38 thumbnail atlas from the catalog. Each tile is 52 pixels square. Rebuild after changing the atlas.

## Port coverage

| Area | Implementation and limits |
| --- | --- |
| Catalog | All 1,444 asset records, including 1,365 plant presets, 54 scenery presets and 25 rocks. Data coverage exceeds visual coverage. |
| Generator | Upstream Mulberry32, branch tier placement, taper, natural height response and tree condition rules. Custom Rust paths, forks, foliage and root construction. Identical seeds are repeatable here but will differ from Studio. |
| Species | Shared broadleaf, conifer, palm, shrub, herbaceous, succulent, cactus and stone routines. Many specialist species use a shared form. Several flower organs and species-specific growth forms remain approximations. |
| Editing | Search, forms, 14 tree habits, colours, seasonal controls, branch strokes, history, light, wind and three mesh resolutions. Stroke data supports parent IDs and offsets. Studio's ground-up trunk drawing, fork manipulation, pruning tools and terrain fitting are absent. |
| Materials | Ten bark families, curved and alpha-masked foliage, vertex colours, a GPU wind shader and a visual node graph with nine preset styles. Shadows use the resting mesh. Roughness and metallic are averaged per surface. Full texture-space node baking and the neural prompt model are absent. |
| Forest and impostors | Flat ground, seeded plant placements and a single elevation ring. The port does not implement terrain editing, full-sphere capture, parallax reprojection or multi-frame blending. |
| Interchange | JSON recipe overlays preserve unknown keys without evaluating all of them. Three independent GLBs, single GLB and OBJ. No FBX, PTT1, engine kits, rig, collision export or shared-material LOD container. |
| Platform | Native desktop, headless CLI, WebGL 2 editor and compact WebAssembly viewer. Dense meshes and multi-level downloads can block the browser main thread. |

## Verification

```sh
cargo test --workspace --locked
cargo test --workspace --locked cache_benchmark -- --ignored --nocapture
cargo run --release --locked -p treegen_core --example bench
node web/check.mjs dist --catalog
```

Tests exercise recipe resolution, graph validation and editing, entity reuse and cleanup, growth and stand clocks, forest layout, bark textures, atlas maps, geometry and exports. The compact WebAssembly check generates all 1,444 catalog models at low detail. It also validates masked leaf and bark PNGs, zoom, all nine shader presets, site-dependent growth, grass and shrubs. The test initializes the Bevy module without launching a browser window. WebGL presentation and browser dialogs require a separate browser check.

The generator benchmark measures fresh mesh generation after catalog loading. The cache test times mesh, material and texture preparation for English Oak at balanced detail, then checks repeated handle reuse. Both exclude GPU upload, rendering, UI and browser startup. They do not measure an end-to-end speedup.

## Attribution

The original MIT-licensed source, formulas and data are from SamG-Coder and contributors at commit bab6219ecce28b774a1096cab95cd4c7b350b0dd. See [LICENSE](LICENSE). The embedded catalog was derived by enumerating assetCatalog from src/catalog.js in upstream order and resolving rules({species: name}) from src/rules.js for each record. Each entry includes the common name, botanical name, asset kind, type, lowercased search terms and complete resolved recipe. The Rust application uses this snapshot directly.


Inter is distributed under the SIL Open Font License. The embedded masks use Lucide icons derived in part from Feather. License notices are in `src/ui_assets` and alongside the Linux executable.
