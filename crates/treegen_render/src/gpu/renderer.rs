use super::{GpuScene, Group, maps::Maps};
use bevy::{
    core_pipeline::core_3d::graph::{Core3d, Node3d},
    ecs::query::QueryItem,
    prelude::{
        Commands, Component, Entity, IntoScheduleConfigs, Mat4, Msaa, Query, Res, ResMut, Resource,
        SubApp, Time, Vec3, World,
    },
    render::{
        Render, RenderSystems,
        render_graph::{
            NodeRunError, RenderGraphContext, RenderGraphExt, RenderLabel, ViewNode, ViewNodeRunner,
        },
        renderer::{RenderContext, RenderDevice, RenderQueue, WgpuWrapper},
        view::{ExtractedView, ViewDepthTexture, ViewTarget},
    },
};
use std::{collections::HashMap, sync::Arc};
use wgpu::{util::DeviceExt, *};

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "cluster_tests.rs"]
mod cluster_tests;
#[path = "clusters.rs"]
mod clusters;
use clusters::{ClusterPrograms, Clusters};

const TILE: u32 = 320;
const SHADOW: u32 = 1536;
const INSTANCE_BYTES: u64 = size_of::<super::Placement>() as u64;
const DRAW_BYTES: u64 = 20;
const BUCKETS: u64 = 5;
// Draws 0..3 use wood ranges, 3 is the card, 4 is the complete shadow
// caster and 5 reserves clipped slots. Draws 6..9 share the first three
// instance streams to draw their corresponding alpha-tested leaf ranges.
const COMMAND_BYTES: u64 = DRAW_BYTES * 9;
const REVERSED: TextureFormat = TextureFormat::Depth32Float;
const FRAME_BYTES: u64 = 192;
const DRAW: &str = concat!(include_str!("frame.wgsl"), "\n", include_str!("draw.wgsl"));
const CULL: &str = concat!(include_str!("frame.wgsl"), "\n", include_str!("cull.wgsl"));

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct VegetationPass;

pub(super) fn install(app: &mut SubApp) {
    app.init_resource::<Cache>()
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareBindGroups))
        .add_render_graph_node::<ViewNodeRunner<Vegetation>>(Core3d, VegetationPass)
        .add_render_graph_edges(
            Core3d,
            (
                Node3d::MainOpaquePass,
                VegetationPass,
                Node3d::MainTransmissivePass,
            ),
        );
}

pub(super) fn buffer(device: &Device, label: &str, usage: BufferUsages, size: u64) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}
pub(super) fn upload<T: bytemuck::Pod>(
    device: &Device,
    name: &str,
    usage: BufferUsages,
    data: &[T],
) -> Buffer {
    device.create_buffer_init(&util::BufferInitDescriptor {
        label: Some(name),
        usage,
        contents: bytemuck::cast_slice(data),
    })
}
pub(super) fn bind(
    device: &Device,
    layout: &BindGroupLayout,
    resources: &[BindingResource<'_>],
) -> BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .enumerate()
        .map(|(i, r)| BindGroupEntry {
            binding: i as u32,
            resource: r.clone(),
        })
        .collect();
    device.create_bind_group(&BindGroupDescriptor {
        layout,
        label: Some("Vegetation"),
        entries: &entries,
    })
}
pub(super) fn layout(
    device: &Device,
    types: &[BindingType],
    visibility: ShaderStages,
) -> BindGroupLayout {
    let entries: Vec<_> = types
        .iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry {
            binding: i as u32,
            visibility,
            ty: *ty,
            count: None,
        })
        .collect();
    device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        entries: &entries,
        label: Some("Vegetation"),
    })
}
fn texture(device: &Device, format: TextureFormat, w: u32, h: u32) -> TextureView {
    device
        .create_texture(&TextureDescriptor {
            label: Some("Vegetation target"),
            format,
            size: Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}
fn compute(
    device: &Device,
    name: &str,
    text: &str,
    layout: Option<&PipelineLayout>,
) -> ComputePipeline {
    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some(name),
        source: ShaderSource::Wgsl(text.into()),
    });
    device.create_compute_pipeline(&ComputePipelineDescriptor {
        label: Some(name),
        layout,
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    })
}
struct Programs {
    fields: std::sync::OnceLock<super::fields::Fields>,
    expand: ComputePipeline,
    cull: ComputePipeline,
    clusters: Option<ClusterPrograms>,
    draw: ShaderModule,
    material: BindGroupLayout,
    view: BindGroupLayout,
    sampler: Sampler,
    shade: TextureView,
    lighting: BindGroup,
    comparison: Sampler,
    shade_layout: BindGroupLayout,
    atlas: RenderPipeline,
    shadow: RenderPipeline,
    strips: Buffer,
    card_bounds: ComputePipeline,
    maps: Maps,
}
struct Target {
    mesh: RenderPipeline,
    wood: RenderPipeline,
    leaves: RenderPipeline,
    card: RenderPipeline,
    ground: RenderPipeline,
    circuit: RenderPipeline,
}
#[derive(Clone, Copy)]
enum Kind {
    Mesh,
    Wood,
    Leaves,
    Card,
    Ground,
    Circuit,
    Atlas,
    Shadow,
}
struct Pipeline<'a> {
    device: &'a Device,
    draw: &'a ShaderModule,
    material: &'a BindGroupLayout,
    view: &'a BindGroupLayout,
    shade: &'a BindGroupLayout,
}
impl Pipeline<'_> {
    fn build(&self, kind: Kind, format: TextureFormat, samples: u32) -> RenderPipeline {
        const GEOMETRY: [VertexAttribute; 4] =
            vertex_attr_array![0=>Float32x3,1=>Unorm8x4,2=>Snorm8x4,3=>Float16x2];
        const INSTANCE: [VertexAttribute; 2] = vertex_attr_array![4=>Float32x4,5=>Float32x4];
        let vertices = VertexBufferLayout {
            array_stride: super::VERTEX_BYTES as u64,
            step_mode: VertexStepMode::Vertex,
            attributes: &GEOMETRY,
        };
        let instances = VertexBufferLayout {
            array_stride: INSTANCE_BYTES,
            step_mode: VertexStepMode::Instance,
            attributes: &INSTANCE,
        };
        let buffers = [vertices, instances];
        let (vs, fs, inputs) = match kind {
            Kind::Mesh => ("geometry", "foliage", &buffers[..]),
            Kind::Wood => ("geometry", "bark_only", &buffers[..]),
            Kind::Leaves => ("geometry", "leaf_only", &buffers[..]),
            Kind::Card => ("billboard", "distant", &buffers[1..]),
            Kind::Ground => ("floor_vertex", "receiver", &buffers[..0]),
            Kind::Circuit => ("circuit_vertex", "road", &buffers[..0]),
            Kind::Atlas => ("bake", "paint", &buffers[..1]),
            Kind::Shadow => ("caster", "shadow", &buffers[..]),
        };
        let count = match kind {
            Kind::Atlas => 1,
            Kind::Shadow => 2,
            _ => 3,
        };
        let layers = [self.material, self.view, self.shade];
        let layout = self
            .device
            .create_pipeline_layout(&PipelineLayoutDescriptor {
                bind_group_layouts: &layers[..count],
                push_constant_ranges: &[],
                label: Some(vs),
            });
        let ground = matches!(kind, Kind::Ground);
        let targets = [Some(ColorTargetState {
            format,
            blend: ground.then_some(BlendState::ALPHA_BLENDING),
            write_mask: ColorWrites::ALL,
        })];
        self.device
            .create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(&layout),
                vertex: VertexState {
                    module: self.draw,
                    entry_point: Some(vs),
                    buffers: inputs,
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: self.draw,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: if matches!(kind, Kind::Shadow) {
                        &[]
                    } else {
                        &targets
                    },
                }),
                primitive: PrimitiveState {
                    topology: if ground || matches!(kind, Kind::Circuit) {
                        PrimitiveTopology::TriangleStrip
                    } else {
                        PrimitiveTopology::TriangleList
                    },
                    ..Default::default()
                },
                depth_stencil: Some(DepthStencilState {
                    format: REVERSED,
                    depth_write_enabled: !ground,
                    depth_compare: CompareFunction::GreaterEqual,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                multiview: None,
                cache: None,
            })
    }
}
impl Programs {
    fn new(d: &Device) -> Self {
        let buf = |ty| BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let uniform = buf(BufferBindingType::Uniform);
        let storage = |read_only| buf(BufferBindingType::Storage { read_only });
        let image = |sample_type| BindingType::Texture {
            sample_type,
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        };
        let color = image(TextureSampleType::Float { filterable: true });
        let material = layout(
            d,
            &[
                uniform,
                color,
                color,
                BindingType::Sampler(SamplerBindingType::Filtering),
            ],
            ShaderStages::VERTEX_FRAGMENT,
        );
        let view = layout(
            d,
            &[uniform],
            ShaderStages::VERTEX_FRAGMENT | ShaderStages::COMPUTE,
        );
        let shade_layout = layout(
            d,
            &[
                image(TextureSampleType::Depth),
                BindingType::Sampler(SamplerBindingType::Comparison),
            ],
            ShaderStages::FRAGMENT,
        );
        let culled = layout(
            d,
            &[storage(true), storage(false), storage(false), uniform],
            ShaderStages::COMPUTE,
        );
        let cl = d.create_pipeline_layout(&PipelineLayoutDescriptor {
            bind_group_layouts: &[&culled, &view],
            push_constant_ranges: &[],
            label: Some("Canopy culling"),
        });
        let expand = compute(d, "Canopy expansion", include_str!("expand.wgsl"), None);
        let cull = compute(d, "Canopy culling", CULL, Some(&cl));
        let draw = d.create_shader_module(ShaderModuleDescriptor {
            label: Some("Canopy rendering"),
            source: ShaderSource::Wgsl(DRAW.into()),
        });
        let maker = Pipeline {
            device: d,
            draw: &draw,
            material: &material,
            view: &view,
            shade: &shade_layout,
        };
        let atlas = maker.build(Kind::Atlas, TextureFormat::Rgba8UnormSrgb, 1);
        let shadow = maker.build(Kind::Shadow, TextureFormat::Rgba8UnormSrgb, 1);
        let sampler = d.create_sampler(&SamplerDescriptor {
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: FilterMode::Linear,
            ..Default::default()
        });
        let shade = texture(d, REVERSED, SHADOW, SHADOW);
        let cmp = d.create_sampler(&SamplerDescriptor {
            compare: Some(CompareFunction::GreaterEqual),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let lighting = bind(
            d,
            &shade_layout,
            &[
                BindingResource::TextureView(&shade),
                BindingResource::Sampler(&cmp),
            ],
        );
        let card_bounds = compute(
            d,
            "Analyze canopy coverage",
            include_str!("card_bounds.wgsl"),
            None,
        );
        let strips = upload(
            d,
            "Impostor strips",
            BufferUsages::INDEX,
            &(0..16u32)
                .flat_map(|band| [0u32, 1, 2, 0, 2, 3].map(|v| band * 4 + v))
                .collect::<Vec<_>>(),
        );
        let use_clusters = d.limits().max_storage_buffers_per_shader_stage >= 4;
        #[cfg(not(target_arch = "wasm32"))]
        let use_clusters = use_clusters && std::env::var("TREEGEN_CLUSTERS").as_deref() != Ok("0");
        Self {
            clusters: use_clusters.then(|| ClusterPrograms::new(d, &view)),
            expand,
            cull,
            draw,
            material,
            view,
            sampler,
            shade,
            lighting,
            comparison: cmp,
            shade_layout,
            atlas,
            shadow,
            strips,
            card_bounds,
            maps: Maps::new(d),
            fields: Default::default(),
        }
    }
    fn target(&self, d: &Device, format: TextureFormat, samples: u32) -> Target {
        let maker = Pipeline {
            device: d,
            draw: &self.draw,
            material: &self.material,
            view: &self.view,
            shade: &self.shade_layout,
        };
        Target {
            mesh: maker.build(Kind::Mesh, format, samples),
            wood: maker.build(Kind::Wood, format, samples),
            leaves: maker.build(Kind::Leaves, format, samples),
            card: maker.build(Kind::Card, format, samples),
            ground: maker.build(Kind::Ground, format, samples),
            circuit: maker.build(Kind::Circuit, format, samples),
        }
    }
}
fn depth(view: &TextureView) -> RenderPassDepthStencilAttachment<'_> {
    RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(Operations {
            load: LoadOp::Clear(0.),
            store: StoreOp::Store,
        }),
        stencil_ops: None,
    }
}
struct Level {
    vertex: Buffer,
    index: Buffer,
    material: BindGroup,
    count: u32,
}
struct Tiles {
    bark: Option<treegen_core::bark::Bark>,
    leaf: Option<treegen_core::leaf::Leaf>,
    wood_view: TextureView,
    leaf_view: TextureView,
}

struct Resident {
    painter: Option<super::graph::Painter>,
    tiles: Tiles,
    source: Arc<Group>,
    levels: Vec<Level>,
    clusters: Option<Clusters>,
    billboard: Option<BindGroup>,
    cull: BindGroup,
    trees: Buffer,
    bounds: [u32; 8],
    draw: Buffer,
    reset: Buffer,
    visible: Buffer,
    stride: u64,
}
impl Resident {
    fn new(
        source: Arc<Group>,
        d: &Device,
        q: &Queue,
        programs: &Programs,
        enc: &mut CommandEncoder,
        old: &[Resident],
    ) -> Self {
        let proto = &source.prototype;
        let painter = proto.style.as_ref().map(|style| {
            old.iter()
                .find_map(|b| {
                    b.source
                        .prototype
                        .style
                        .as_ref()
                        .filter(|prev| prev.same(style))
                        .and(b.painter.as_ref())
                })
                .cloned()
                .unwrap_or_else(|| super::graph::Painter::new(d, style))
        });
        let maps = &programs.maps;
        // Reuse full tile chains across geometry or placement edits. Look
        // only at the replaced scene so no unbounded texture cache is needed.
        let bark = treegen_core::bark::Bark::from_recipe(&proto.recipe);
        let key = treegen_core::leaf::Leaf::from_recipe(&proto.recipe);
        let wood = old
            .iter()
            .find(|b| b.tiles.bark == bark)
            .map(|b| b.tiles.wood_view.clone())
            .unwrap_or_else(|| maps.create(d, q, enc, &proto.recipe, false).0);
        let leaf = old
            .iter()
            .find(|b| b.tiles.leaf == key)
            .map(|b| b.tiles.leaf_view.clone())
            .unwrap_or_else(|| maps.create(d, q, enc, &proto.recipe, true).0);
        let bounds = proto.plans.iter().fold([Vec3::ZERO; 2], |[lo, hi], p| {
            [lo.min(p.bounds[0]), hi.max(p.bounds[1])]
        });
        let mid = (bounds[0].y + bounds[1].y) * 0.5;
        let width = bounds[0].abs().max(bounds[1].abs());
        let extent = Vec3::new(width.x, (bounds[1].y - bounds[0].y) * 0.5, width.z);
        let span = 2.06 * extent.y.max(extent.x.hypot(extent.z)).max(0.01);
        let height = treegen_core::num(&proto.recipe, "height", 10.).clamp(0.005, 150.);
        let surface = |key, fallback| treegen_core::num(&proto.recipe, key, fallback);
        let mat = |wood_count, bark_or_bounds: &TextureView, foliage: &TextureView| {
            let params = upload(
                d,
                "Plant material",
                BufferUsages::UNIFORM,
                &[
                    height.to_bits(),
                    wood_count,
                    span.to_bits(),
                    mid.to_bits(),
                    surface("roughness", 0.7).clamp(0.09, 1.).to_bits(),
                    surface("leafRoughness", 0.7).clamp(0.09, 1.).to_bits(),
                    surface("transmission", 1.).clamp(0., 2.).to_bits(),
                    u32::from(proto.style.as_ref().is_some_and(|style| style.unlit)),
                ],
            );
            bind(
                d,
                &programs.material,
                &[
                    params.as_entire_binding(),
                    BindingResource::TextureView(bark_or_bounds),
                    BindingResource::TextureView(foliage),
                    BindingResource::Sampler(&programs.sampler),
                ],
            )
        };
        let mut levels = vec![];
        let mut commands = [[0u32; 5]; 9];
        for (i, p) in proto.plans.iter().enumerate() {
            let inputs = upload(
                d,
                "Branch, shoot and blade records",
                BufferUsages::STORAGE,
                &p.data,
            );
            let vertex = buffer(
                d,
                "Expanded vertices",
                BufferUsages::VERTEX | BufferUsages::STORAGE,
                u64::from(p.vertices) * super::VERTEX_BYTES as u64,
            );
            let count = p.wood_indices + p.leaf_indices;
            let index = buffer(
                d,
                "Expanded indices",
                BufferUsages::INDEX | BufferUsages::STORAGE,
                u64::from(count) * 4,
            );
            let batch = bind(
                d,
                &programs.expand.get_bind_group_layout(0),
                &[
                    inputs.as_entire_binding(),
                    vertex.as_entire_binding(),
                    index.as_entire_binding(),
                ],
            );
            {
                let mut pass = enc.begin_compute_pass(&ComputePassDescriptor {
                    label: Some("Expand botanical records"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&programs.expand);
                pass.set_bind_group(0, &batch, &[]);
                pass.dispatch_workgroups(p.workgroups, 1, 1);
            }
            if let (Some(painter), Some(style)) = (&painter, &proto.style) {
                let fields = programs
                    .fields
                    .get_or_init(|| super::fields::Fields::new(d));
                painter.paint(d, enc, fields, style, p, &vertex);
            }
            levels.push(Level {
                vertex,
                index,
                count,
                material: mat(p.wood_vertices, &wood, &leaf),
            });
            commands[i][0] = p.wood_indices;
            commands[i + 6] = [p.leaf_indices, 0, p.wood_indices, 0, 0];
        }
        let last = levels.last().unwrap();
        let adaptive = levels.len() > 1;
        commands[4][0] = last.count;
        let billboard = adaptive.then(|| {
            let atlas = texture(d, TextureFormat::Rgba8UnormSrgb, 4 * TILE, 4 * TILE);
            let z = texture(d, REVERSED, 4 * TILE, 4 * TILE);
            let mut pass = enc.begin_render_pass(&RenderPassDescriptor {
                label: Some("Sixteen-view canopy atlas"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &atlas,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(depth(&z)),
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            pass.set_pipeline(&programs.atlas);
            let canopy = &levels[1];
            pass.set_bind_group(0, &canopy.material, &[]);
            pass.set_vertex_buffer(0, canopy.vertex.slice(..));
            pass.set_index_buffer(canopy.index.slice(..), IndexFormat::Uint32);
            pass.draw_indexed(0..canopy.count, 0, 0..16);
            drop(pass);
            // The card pipeline has no bark lookup. Reuse that texture
            // binding for a 1 KiB map of occupied horizontal intervals.
            let spans = d
                .create_texture(&TextureDescriptor {
                    label: Some("Canopy silhouettes"),
                    size: Extent3d {
                        width: 16,
                        height: 16,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: TextureFormat::Rgba8Unorm,
                    usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            let coverage = bind(
                d,
                &programs.card_bounds.get_bind_group_layout(0),
                &[
                    BindingResource::TextureView(&atlas),
                    BindingResource::TextureView(&spans),
                ],
            );
            let mut pass = enc.begin_compute_pass(&ComputePassDescriptor {
                label: Some("Trim empty canopy bands"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&programs.card_bounds);
            pass.set_bind_group(0, &coverage, &[]);
            pass.dispatch_workgroups(16, 16, 1);
            commands[3][0] = 16 * 6;
            mat(0, &spans, &atlas)
        });
        let reset = upload(
            d,
            "Indirect draw template",
            BufferUsages::COPY_SRC,
            &commands,
        );
        let draw = buffer(
            d,
            "Draw arguments",
            BufferUsages::INDIRECT | BufferUsages::STORAGE | BufferUsages::COPY_DST,
            COMMAND_BYTES,
        );
        let radius = extent.length() * if painter.is_some() { 4.5 } else { 1.08 };
        // Keep the spherical fallback for node graphs. A deformation
        // can translate the crown beyond the pre-graph cylinder.
        let (radial, vertical) = if painter.is_some() {
            (0., 0.)
        } else {
            (
                proto.plans.iter().map(|p| p.radial).fold(0., f32::max),
                extent.y,
            )
        };
        // Two compacted copies at most, scoped to the largest near LOD.
        // Cap transient index storage at 16 MiB per eligible prototype.
        let cluster_programs = programs
            .clusters
            .as_ref()
            .filter(|_| adaptive && (49152..=2097152).contains(&levels[0].count));
        let bounds = [
            if cluster_programs.is_some() {
                (clusters::SLOTS as f32).to_bits()
            } else {
                0
            },
            mid.to_bits(),
            height.to_bits(),
            radius.to_bits(),
            source.len() as u32,
            u32::from(adaptive),
            radial.to_bits(),
            vertical.to_bits(),
        ];
        let (trees, visible, stride, cull) =
            Self::instance_buffers(d, programs, &source, &draw, &bounds);
        let clusters =
            cluster_programs.map(|p| Clusters::new(d, enc, p, &levels[0], &visible, height));
        let tiles = Tiles {
            bark,
            leaf: key,
            wood_view: wood,
            leaf_view: leaf,
        };
        Self {
            source,
            levels,
            clusters,
            billboard,
            draw,
            reset,
            visible,
            stride,
            cull,
            trees,
            bounds,
            tiles,
            painter,
        }
    }
    fn instance_buffers(
        d: &Device,
        programs: &Programs,
        source: &Group,
        draw: &Buffer,
        bounds: &[u32; 8],
    ) -> (Buffer, Buffer, u64, BindGroup) {
        let n = source.len() as u32;
        let stride = INSTANCE_BYTES * u64::from(n);
        let trees = upload(
            d,
            "Placements",
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
            &source.placements,
        );
        let visible = buffer(
            d,
            "Visible transforms",
            BufferUsages::STORAGE | BufferUsages::VERTEX | BufferUsages::COPY_DST,
            stride * BUCKETS + INSTANCE_BYTES * f32::from_bits(bounds[0]) as u64,
        );
        let bounds = upload(d, "Batch extent", BufferUsages::UNIFORM, bounds);
        let cull = bind(
            d,
            &programs.cull.get_bind_group_layout(0),
            &[
                trees.as_entire_binding(),
                visible.as_entire_binding(),
                draw.as_entire_binding(),
                bounds.as_entire_binding(),
            ],
        );
        (trees, visible, stride, cull)
    }
    fn replant(&mut self, source: Arc<Group>, d: &Device, queue: &Queue, programs: &Programs) {
        debug_assert!(Arc::ptr_eq(&self.source.prototype, &source.prototype));
        if self.source.len() == source.len() {
            queue.write_buffer(&self.trees, 0, bytemuck::cast_slice(&source.placements));
        } else {
            self.bounds[4] = source.len() as u32;
            (self.trees, self.visible, self.stride, self.cull) =
                Self::instance_buffers(d, programs, &source, &self.draw, &self.bounds);
            if let (Some(c), Some(p)) = (&mut self.clusters, &programs.clusters) {
                c.rebind(d, p, &self.levels[0], &self.visible);
            }
        }
        self.source = source;
    }
    fn emit(&self, pass: &mut RenderPass<'_>, bucket: u64, mesh: &Level) {
        pass.set_bind_group(0, &mesh.material, &[]);
        pass.set_vertex_buffer(0, mesh.vertex.slice(..));
        let stream = if bucket >= 6 { bucket - 6 } else { bucket };
        pass.set_vertex_buffer(
            1,
            self.visible
                .slice(stream * self.stride..(stream + 1) * self.stride),
        );
        pass.set_index_buffer(mesh.index.slice(..), IndexFormat::Uint32);
        pass.draw_indexed_indirect(&self.draw, bucket * DRAW_BYTES);
    }
}

#[path = "shadow_cache.rs"]
mod shadow_cache;
use shadow_cache::{Refresh, ShadowCache};

type Key = (TextureFormat, u32);
struct Resources {
    programs: Programs,
    batches: Vec<Resident>,
    targets: HashMap<Key, Target>,
    shadow: std::sync::Mutex<ShadowCache>,
    standby: Option<(TextureView, BindGroup)>,
}

#[derive(Resource, Default)]
struct Cache(Option<WgpuWrapper<Resources>>);
#[derive(Component)]
struct Eye(WgpuWrapper<(Buffer, BindGroup)>);

fn prepare(
    mut commands: Commands,
    mut cache: ResMut<Cache>,
    scene: Res<GpuScene>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    views: Query<(Entity, &ViewTarget, &Msaa, Option<&Eye>), bevy::prelude::With<ViewDepthTexture>>,
) {
    if scene.groups.is_empty() {
        if let Some(res) = cache.0.as_mut() {
            res.batches.clear();
            *res.shadow.get_mut().unwrap() = ShadowCache::default();
        }
        return;
    }
    if !scene.supported || (!scene.enabled && scene.demo_circuit.is_none()) {
        return;
    }
    let d = device.wgpu_device();
    let state = &mut **cache.0.get_or_insert_with(|| {
        WgpuWrapper::new(Resources {
            programs: Programs::new(d),
            batches: Vec::new(),
            targets: HashMap::new(),
            shadow: Default::default(),
            standby: None,
        })
    });
    if scene.racing && scene.track && state.standby.is_none() {
        let standby = texture(d, REVERSED, SHADOW, SHADOW);
        let lighting = bind(
            d,
            &state.programs.shade_layout,
            &[
                BindingResource::TextureView(&standby),
                BindingResource::Sampler(&state.programs.comparison),
            ],
        );
        state.standby = Some((standby, lighting));
    }
    if state.batches.len() != scene.groups.len()
        || !state
            .batches
            .iter()
            .zip(&scene.groups)
            .all(|(a, b)| Arc::ptr_eq(&a.source, b))
    {
        let mut enc = d.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("Prepare vegetation"),
        });
        *state.shadow.get_mut().unwrap() = ShadowCache::default();
        let mut old = std::mem::take(&mut state.batches);
        #[cfg(not(target_arch = "wasm32"))]
        let mut pending = Vec::new();
        for group in &scene.groups {
            let batch = if let Some(i) = old.iter().position(|b| Arc::ptr_eq(&b.source, group)) {
                old.swap_remove(i)
            } else if let Some(i) = old
                .iter()
                .position(|b| Arc::ptr_eq(&b.source.prototype, &group.prototype))
            {
                let mut batch = old.swap_remove(i);
                batch.replant(group.clone(), d, &queue, &state.programs);
                batch
            } else {
                #[cfg(not(target_arch = "wasm32"))]
                let timer = d
                    .features()
                    .contains(Features::TIMESTAMP_QUERY | Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
                    .then(|| {
                        let queries = d.create_query_set(&QuerySetDescriptor {
                            label: Some("Vegetation build"),
                            ty: QueryType::Timestamp,
                            count: 2,
                        });
                        group
                            .prototype
                            .build_ms
                            .store(0, std::sync::atomic::Ordering::Relaxed);
                        enc.write_timestamp(&queries, 0);
                        queries
                    });
                let resident =
                    Resident::new(group.clone(), d, &queue, &state.programs, &mut enc, &old);
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(queries) = timer {
                    enc.write_timestamp(&queries, 1);
                    let resolve = buffer(
                        d,
                        "Vegetation build time",
                        BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC,
                        16,
                    );
                    let stage = buffer(
                        d,
                        "Build timestamps",
                        BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                        16,
                    );
                    enc.resolve_query_set(&queries, 0..2, &resolve, 0);
                    enc.copy_buffer_to_buffer(&resolve, 0, &stage, 0, 16);
                    pending.push((Arc::downgrade(&group.prototype), stage));
                }
                resident
            };
            state.batches.push(batch);
        }
        queue.submit([enc.finish()]);
        // Mapping is asynchronous. Never poll, block the render thread or
        // retain obsolete groups when a user is dragging a parameter slider.
        #[cfg(not(target_arch = "wasm32"))]
        for (weak, stage) in pending {
            let scale = f64::from(queue.get_timestamp_period()) / 1e6;
            let read = stage.clone();
            stage.slice(..).map_async(MapMode::Read, move |ok| {
                if ok.is_ok()
                    && let Some(prototype) = weak.upgrade()
                {
                    let data = read.slice(..).get_mapped_range();
                    let ticks: &[u64] = bytemuck::cast_slice(&data);
                    let dt = ticks[1].saturating_sub(ticks[0]) as f64 * scale;
                    prototype
                        .build_ms
                        .store((dt as f32).to_bits(), std::sync::atomic::Ordering::Relaxed);
                    drop(data);
                    read.unmap();
                }
            });
        }
    }
    for (entity, target, msaa, eye) in &views {
        let key = (target.main_texture_format(), msaa.samples());
        state
            .targets
            .entry(key)
            .or_insert_with(|| state.programs.target(d, key.0, key.1));
        if eye.is_none() {
            let u = buffer(
                d,
                "Vegetation view",
                BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                FRAME_BYTES,
            );
            let b = bind(d, &state.programs.view, &[u.as_entire_binding()]);
            commands
                .entity(entity)
                .insert(Eye(WgpuWrapper::new((u, b))));
        }
    }
}

#[derive(Default)]
struct Vegetation;
impl ViewNode for Vegetation {
    type ViewQuery = (
        &'static ExtractedView,
        &'static ViewTarget,
        &'static ViewDepthTexture,
        &'static Msaa,
        &'static Eye,
    );
    fn run<'w>(
        &self,
        _: &mut RenderGraphContext,
        ctx: &mut RenderContext<'w>,
        (camera, target, z, msaa, eye): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let scene = world.resource::<GpuScene>();
        if (!scene.enabled && scene.demo_circuit.is_none())
            || scene.groups.is_empty()
            || !scene.supported
        {
            return Ok(());
        }
        let Some(state) = world.resource::<Cache>().0.as_ref() else {
            return Ok(());
        };
        let Some(programs) = state
            .targets
            .get(&(target.main_texture_format(), msaa.samples()))
        else {
            return Ok(());
        };
        let pose = &camera.world_from_view;
        let clip = camera
            .clip_from_world
            .unwrap_or_else(|| camera.clip_from_view * pose.to_matrix().inverse());
        let position = pose.translation();
        let sun = scene.sun.normalize_or(Vec3::new(0.6, 0.8, 0.));
        let (center, radius) = if scene.track {
            let mut v = position + *pose.forward() * 26.;
            v.y = 0.;
            ((v * 8.).round() / 8., 46.)
        } else {
            (Vec3::ZERO, 15.)
        };
        let racing = scene.track && scene.racing;
        let shadow = state
            .shadow
            .lock()
            .unwrap()
            .select(center, sun, racing && scene.enabled);
        let center = shadow.center;
        let up = if sun.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
        let light = Mat4::orthographic_rh(-radius, radius, -radius, radius, 2.5 * radius, 0.01)
            * Mat4::look_at_rh(center + sun * 1.25 * radius, center, up);
        let seconds = world.resource::<Time>().elapsed_secs_wrapped();
        let mut frame = [0f32; 48];
        frame[..16].copy_from_slice(&clip.to_cols_array());
        frame[16..32].copy_from_slice(&light.to_cols_array());
        frame[32..36].copy_from_slice(&position.extend(seconds).to_array());
        frame[36..40].copy_from_slice(&sun.extend(scene.wind).to_array());
        frame[44] = u8::from(racing) as f32;
        frame[45] = match shadow.refresh {
            Refresh::All => 0.,
            Refresh::Reuse => 1.,
            Refresh::Slice(id) => 2. + f32::from(id),
        };
        frame[46] = shadow.shift.x;
        frame[47] = shadow.shift.z;
        frame[40..44].copy_from_slice(&[
            center.x,
            center.z,
            radius,
            scene
                .demo_circuit
                .map(|radius| if scene.enabled { radius } else { -radius })
                .unwrap_or(if scene.track { 1. } else { 0. }),
        ]);
        let (u, view) = &*eye.0;
        world
            .resource::<RenderQueue>()
            .write_buffer(u, 0, bytemuck::cast_slice(&frame));
        let gpu = &state.programs;
        let (other_z, other_light) = state
            .standby
            .as_ref()
            .map(|(z, l)| (z, l))
            .unwrap_or((&gpu.shade, &gpu.lighting));
        let lighting = if shadow.second {
            other_light
        } else {
            &gpu.lighting
        };
        #[cfg(not(target_arch = "wasm32"))]
        use bevy::render::diagnostic::RecordDiagnostics;
        #[cfg(not(target_arch = "wasm32"))]
        let recorder = ctx
            .render_device()
            .features()
            .contains(Features::TIMESTAMP_QUERY | Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
            .then(|| ctx.diagnostic_recorder());
        let encoder = ctx.command_encoder();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(r) = &recorder {
            r.begin_time_span(encoder, "vegetation".into());
            r.begin_time_span(encoder, "culling".into());
        }
        if scene.enabled {
            for batch in &state.batches {
                encoder.copy_buffer_to_buffer(&batch.reset, 0, &batch.draw, 0, COMMAND_BYTES);
                if !racing && let Some(c) = &batch.clusters {
                    encoder.clear_buffer(&batch.visible, batch.stride * BUCKETS, None);
                    c.reset(encoder);
                }
            }
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("Cull vegetation and choose LOD"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&gpu.cull);
            pass.set_bind_group(1, view, &[]);
            for batch in &state.batches {
                pass.set_bind_group(0, &batch.cull, &[]);
                pass.dispatch_workgroups((batch.source.len() as u32).div_ceil(64), 1, 1);
            }
            if !racing && let Some(programs) = &gpu.clusters {
                for batch in &state.batches {
                    if let Some(c) = &batch.clusters {
                        c.compact(&mut pass, programs, view);
                    }
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(r) = &recorder {
            r.end_time_span(encoder);
            r.begin_time_span(encoder, "shadows".into());
        }
        if shadow.refresh != Refresh::Reuse && scene.enabled {
            let write_second = shadow.second ^ matches!(shadow.refresh, Refresh::Slice(_));
            let mut target = depth(if write_second { other_z } else { &gpu.shade });
            if matches!(shadow.refresh, Refresh::Slice(1..)) {
                target.depth_ops.as_mut().unwrap().load = LoadOp::Load;
            }
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("Canopy shadows"),
                color_attachments: &[],
                depth_stencil_attachment: Some(target),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&gpu.shadow);
            pass.set_bind_group(1, view, &[]);
            for batch in &state.batches {
                batch.emit(&mut pass, 4, batch.levels.last().unwrap());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(r) = &recorder {
            r.end_time_span(encoder);
            r.begin_time_span(encoder, "drawing".into());
        }
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("GPU vegetation"),
                color_attachments: &[Some(target.get_color_attachment())],
                depth_stencil_attachment: Some(z.get_attachment(StoreOp::Store)),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let vp = camera.viewport;
            pass.set_viewport(vp.x as f32, vp.y as f32, vp.z as f32, vp.w as f32, 0., 1.);
            pass.set_scissor_rect(vp.x, vp.y, vp.z, vp.w);
            if scene.demo_circuit.is_some() {
                pass.set_pipeline(&programs.circuit);
                pass.set_bind_group(0, &state.batches[0].levels[0].material, &[]);
                pass.set_bind_group(1, view, &[]);
                pass.set_bind_group(2, lighting, &[]);
                pass.draw(0..4, 0..1);
            }
            if scene.enabled {
                pass.set_bind_group(1, view, &[]);
                pass.set_bind_group(2, lighting, &[]);
                for (pipeline, first) in [(&programs.wood, 0), (&programs.leaves, 6)] {
                    pass.set_pipeline(pipeline);
                    for batch in &state.batches {
                        for (i, level) in batch.levels.iter().enumerate() {
                            let p = &batch.source.prototype.plans[i];
                            if (if first == 0 {
                                p.wood_indices
                            } else {
                                p.leaf_indices
                            }) != 0
                            {
                                batch.emit(&mut pass, first + i as u64, level);
                            }
                        }
                    }
                }
                if !racing {
                    for batch in &state.batches {
                        if let Some(c) = &batch.clusters {
                            let level = &batch.levels[0];
                            pass.set_pipeline(&programs.mesh);
                            pass.set_bind_group(0, &level.material, &[]);
                            pass.set_vertex_buffer(0, level.vertex.slice(..));
                            c.draw(&mut pass, level, &batch.visible);
                        }
                    }
                }
                pass.set_pipeline(&programs.card);
                for batch in &state.batches {
                    if let Some(card) = &batch.billboard {
                        pass.set_bind_group(0, card, &[]);
                        pass.set_vertex_buffer(
                            0,
                            batch.visible.slice(3 * batch.stride..4 * batch.stride),
                        );
                        pass.set_index_buffer(gpu.strips.slice(..), IndexFormat::Uint32);
                        pass.draw_indexed_indirect(&batch.draw, 3 * DRAW_BYTES);
                    }
                }
            }
            if scene.demo_circuit.is_none() {
                pass.set_pipeline(&programs.ground);
                pass.draw(0..4, 0..1);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(r) = &recorder {
            r.end_time_span(encoder);
            r.end_time_span(encoder);
        }
        Ok(())
    }
}
