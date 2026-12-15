# TreeGen for Bevy

A Rust workspace for growing, rendering and exporting procedural plants. The Bevy editor runs on desktop, WebGPU and WebGL 2. A smaller WebAssembly viewer embeds the CPU generator and GLB writer. This is a partial port of [TreeGen Studio 2.15.0](https://github.com/SamG-Coder/ProcThreeTree/tree/bab6219ecce28b774a1096cab95cd4c7b350b0dd).

![The English Oak in the native editor](Studio.png)

## Desktop

Use current stable Rust and Cargo. The tested toolchain was Rust 1.100.1 on Debian 13 x86-64. Linux builds use X11 and need a Vulkan driver for the interactive editor. The first build downloads dependencies and compiles Bevy. The default development profile is faster to build. Release builds are recommended for interactive use.

```sh
cargo run --locked --release -- --species "English Oak" --seed 42
cargo run --locked --release -- --species "English Oak" --seed 42 --lod 0 --view profile
cargo run --locked --release -- --view trackside
cargo run --locked --release -- --view racing
cargo run --locked --release --example grove
cargo test --locked --workspace
```

For a prebuilt Linux executable, run `./treegen` from a writable working directory. The editor saves files there by default.

### Choosing a renderer

The native app automatically uses GPU compute when the adapter supports compute shaders, indirect execution and the required storage limits. Set `TREEGEN_BACKEND=legacy` to force the Bevy mesh path in both Studio and Trackside. Leave it unset to restore automatic selection. Check the status bar in Studio, the **Frame timing** badge in Profiler or the Trackside HUD to see which path is active.

| Path | Work when a recipe changes | Work for each camera |
| --- | --- | --- |
| GPU compute | Rust resolves growth, walks the seeded branches, prepares branch centrelines and seeded shoots for trees or explicit blades for other plants, and supplies bark parameters and leaf outlines. WGSL sweeps the bark mesh along each curve, reconstructs individual leaves from the seeded curves, expands the indexed mesh, generates material tiles and mipmaps, and bakes distant cards for adaptive groups. | Compute culls placements, selects detail for adaptive groups and writes indirect draw arguments. Vertex and fragment shaders handle wind, lighting, canopy shadows and rendering. |
| Bevy meshes | Rust builds meshes and material maps, including any shader graph effects. Equal recipes and LODs can reuse cached assets. | Bevy draws the mesh entities with GPU wind and standard lighting. Trackside uses Bevy visibility ranges. |
| Compact viewer | Rust generates the model and textures in WebAssembly. | The CPU rasterizes an image when the view changes. |

The editor selects the path per prototype. The compute path supports trees, bamboo, plantation plants, shrubs and grass including snow, moss and uprooted variants subject to buffer limits. All nine shader presets can run on compute. Graphs with a connected opacity output, unsupported species such as rocks and models outside those limits use Bevy meshes. A forest can contain both paths. The GPU path retains its buffers across camera, sun and wind changes. Drawing never requires reading vertices or visibility lists back to the CPU.

CPU work also includes ECS updates, recipe editing, forest layout and age progression. Exports, the editable five-map impostor atlas, the compact viewer and the standalone CPU benchmark use the Rust generator even on a compute-capable device.

## WebAssembly

The script requires Bash, Cargo, gzip, zip and the exact wasm-bindgen CLI version in Cargo.lock. The optional test uses Node 24. Run these commands at the workspace root.

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
./build-web.sh dist
node web/check.mjs dist --catalog --track
```

`build-web.sh` builds the editor twice. The default Cargo feature selects WebGL 2 for wasm32. The second build uses `--no-default-features --features webgpu`. Both produce `treegen.wasm` in the same Cargo target directory, so the script packages each one before building the next. It also builds `treegen_web` for the compact viewer.

To distribute the application without the Rust workspace ZIP, run `TREEGEN_BUNDLE_SOURCE=0 ./build-web.sh dist-public` with a fresh output directory. That build omits the source download from the editor, viewer and recovery screen. A web client always receives the compiled WebAssembly and supporting files.

Serve the contents of `dist/` over HTTPS or use `python3 -m http.server 8000 --directory dist` and open `http://localhost:8000/` for local testing. Keep `gpu/`, both `snippets/` directories and `assets/` in place. The loader fetches one of `gpu/engine.bin`, `engine.bin` and `viewer.bin`. Serve these gzip streams as binary files without a `Content-Encoding` header. The loader decompresses them with `DecompressionStream`. No application server is required.

On larger displays the loader probes WebGPU in a secure context, then tries WebGL 2 if the probe fails. WebGL 2 runs the full editor with the Bevy mesh path. If WebGPU initialization fails after launch, the recovery links let you retry with WebGL 2 or open the compact viewer.

- Link to a specimen with `?species=English+Oak&seed=42&shader=sakura&lod=1`. A shader link opens the Nodes canvas. Try `?mode=editor&view=leaves&lod=0` to inspect the crown or `?mode=editor&view=profile` for performance tests. Other entry points include `?view=forest&species=Red+Maple&count=24`, `?view=impostor` and `?age=25&site=valley`.
- Use `?mode=editor` to request the editor on a smaller display. Use `?backend=webgpu&view=trackside` to prefer WebGPU or `?backend=webgl&view=trackside` to skip WebGPU. Both backend options request the editor. The WebGPU preference still allows fallback when an adapter is unavailable.
- The compact viewer loads by default below 960 pixels wide or 530 pixels high, or when neither editor backend is available. Use `?mode=compact` to force it. Drag or use arrow keys to rotate. Search species, change the seed, age, growing site, shader or resolution and download JSON, a transparent PNG or GLB.
- Browser files stay local. Open selects a JSON recipe and Save downloads one. Export can also download OBJ, GLB, a ZIP with all three levels and the recipe, a forest GLB, an impostor ZIP or the Rust workspace when bundled. The browser controls filenames and save location.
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

Press **L** or choose **Inspect leaves** to frame a point on the outer crown. The editor can find it from the compact GPU plan without reading back geometry. Scroll to move closer and press **F** to return. For supported species, adjust fold, tip curl, twist, veins and backlighting. Fine uses curved blades and smoother wood geometry. Leaf shapes include lobed oak, maple, toothed broadleaf, leaflets and needle sprays. Each GPU group shares a pair of 256 px tiles across its placements. The foliage mip chain preserves alpha coverage as the leaves recede. The compact viewer also redraws the geometry when you zoom.

**Materials → Inspect bark** frames the trunk. Change Pattern, Grain scale, Weathering, Ridges and Bark detail. Setting Bark detail to zero disables the texture. The same seamless tile modulates vertex colour on the GPU, in the compact CPU viewer, in impostor captures and in exported GLB materials. The shader graph can still tint the bark.

Shrub controls include stem count and width. Grass uses a tuft of bent blades with editable count and width. Try Blue Blossom and Blue Fescue.

### Nodes

The node compiler validates wiring and parameter types in Rust, then lowers reachable operations to WGSL. Compute passes find the height span, resize blades around their stems, build a voxel density grid for sky and canopy light, and apply the graph to the packed vertices. Lighting fields reuse scratch space. Roughness and metallic are stored in the spare colour and normal channels. The CPU export path averages each of those properties per surface. Quantization can affect high contrast colour steps. Graphs that wire opacity use Bevy materials for blending.

![Editing the Cherry blossom preset on an English Oak](Nodes.png)

- Pick a shader using the upper-right selector or create a new graph. Switch between leaf, bark and vertex stages. The live preview has its own orbit and zoom controls.
- Drag cards to move them. Drag between compatible sockets to connect them. Right-click an input to disconnect. An invalid edit leaves the previous graph intact.
- Drag blank space to pan and scroll to zoom. Press F to fit, A to add a node, Ctrl+D to duplicate and Delete to remove. **Arrange** lays out the active stage. **Bypass** keeps a stage's wiring for later.
- Click a node to edit numbers, links and colours in its inspector. Save JSON to preserve the graph and layout. See the [node crate guide](crates/treegen_nodes/README.md) for a custom graph example.

### Forest

![A mixed stand of trees with a trail and two ground cover layers](Forest.png)

Choose the primary species, the number of main plants, species mix, spacing and grouping. **Use library filter** restricts companion species to the current search results. **Walking trail** reserves a winding corridor. Shrubs and grass have independent density controls. Scroll the inspector down for growth controls. The stand clock ages trees without relocating them or changing ground cover.

**Forest GLB** exports the plants at LOD 2. Each unique prototype has one mesh and each placement references it with its own transform. The round turntable, path texture, preview lighting and wind stay in the editor. Coordinates are Y-up in metres.

### Impostor

![Red Maple ring capture](Impostor.png)

Bake 4, 8 or 16 views at a fixed elevation. Choose a tile size of 128, 256 or 512 pixels. **Atlas** shows the complete ring. Select a tile to enlarge it, then select it again to return. **Billboard** draws the nearest azimuth on a camera-facing quad. Switch to **Mesh** to compare at the same angle. The billboard uses unlit albedo with alpha testing. It works best near the elevation used for the bake. The vertex shader chooses the tile and faces the quad separately for every camera, so a driver and mirror can see different sides of the same tree.

**Export atlas ZIP** writes albedo, object-space normals, coverage, depth and roughness PNGs, plus `metadata.json` and `recipe.json`. Camera bases, pivot, UV rectangles and depth scale are in the metadata. Changing the displayed map or tile reuses the capture. The editor bakes these maps on a CPU worker on desktop and on the browser's main thread on the web. Trackside creates its own eight-view colour atlas directly on the GPU when compute is available.

### Profiler

![The native profiler measuring an oak with a software Vulkan adapter](Profiler.png)

This screenshot shows a live session on a busy software renderer. The timed track comparisons below ran separately.

The [example frame sweep](examples/software-sweep.json) used Mesa lavapipe, a software Vulkan renderer. It illustrates the Bevy mesh path on a CPU-only host. New reports include GPU group costs and separate vegetation timestamps. For hardware results run the sweep on your target GPU.

Choose **Profiler** from Plant or Forest. The live preview is the scene Bevy actually draws to a separate image. The camera feeds the smaller preview without changing the size of the measured render. Drag to orbit, scroll to zoom and press F to reset. Choose Plant to compare mesh detail, or Forest to test the current stand including grass and shrubs at Low.

- **Run sweep** renders the same view at 1280 × 720, 1920 × 1080 and 2560 × 1440. Each size gets eight warm-up frames and 48 timed intervals. Keep the window in the foreground. Moving the camera, changing the configuration or resizing the window clears the comparison. Click a resolution to inspect it live.
- **Mean ms** and **P95 ms** use Bevy real time between frames. The 95th percentile is the nearest rank. FPS is 1,000 divided by mean milliseconds. The live readout covers the latest 120 intervals at most. UI, simulation in this editor, driver stalls, vsync and display waits affect these numbers. The percentage is the mean divided by the full target frame interval. Changing the FPS target only changes this comparison.
- **GPU ms** averages fresh timestamp pairs around Bevy's camera graph. It includes shadows, the offscreen view and editor UI, and excludes presentation and work submitted outside that graph. **Plant ms** is the portion spent culling, selecting LOD, rendering canopy shadows and issuing indirect vegetation draws. Bevy mesh draws have no separate plant timestamp. Results arrive asynchronously. Browser builds and devices without timestamp support show a dash for unavailable timings and export `null`. A software Vulkan adapter can provide timestamps even when it runs on the CPU.
- **CPU plan** measures preparation of compact geometry and placement records for the active GPU groups. **Upload** counts these records in MiB. **GPU build** sums the original GPU expansion and material generation times of the active prototypes once timestamps arrive. These costs describe creating the scene. The sweep measures frames after warm-up.
- On the Bevy mesh path, **Generation** times procedural geometry and graph evaluation. **CPU prep** includes generation, map lookup or creation, conversion and registration in Bevy assets. Both report the original preparation for each distinct prototype. Cache hits reflect the last plant requests.
- **Mesh data** and **Textures** count each shared asset once, including texture mipmaps. Expanded GPU meshes use 24-byte vertices and 4-byte indices. Placement records use 32 bytes each. Payload sizes exclude driver overhead, temporary buffers and unused cache entries. Triangle and vertex counts include every placement before culling. Parts count surfaces separately from draw calls.
- **Run CPU test** measures the selected plant alone at all three LODs, even while viewing a forest. The test measures fresh mesh generation, fresh texture generation and orthographic CPU rendering of the prepared mesh at four square sizes. Each operation gets one warm-up followed by three samples. The table shows medians. The native build uses Bevy's async compute pool. The browser runs one operation per step, so large meshes can still stall a frame.
- **Save report** writes `<name>-profile.json` with the recipe, renderer, camera, asset costs, completed rows, sample counts and measurement methods. Check `vegetation_renderer` for the active path. In mixed forests, `assets` includes total geometry plus the Bevy mesh preparation costs and `gpu_groups` breaks out GPU counts, upload sizes, `cpu_plan_ms` and `gpu_build_ms`. `gpu_groups.last_edit` separates rebuilt and repositioned groups and reports the CPU cost and requested upload for that edit alone. Each measured row includes `vegetation_ms` and `vegetation_samples`. Run both tests for the full report. Desktop saves replace the same filename.

Use `--view profile` to measure a live render. For repeatable CPU tests, close other workloads and run the headless `--profile` command. It accepts 1 to 15 samples. Keep the build profile, machine, recipe and seed fixed when comparing versions.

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

For a racing sim, prepare a small set of variants before entering the track and share each prototype across many placements. At 120 FPS the entire simulation and renderer have 8.33 ms per frame. Compare identical camera paths with vegetation enabled and disabled on target hardware to isolate its incremental cost. Include shadows, mirrors and worst-case corners with overlapping foliage. Check the slow frames as well as the average. The CPU preview and editor measurements alone cannot predict lap performance.

### Trackside example

![A driver view with GPU-rendered oak and maple trees](Trackside.png)

Open `?mode=editor&view=trackside` for Full or `?mode=editor&view=racing&backend=webgpu` for Racing. On desktop use `treegen --view trackside` or `treegen --view racing`. Press **R** to switch GPU modes. Hold **Space** to keep the driver still, hold **Down** to slow from 144 to 36 km/h or press **V** to switch trees and their shadows off and on. Let the HUD collect fresh timings after switching.

[TracksidePlugin](src/trackside.rs) places 224 oaks and maples on a 240 m radius circuit. Both modes use the same camera, wind, trees, track width and fog. One shader draws the road, painted lines, grass surface and received shadows. The two prototypes share their geometry across placements. Each prototype bakes 16 views of its Balanced mesh into a 1280 × 1280 RGBA8 atlas on the GPU. This costs 6.25 MiB per prototype and extra startup work. Distant cards change azimuth and sway with the wind. A change of angle or detail level can still be visible.

| GPU mode | Fine to Balanced | Balanced to Low | Low to card | Samples per pixel | Canopy shadows |
| --- | --- | --- | --- | ---: | --- |
| Full (default) | 18–23 m | 42–52 m | 86–102 m | 4 | Redrawn with wind every frame |
| Racing | 7–10 m | 12–16 m | 23–31 m | 1 | World-space depth map of resting poses |

Both modes use complementary dither masks between detail levels and fade cards over 190–220 m. Racing can produce more aliasing and flatter trees. Its shadow map refreshes on a change of sun direction, placements, geometry or mode, or after the tracked centre moves more than 8 m. Each camera has its own view culling and LOD selection. Additional cameras such as mirrors can increase the shadow refresh rate. On a device without compute and indirect drawing, the demo falls back to Bevy mesh entities, per-view visibility ranges and eight CPU-baked 128 px views. Confirm the mode in the HUD.

#### How the GPU avoids hidden work

- Full groups the Fine mesh into blocks of 64 triangles. The GPU bounds them after expansion and node edits. For up to two crowns near a screen edge per prototype it copies just the potentially visible indices into indirect draws. The bounds allow for rotation, scale and wind. Extra trees keep the regular instanced draw. The road also skips shadow casters whose projected shadows miss the view.
- This optimization needs four storage buffers per shader stage and 49,152 to 2,097,152 Fine indices per adaptive prototype. Index scratch space costs up to 16 MiB per eligible prototype, plus 32 bytes per block for bounds. Buffers stay resident across mode switches. Set `TREEGEN_CLUSTERS=0` on desktop to compare without them.
- Both modes draw opaque bark separately from cutout foliage. A compute pass scans each baked view once and keeps 16 horizontal bands of coverage per view in a 1 KiB texture. The card omits transparent margins while retaining filter padding and the original 320 px tiles.
- Racing builds the next shadow map in four passes over disjoint sets of trees while sampling the complete current map. After the 8 m threshold it swaps in a completed map near the requested centre. A missed prediction or camera cut triggers a full refresh. The second 1536 × 1536 depth texture costs 9 MiB from the first use of Racing. This spreads refresh work across frames and can raise average shadow time.

#### Native track benchmark

Run a matched comparison of Full, Racing and Racing with trees hidden. The Python 3 helper checks the backend, resolution, sample count, presentation mode, camera route and adapter before comparing the three reports. Its default run uses 60 warm-up frames and 240 measured intervals. The 120 FPS budget is 8.33 ms for the entire frame.

```sh
cargo build --locked --release --bin treegen
python3 scripts/track-bench.py
python3 scripts/track-bench.py --fifo --warmup 28 --frames 24 --step 0.5 --out target/short
python3 scripts/track-bench.py --baseline-binary ./previous/treegen --fifo --warmup 20 --frames 144 --step 1 --out target/long
```

Open `performance.html` on the web build for interactive traces and raw JSON. Use `--binary` to select a different native executable. Adding `--baseline-binary` runs both executables in opposite orders and compares each mode against itself. The helper requests AutoNoVsync unless given `--fifo`. Keep the window visible and avoid changing the controls. Subtracting the trees-off mean gives an estimate of the extra cost of enabling the vegetation, including its shadows, subject to run-to-run variation and display waits.

For a single capture, set `TREEGEN_BENCH` to an output filename. The app opens a window, records a fixed view by default, saves JSON and exits. Set `TREEGEN_STEP_METRES` to move along the bend by a fixed distance per sample, independent of host frame rate. The zero-based sample index determines each camera pose. A 0.5 m step corresponds to sampling a 144 km/h drive at 80 views per second. Wind still follows the app clock. The optional `--example trackside` runs the interactive scene without the capture plugin.

```sh
TREEGEN_BENCH=fixed.json target/release/treegen --view trackside
TREEGEN_BACKEND=legacy TREEGEN_BENCH=mesh.json target/release/treegen --view trackside
TREEGEN_UNCAPPED=1 TREEGEN_STEP_METRES=0.5 TREEGEN_BENCH=racing.json target/release/treegen --view racing
TREEGEN_NO_TREES=1 TREEGEN_UNCAPPED=1 TREEGEN_STEP_METRES=0.5 TREEGEN_BENCH=bare.json target/release/treegen --view racing
```

The individual capture defaults to 12 warm-up frames and 60 intervals. Override them with `TREEGEN_WARMUP` and `TREEGEN_FRAMES`. The [recorder](src/track_bench.rs) saves raw frame intervals, mean, nearest-rank P95, FPS, camera endpoints, renderer, mode, display settings and group payloads. `gpu_camera_graph_ms` includes the HUD. The nested `gpu_vegetation_ms` includes culling, shadows and drawing, including the analytic road where enabled. Subpass means use fresh samples from matching timestamp batches. Each has its own sample count. Missing measurements are null. `gpu_build_ms` is a separate startup cost.

#### Moving-camera results

We compared the previous renderer (`9c06ff5`) and this build in the same mode at 1440 × 900 with 224 trees. Full retains four samples per pixel and Racing retains one. The tests used four CPU cores, Mesa lavapipe software Vulkan, FIFO presentation and development builds with optimized generator and renderer crates. Each pair ran in both orders. We captured Racing separately from Full and its trees-off control. Mean and nearest-rank P95 pool both trials. Follow each link for raw frame intervals and GPU timestamps.

| Mode and route | Mean before → after | P95 before → after | Before trials | After trials |
| --- | ---: | ---: | --- | --- |
| Full, 11.5 m | 516.40 → 429.69 ms | 804.61 → 506.82 ms | [1](examples/track-before-full.json) · [2](examples/track-reverse-before-full.json) | [1](examples/track-after-full.json) · [2](examples/track-reverse-after-full.json) |
| Racing, 11.5 m | 65.08 → 60.35 ms | 121.44 → 114.63 ms | [1](examples/track-before-racing.json) · [2](examples/track-reverse-before-racing.json) | [1](examples/track-after-racing.json) · [2](examples/track-reverse-after-racing.json) |
| Racing without trees, 11.5 m | 35.56 → 28.00 ms | 73.07 → 46.48 ms | [1](examples/track-before-no-trees.json) · [2](examples/track-reverse-before-no-trees.json) | [1](examples/track-after-no-trees.json) · [2](examples/track-reverse-after-no-trees.json) |
| Racing, 143 m | 68.09 → 63.99 ms | 113.07 → 91.75 ms | [1](examples/track-long-before-racing.json) · [2](examples/track-long-reverse-before-racing.json) | [1](examples/track-long-after-racing.json) · [2](examples/track-long-reverse-after-racing.json) |

The short route uses 28 warmup frames and 24 measured intervals 0.5 m apart. Even the trees-off control varied, so small differences on this route are inconclusive. The longer drive uses 20 warmup frames and 144 measured intervals 1 m apart per trial. The draw pass averaged 35.48 → 29.35 ms, while shadows rose from 6.36 to 8.89 ms. Whole-frame P95 fell 18.9% and P99 fell from 146.76 to 113.75 ms. These results include display waits. Benchmark on the intended racing hardware before setting a frame budget.

The complete track uploads 897,856 bytes of geometry records and placements, down from 1,313,440 bytes (31.6%). Both expand to 15,644,208 bytes of vertices and indices. This excludes textures, shadow maps and scratch buffers.

#### CPU planning and placement edits

Rust walks the seeded hierarchy and passes the centre and taper of each branch ring to the GPU. Four angular lanes share a sweep task. WGSL transports the local frame along the branch and reconstructs each leaf from its shoot and random-stream offset. The measurements below cover CPU planning alone across all three detail levels. Each pair gives the median in two native release trials in opposite orders, with four warmups and 41 changing seeds per trial. Record sizes and vertex counts use seed 334.

| Recipe | Previous plan | Current plan | Previous → current bytes | Vertices |
| --- | ---: | ---: | ---: | ---: |
| Roadside oak | 1.192 / 1.270 ms | 1.071 / 1.098 ms | 653,136 → 445,344 | 207,975 |
| Studio oak | 2.570 / 2.556 ms | 1.850 / 1.977 ms | 1,380,032 → 889,456 | 719,799 |
| Dense oak | 5.757 / 5.634 ms | 4.493 / 4.541 ms | 3,582,272 → 2,289,664 | 3,901,956 |

In an earlier test, moving 224 instances of an adaptive roadside oak took a median **2.388 μs** to prepare with `Group::with_placements` versus **1530.540 μs** rebuilding the same three-level group (640.9×, 21 native CPU samples). The new list is 7,168 bytes. This test includes placement creation and validation. It excludes ECS scheduling, GPU work and display. With a resident prototype the renderer updates only placement data and skips mesh, texture and atlas creation.

#### Earlier fixed-camera results

The captures below use the same bend, 224 placements, Fifo display pacing and a fixed 1440 × 900 camera. This four-core Linux container renders Vulkan through Mesa lavapipe on the CPU. Both development builds use optimized procedural and renderer crates and debug assertions. Runs were separate, with 28 warm-up frames to allow the road shaders to load and 16 recorded intervals. With 16 samples, nearest-rank P95 equals the slowest frame.

| Build | Mean frame | P95 | Camera graph | Vegetation pass |
| --- | ---: | ---: | ---: | ---: |
| [Original Bevy meshes](examples/track-legacy.json) | 1,455.56 ms | 1,649.15 ms | 1,410.79 ms | unavailable |
| [Compute and indirect draws](examples/track-gpu.json) | 522.40 ms | 654.92 ms | 498.73 ms | 378.01 ms |

Mean frame time fell by **64.1%** in this scene. The baseline is the original mesh renderer at `392b9e0` with the fixed-camera recorder added. The current legacy switch also includes the newer per-view billboard shader. The comparison includes changes in lighting, shadows, instancing and culling. It cannot isolate any one optimization. Performance on a discrete GPU, including whether the full simulation fits in 8.33 ms, requires measurements on that hardware. For track integration use a release build and repeat the capture with hundreds of frames at representative cameras.

For an English Oak at Fine detail (seed 334), the same 524,420 vertices and 590,544 triangles use **18.76 MiB** of packed vertices and indices versus **30.76 MiB** of standard mesh attributes. The current geometry upload is **0.41 MiB** (428,368 bytes) of compact records and one placement, down from 673,408 bytes. These figures exclude material inputs, textures, transient buffers, draw lists and the driver's own allocations.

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

Use `--view tree|leaves|shader|forest|impostor|profile|trackside|racing` to open a desktop workspace. The site names are `default`, `ridge`, `loam`, `valley`, `slope` and `peat`.

GLB uses two-sided PBR materials, normals, linear vertex colours, UVs and indexed triangles. Its node extras contain the resolved recipe. Textured foliage uses embedded RGBA PNGs with an alpha cutoff of 0.43 for opaque blades. Translucent styles use blending. Standalone OBJ falls back to geometric outlines because it lacks the material textures. OBJ stores vertex colours using the common RGB extension. Some OBJ readers ignore these colours. Models are static. Preview wind, camera and lighting are excluded.

## Reusable crates

| Crate | Purpose |
| --- | --- |
| [treegen_core](crates/treegen_core) | Catalog, recipe resolution, seeded generation, compact GPU plans, indexed CPU geometry and CPU preview. Uses Bevy math and colour types without a rendering engine. |
| [treegen_nodes](crates/treegen_nodes) | Validated shader graphs, WGSL emission and a typed CPU evaluator. Only depends on serde and serde_json. |
| [treegen_render](crates/treegen_render) | Bevy 0.17 plugins for GPU compute, indirect drawing, mesh conversion, plant and stand entities, growth clocks, per-view impostors and timing. |
| [treegen_export](crates/treegen_export) | GLB, OBJ, JSON and native multi-file export. No window or GPU required. |
| [treegen_forest](crates/treegen_forest) | Seeded placement, species palettes, trail clearance, ground cover and shared-mesh GLB export. |
| [treegen_impostor](crates/treegen_impostor) | CPU orthographic ring capture, multisample coverage, five texture maps and metadata. |
| [treegen_web](crates/treegen_web) | Standalone WebAssembly bindings for compact previews and export. |

The root package hosts the desktop and web editors, CLI and compatibility re-exports. Keep the sibling crates together when using Cargo path dependencies. See [examples/grove.rs](examples/grove.rs) for a scene importing the renderer and generator directly.

### GPU rendering in a Bevy app

Register `treegen_render::gpu::GpuVegetationPlugin` and `treegen_render::TreePlugin` after `DefaultPlugins`. Add a 3D camera, a light for conventional meshes and a startup system like the following. By `Startup`, `GpuScene::supported` reflects adapter support and the native backend override. Use one group for all placements of the same prototype.

```rust
use bevy::prelude::*;
use treegen_render::{Plant, gpu::{GpuScene, Group, Placement}};

fn roadside(mut commands: Commands, mut scene: ResMut<GpuScene>) {
    let recipe = treegen_core::resolve(serde_json::json!({
        "species": "English Oak", "seed": 42
    })).unwrap();
    let positions = [Vec3::new(6., 0., -12.), Vec3::new(6., 0., -28.)];
    if scene.supported {
        let placements = positions.map(|p| Placement::new(p, 0., 1.)).to_vec();
        if let Some(group) = Group::adaptive(&recipe, placements) {
            scene.track = true;
            scene.groups.push(group);
            return;
        }
    }
    for p in positions {
        commands.spawn((Plant::new(recipe.clone(), 1), Transform::from_translation(p)));
    }
}
```

- `Placement::new` takes a world position in metres, yaw in radians and a positive uniform scale. `Group::adaptive` builds all three levels and a distant card. For a single detail level use `Group::fixed(&recipe, lod, placements)` as Studio does. Either constructor can return `None`. The example falls back to Balanced meshes. [Trackside](src/trackside.rs) demonstrates a fallback with all levels and cards.
- Retain the returned `Arc<Group>` while the recipe and placements are unchanged. For layout-only changes, replace the group with `group.with_placements(new_poses)`. This shares the immutable prototype and preserves the GPU mesh, baked atlas and materials. A change in instance count reallocates placement and culling buffers. A recipe or LOD change requires a new group. Set `scene.enabled` to hide or restore all groups while retaining buffers. Set `scene.sun` to the world direction toward the light and `scene.wind` to the wind strength. These values are independent of Bevy lights and the `Wind` resource used by mesh entities.
- The [render node](crates/treegen_render/src/gpu/renderer.rs) runs after the opaque pass for each 3D view. The custom lighting model uses a canopy shadow map and a flat ground receiver near Y = 0. `scene.track` enables distance fog and moves the shadow region ahead of the camera. Set `scene.racing = true` with `scene.track = true` for closer LOD transitions and cached shadows. Choose MSAA independently on your Bevy camera and leave `scene.demo_circuit` unset. The studio default centres the shadow region at the origin. Arbitrary terrain and other Bevy meshes do not receive this custom shadow map.
- `group.upload_bytes()` counts compact geometry and placements. `group.mesh_bytes()` counts all expanded mesh levels. `scene.gpu_build_ms()` returns the sum of GPU build times when all active groups have reported native timestamps. Add `treegen_render::timing::TimingPlugin` for rolling frame and camera statistics.

### Bevy mesh entities

```rust
use bevy::prelude::*;
use treegen_core::resolve;
use treegen_render::Plant;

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

`GrowthSet` advances clocks. `ForestSet` propagates stand changes to its `Plant` children before `PlantRenderSet` updates mesh handles. Children retain their identities as the stand ages. A standalone scene can omit the editor and use these plugins independently.

Installing the GPU plugin leaves existing `Plant` entities on the mesh path until you supply groups. [Studio's integration](src/studio/vegetation.rs) runs after `ForestSet` and before `PlantRenderSet`. It creates groups from changed recipes and placements, reuses unchanged groups, and marks the corresponding roots with `treegen_render::gpu::GpuManaged` to suppress duplicate mesh generation. Removing the marker restores normal mesh generation. Keep group membership in sync with entity transforms, visibility and removal in your own systems.

For standalone atlas cards, install `treegen_render::impostor::ImpostorPlugin` and spawn clones of an `Impostor` created from an atlas. Each clone shares one quad, an `ImpostorMaterial` and a texture. The [vertex shader](crates/treegen_render/src/impostor.wgsl) chooses the facing direction and atlas tile per view, including perspective and orthographic cameras. See the [constructor example](crates/treegen_render/src/impostor.rs).

Query `&treegen_render::PlantCost` on mesh-backed plants after `PlantRenderSet`. Its `parts` contain asset IDs and logical sizes. Deduplicate those IDs to estimate a stand's payload. The component updates on a rebuild or cache lookup and is removed when the entity loses `Plant` or gains `GpuManaged`. The reusable `treegen_render::bench` module exposes blocking and incremental CPU tests. In the editor, `ProfilerPlugin` coordinates typed Bevy messages, image targets and asset queries. `TimingPlugin` collects clock samples and adds native render graph nodes around the camera driver.

The live graph uses Block, Position and Wire components. The graph document is stored with the recipe, while Board holds pan, zoom, selection and a cached canvas. Changing only card coordinates does not regenerate a mesh. Geometry, placement, shader evaluation and export remain pure Rust APIs so they also work in headless tools.

### How the UI works

The binary registers `StudioPlugin` alongside `TreePlugin` and `GpuVegetationPlugin`. Bevy Immediate 0.4 builds and reuses native Bevy UI entities. The library keeps only one page of asset rows alive. Bevy Flair 0.6 styles those same entities, including button states, text, spacing, sliders and colours. Both versions target Bevy 0.17.3.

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
| Materials | Ten bark families, curved and alpha-masked foliage, vertex colours, GPU wind and a visual node graph with nine preset styles. Full compute shadows follow wind. Racing shadows use the resting pose. Bevy mesh shadows use the resting pose. GPU graph evaluation stores per-vertex roughness and metallic. CPU exports average them per surface. Full texture-space node baking and the neural prompt model are absent. |
| Forest and impostors | Flat ground, seeded plant placements and a single elevation ring. The port does not implement terrain editing, full-sphere capture, parallax reprojection or multi-frame blending. |
| Interchange | JSON recipe overlays preserve unknown keys without evaluating all of them. Three independent GLBs, single GLB and OBJ. No FBX, PTT1, engine kits, rig, collision export or shared-material LOD container. |
| Platform | Native desktop, headless CLI, WebGPU and WebGL 2 editors, and compact WebAssembly viewer. Dense recipes, CPU fallbacks and multi-level downloads can block the browser main thread. |

## Verification

```sh
cargo test --workspace --locked
cargo test --workspace --locked cache_benchmark -- --ignored --nocapture
cargo test --locked -p treegen_render --lib gpu:: -- --ignored --nocapture
cargo run --release --locked -p treegen_core --example bench
cargo run --release --locked -p treegen_core --example plan_times
cargo test --locked -p treegen_render --lib placement_benchmark -- --ignored --nocapture
node web/check.mjs dist --catalog --track
```

Tests exercise recipe resolution, graph validation and editing, entity reuse and cleanup, growth and stand clocks, forest layout, mixed renderer selection, bark textures, atlas maps, geometry and exports. The optional `gpu::` tests require a native compute adapter, including software Vulkan. They read back expanded geometry and generated bark and leaf mipmaps for comparison against the CPU reference. They also verify clipped indices, instance overflow, shadow caster selection, staged updates and impostor coverage.

The compact WebAssembly check generates all 1,444 catalog models at low detail. It also validates masked leaf and bark PNGs, zoom, all nine shader presets, site-dependent growth, grass and shrubs. The check initializes both Bevy modules and verifies their browser driver bindings without launching a window. Exercise `?backend=webgpu` and `?backend=webgl` in a browser to check presentation and file dialogs.

The generator benchmark measures fresh mesh generation after catalog loading. The cache test times mesh, material and texture preparation for English Oak at balanced detail, then checks repeated handle reuse. Both exclude GPU upload, rendering, UI and browser startup. They do not measure an end-to-end speedup.

## Attribution

The original MIT-licensed source, formulas and data are from SamG-Coder and contributors at commit bab6219ecce28b774a1096cab95cd4c7b350b0dd. See [LICENSE](LICENSE). The embedded catalog was derived by enumerating assetCatalog from src/catalog.js in upstream order and resolving rules({species: name}) from src/rules.js for each record. Each entry includes the common name, botanical name, asset kind, type, lowercased search terms and complete resolved recipe. The Rust application uses this snapshot directly.


Inter is distributed under the SIL Open Font License. The embedded masks use Lucide icons derived in part from Feather. License notices are in `src/ui_assets` and alongside the Linux executable.
