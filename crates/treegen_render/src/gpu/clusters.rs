//! Fine detail can intersect only a tiny sliver of a driving camera.
//! Compact indices for up to two such instances per prototype. The whole
//! mesh path remains available to every other instance, including overflow.
use super::*;

pub(super) const SLOTS: u64 = 2;
const HEADER: u64 = SLOTS * DRAW_BYTES;

pub(super) struct ClusterPrograms {
    bounds: ComputePipeline,
    filter: ComputePipeline,
}

impl ClusterPrograms {
    pub(super) fn new(d: &Device, view: &BindGroupLayout) -> Self {
        let storage = |read_only| BindingType::Buffer {
            ty: BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let uniform = BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let input = layout(
            d,
            &[
                storage(true),
                storage(true),
                storage(true),
                storage(false),
                uniform,
            ],
            ShaderStages::COMPUTE,
        );
        let pl = d.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Cluster frustum"),
            bind_group_layouts: &[&input, view],
            push_constant_ranges: &[],
        });
        Self {
            bounds: compute(
                d,
                "Bound fine triangles",
                include_str!("cluster_bounds.wgsl"),
                None,
            ),
            filter: compute(
                d,
                "Clip fine clusters",
                concat!(
                    include_str!("frame.wgsl"),
                    "\n",
                    include_str!("cluster_cull.wgsl")
                ),
                Some(&pl),
            ),
        }
    }
}

pub(super) struct Clusters {
    bounds: Buffer,
    pub(super) output: Buffer,
    params: Buffer,
    group: BindGroup,
    workgroups: u32,
}
impl Clusters {
    pub(super) fn new(
        d: &Device,
        enc: &mut CommandEncoder,
        programs: &ClusterPrograms,
        level: &Level,
        visible: &Buffer,
        height: f32,
    ) -> Self {
        let blocks = level.count.div_ceil(192);
        let workgroups = blocks.div_ceil(64);
        let bounds = buffer(
            d,
            "Fine cluster boxes",
            BufferUsages::STORAGE,
            u64::from(blocks) * 32,
        );
        let input = bind(
            d,
            &programs.bounds.get_bind_group_layout(0),
            &[
                level.vertex.as_entire_binding(),
                level.index.as_entire_binding(),
                bounds.as_entire_binding(),
            ],
        );
        {
            let mut pass = enc.begin_compute_pass(&ComputePassDescriptor {
                label: Some("Bound fine triangles"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&programs.bounds);
            pass.set_bind_group(0, &input, &[]);
            pass.dispatch_workgroups(workgroups, 1, 1);
        }
        let output = buffer(
            d,
            "Compact fine indices",
            BufferUsages::STORAGE
                | BufferUsages::INDIRECT
                | BufferUsages::COPY_DST
                | BufferUsages::COPY_SRC
                | BufferUsages::INDEX,
            HEADER + SLOTS * u64::from(level.count) * 4,
        );
        let params = upload(
            d,
            "Cluster wind scale",
            BufferUsages::UNIFORM,
            &[height, 0., 0., 0.],
        );
        let group = Self::bind(d, programs, level, visible, &bounds, &output, &params);
        Self {
            bounds,
            output,
            params,
            group,
            workgroups,
        }
    }
    fn bind(
        d: &Device,
        programs: &ClusterPrograms,
        level: &Level,
        visible: &Buffer,
        bounds: &Buffer,
        output: &Buffer,
        params: &Buffer,
    ) -> BindGroup {
        bind(
            d,
            &programs.filter.get_bind_group_layout(0),
            &[
                level.index.as_entire_binding(),
                bounds.as_entire_binding(),
                visible.as_entire_binding(),
                output.as_entire_binding(),
                params.as_entire_binding(),
            ],
        )
    }
    pub(super) fn rebind(
        &mut self,
        d: &Device,
        programs: &ClusterPrograms,
        level: &Level,
        visible: &Buffer,
    ) {
        self.group = Self::bind(
            d,
            programs,
            level,
            visible,
            &self.bounds,
            &self.output,
            &self.params,
        );
    }
    pub(super) fn reset(&self, enc: &mut CommandEncoder) {
        enc.clear_buffer(&self.output, 0, Some(HEADER));
    }
    pub(super) fn compact(
        &self,
        pass: &mut ComputePass<'_>,
        programs: &ClusterPrograms,
        view: &BindGroup,
    ) {
        pass.set_pipeline(&programs.filter);
        pass.set_bind_group(0, &self.group, &[]);
        pass.set_bind_group(1, view, &[]);
        pass.dispatch_workgroups(self.workgroups, SLOTS as u32, 1);
    }
    pub(super) fn draw(&self, pass: &mut RenderPass<'_>, level: &Level, visible: &Buffer) {
        let bytes = u64::from(level.count) * 4;
        for i in 0..SLOTS {
            let offset = visible.size() - (SLOTS - i) * INSTANCE_BYTES;
            pass.set_vertex_buffer(1, visible.slice(offset..offset + INSTANCE_BYTES));
            pass.set_index_buffer(
                self.output
                    .slice(HEADER + i * bytes..HEADER + (i + 1) * bytes),
                IndexFormat::Uint32,
            );
            pass.draw_indexed_indirect(&self.output, i * DRAW_BYTES);
        }
    }
}
