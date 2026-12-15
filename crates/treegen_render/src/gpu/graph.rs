//! Compute pipeline for the editable material and deformation stages. A
//! pipeline is specialized once when the validated graph changes. Camera,
//! light and wind updates never compile a graph or touch vertex data.
use super::{
    fields::Fields,
    renderer::{bind, buffer, layout, upload},
};
use treegen_core::{nodes::Graph, plan::Plan};
use wgpu::*;

pub(super) struct Style {
    code: String,
    fields: Vec<(bool, [f32; 3], f32, f32, f32)>,
    pub unlit: bool,
}
impl Style {
    pub fn new(recipe: &serde_json::Value) -> Option<Self> {
        let graph = Graph::compile(recipe).ok()?;
        Some(Self {
            code: graph.wgsl()?,
            fields: graph.gpu_fields().collect(),
            unlit: graph.unlit,
        })
    }
    pub fn same(&self, other: &Self) -> bool {
        self.code == other.code
    }
}

#[derive(Clone)]
pub(super) struct Painter {
    group: BindGroupLayout,
    measure: ComputePipeline,
    blades: ComputePipeline,
    paint: ComputePipeline,
}
impl Painter {
    pub fn new(d: &Device, style: &Style) -> Self {
        let buf = |ty| BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let storage = |read_only| buf(BufferBindingType::Storage { read_only });
        let group = layout(
            d,
            &[
                storage(false),
                storage(false),
                buf(BufferBindingType::Uniform),
                storage(true),
            ],
            ShaderStages::COMPUTE,
        );
        let pl = d.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Plant node graph"),
            bind_group_layouts: &[&group],
            push_constant_ranges: &[],
        });
        let shader = d.create_shader_module(ShaderModuleDescriptor {
            label: Some("Plant node graph"),
            source: ShaderSource::Wgsl(
                format!("{}\n{}", style.code, include_str!("graph.wgsl")).into(),
            ),
        });
        let pipeline = |name| {
            d.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pl),
                module: &shader,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Self {
            group,
            measure: pipeline("measure"),
            blades: pipeline("scale_blades"),
            paint: pipeline("apply_graph"),
        }
    }
    pub fn paint(
        &self,
        d: &Device,
        enc: &mut CommandEncoder,
        fields: &Fields,
        style: &Style,
        plan: &Plan,
        mesh: &Buffer,
    ) {
        let n = plan.vertices;
        let wood = plan.wood_vertices;
        let [_, count, rows, mode] = plan.data[0];
        let stride = 3 * rows as u32;
        let stride =
            if mode == 0. && matches!(stride, 9 | 15 | 27) && (count as u32) * stride == n - wood {
                stride
            } else {
                0
            };
        let params = upload(
            d,
            "Graph vertex layout",
            BufferUsages::UNIFORM,
            &[wood, n, stride, style.fields.len() as u32],
        );
        let high = buffer(d, "Graph height", BufferUsages::STORAGE, 4);
        let dummy = buffer(d, "No light fields", BufferUsages::STORAGE, 16);
        let bind_graph = |lighting: &Buffer| {
            bind(
                d,
                &self.group,
                &[
                    mesh.as_entire_binding(),
                    high.as_entire_binding(),
                    params.as_entire_binding(),
                    lighting.as_entire_binding(),
                ],
            )
        };
        let first = bind_graph(&dummy);
        let dispatch =
            |enc: &mut CommandEncoder, group: &BindGroup, pipe: &ComputePipeline, groups: u32| {
                let mut pass = enc.begin_compute_pass(&ComputePassDescriptor {
                    label: Some("Apply node graph"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(groups, 1, 1);
            };
        dispatch(enc, &first, &self.measure, n.div_ceil(128));
        if stride != 0 && n > wood {
            dispatch(
                enc,
                &first,
                &self.blades,
                ((n - wood) / stride).div_ceil(64),
            );
        }
        let last = if !style.fields.is_empty() && n > wood {
            let light = fields.bake(d, enc, mesh, wood, n, stride, plan.bounds, &style.fields);
            bind_graph(&light)
        } else {
            first
        };
        dispatch(enc, &last, &self.paint, n.div_ceil(128));
    }
}
