# treegen_nodes

A renderer-independent compiler, WGSL generator and CPU evaluator for version 1 TreeGen shader graphs. It requires only serde and serde_json. Graphs can be compiled once and reused for many meshes. Compilation validates node IDs, stages, socket types, parameter types and ranges, profile dependencies, missing inputs and cycles. It emits typed operations with integer register references. No strings are parsed or memory allocated inside the vertex loop.

```rust
let graph = treegen_nodes::Graph::compile(&serde_json::json!("sakura")).unwrap();
let mut p = [[0.0, 1.0, 0.0]];
let mut n = [[0.0, 1.0, 0.0]];
let mut rgba = [[0.2, 0.6, 0.3, 1.0]];
graph.apply(true, 1.0, &mut p, &mut n, &mut rgba, &[[0.5, 0.5]]);
```

Use the same maximum positive Y as the height span for both surfaces. Pass true for leaves and false for bark. Positions, unit normals, linear RGBA colours and UVs must have matching lengths. Apply to the original mesh once per change to avoid compounding a deformation.

`Graph::wgsl()` produces typed WGSL helpers from the same validated registers. It returns `None` for a connected opacity output, which needs blending. Pass the ordered light fields from `Graph::gpu_fields()` to the renderer. The [compute integration](../treegen_render/src/gpu/graph.rs) binds the vertex data and dispatches the generated code. Only numerical settings from validated operations are included in WGSL. Node IDs, labels and user strings stay in the editor.

The input can be null, false, a preset slug or a graph. For an editable graph clone `treegen_nodes::preset("gale").unwrap()`. See [presets.json](presets.json) for all nine recipes and [schema.json](schema.json) for sockets and parameter defaults. This custom graph bends the top of the tree along X by 20 percent of its height.

```json
{
  "version": 1,
  "vertex": [
    {"id":"top", "type":"height"},
    {"id":"amount", "type":"scale", "inputs":{"x":"top"}, "params":{"scale":0.2}},
    {"id":"out", "type":"vertex", "inputs":{"bend":"amount"}}
  ]
}
```

## Editing

`edit::starter()` creates a neutral three-stage document. Use `edit::available`, `add`, `duplicate`, `wire`, `remove` and `set_muted` to build and modify it. Indices belong to a stage and connections use stable node IDs. Each edit validates a draft before replacing the document. Wire an input with `Some(source_index)` and disconnect it with `None`.

## Scope

- The mesh painter evaluates colour, opacity, ambient occlusion, vertex tint, bend, sweep, spread, twist and blade size. Shape deformation transforms normals through the inverse transpose of its local Jacobian. Leaf scale uses the generator's 9, 15 or 27 vertex blade layouts.
- Canopy and sky lighting use a smoothed foliage density volume. Wood uses a height and normal approximation because surfaces are supplied separately.
- Surface passes sample generated colours and UVs at vertices. Grain uses luminance. Edge uses UV bounds. Texture-only channels use flat starting values. `Graph::apply` returns material overrides including unlit, alpha blending and mean surface roughness and metallic values. The Bevy renderer and GLB writer consume them. Normal, height and relief connections are validated but do not emit standalone texture maps.
- The graph data and formulas are adapted from the MIT-licensed TreeGen Studio 2.15.0, SamG-Coder and contributors. See LICENSE.
