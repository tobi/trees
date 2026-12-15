//! Model-space canopy lighting. The GPU computes tight leaf bounds and
//! rasterizes the expanded geometry into a grid shared by successive fields.
//! No intermediate result or dispatch size needs to be read back.
use bevy::math::Vec3;
use wgpu::{util::DeviceExt, *};

const LANES: u32 = 128;
const HEADER: u64 = 64;
const VOXEL: u64 = 12;
type Field = (bool, [f32; 3], f32, f32, f32);

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    wood: u32,
    vertices: u32,
    stride: u32,
    channel: u32,
    direction: [f32; 3],
    radius: f32,
    strength: f32,
    grouping: f32,
    sky: u32,
    weight: f32,
    dx: i32,
    dz: i32,
    distance: f32,
    _pad: u32,
}

pub(super) struct Fields {
    layout: BindGroupLayout,
    bounds: ComputePipeline,
    setup: ComputePipeline,
    clear: ComputePipeline,
    scatter: ComputePipeline,
    blur: [ComputePipeline; 3],
    measure: ComputePipeline,
    sky: ComputePipeline,
    sun: ComputePipeline,
    sample: ComputePipeline,
    group: ComputePipeline,
}

impl Fields {
    pub(super) fn new(d: &Device) -> Self {
        let module = d.create_shader_module(include_wgsl!("fields.wgsl"));
        let entry = |binding, ty| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::COMPUTE,
            count: None,
            ty: BindingType::Buffer {
                ty,
                has_dynamic_offset: binding == 3,
                min_binding_size: None,
            },
        };
        let layout = d.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Canopy light buffers"),
            entries: &[
                entry(0, BufferBindingType::Storage { read_only: true }),
                entry(1, BufferBindingType::Storage { read_only: false }),
                entry(2, BufferBindingType::Storage { read_only: false }),
                entry(3, BufferBindingType::Uniform),
            ],
        });
        let shared = d.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Canopy light layout"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = |name| {
            d.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&shared),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Self {
            layout,
            bounds: pipeline("leaf_bounds"),
            setup: pipeline("setup"),
            clear: pipeline("clear_grid"),
            scatter: pipeline("scatter"),
            blur: ["blur_x", "blur_z", "blur_y"].map(pipeline),
            measure: pipeline("measure"),
            sky: pipeline("sky"),
            sun: pipeline("sun"),
            sample: pipeline("sample_field"),
            group: pipeline("group_blades"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn bake(
        &self,
        d: &Device,
        enc: &mut CommandEncoder,
        mesh: &Buffer,
        wood: u32,
        vertices: u32,
        stride: u32,
        _bounds: [Vec3; 2],
        fields: &[Field],
    ) -> Buffer {
        let buffer = |label, size| {
            d.create_buffer(&BufferDescriptor {
                label: Some(label),
                size,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        };
        let count = vertices.saturating_sub(wood);
        if fields.is_empty() || count == 0 {
            return buffer("Empty light field", 16);
        }
        let values = buffer("Canopy light values", u64::from(vertices) * 16);
        let mut rays = Vec::new();
        let mut total = 0.;
        for dz in -2i32..=2 {
            for dx in -2i32..=2 {
                if dx.abs() + dz.abs() <= 2 {
                    let dist = ((1 + dx * dx + dz * dz) as f32).sqrt();
                    rays.push((dx, dz, dist));
                    total += 1. / dist;
                }
            }
        }
        let bytes = size_of::<Params>() as u32;
        let align = d.limits().min_uniform_buffer_offset_alignment;
        let step = bytes.next_multiple_of(align) as usize;
        let fields = &fields[..fields.len().min(4)];
        let mut uniforms = Vec::new();
        let mut sides = Vec::new();
        for (channel, &(sky, direction, radius, strength, grouping)) in fields.iter().enumerate() {
            let radius = if radius.is_finite() {
                radius.clamp(0.018, 0.16)
            } else {
                0.16
            };
            // Extent along every axis is at most span. Budget one spare cell
            // for rounding in the shader. At the smallest radius this caps the
            // reusable grid at 113^3 cells (16.6 MiB).
            sides.push((1. / (radius * 0.55)).ceil() as u32 + 11);
            for &(dx, dz, distance) in &rays {
                let params = Params {
                    wood,
                    vertices,
                    stride,
                    channel: channel as u32,
                    direction,
                    radius,
                    strength,
                    grouping: grouping.clamp(0., 1.),
                    sky: sky as u32,
                    weight: 1. / distance / total,
                    dx,
                    dz,
                    distance,
                    _pad: 0,
                };
                let next = uniforms.len() + step;
                uniforms.extend_from_slice(bytemuck::bytes_of(&params));
                uniforms.resize(next, 0);
                if !sky {
                    break;
                }
            }
        }
        let side = *sides.iter().max().unwrap();
        let grid = buffer("Canopy voxel grid", HEADER + VOXEL * u64::from(side).pow(3));
        let parameters = d.create_buffer_init(&util::BufferInitDescriptor {
            label: Some("Canopy light settings"),
            contents: &uniforms,
            usage: BufferUsages::UNIFORM,
        });
        let bind = d.create_bind_group(&BindGroupDescriptor {
            label: Some("Canopy light"),
            layout: &self.layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: mesh.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: grid.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: values.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::Buffer(BufferBinding {
                        buffer: &parameters,
                        offset: 0,
                        size: BufferSize::new(u64::from(bytes)),
                    }),
                },
            ],
        });
        let mut pass = enc.begin_compute_pass(&ComputePassDescriptor {
            label: Some("Canopy node fields"),
            timestamp_writes: None,
        });
        let mut run = |pipeline: &ComputePipeline, lanes: u32, offset: u32| {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[offset]);
            pass.dispatch_workgroups(lanes.div_ceil(LANES), 1, 1);
        };
        run(&self.bounds, count, 0);
        let mut offset = 0;
        for (&(is_sky, _, _, _, grouping), side) in fields.iter().zip(sides) {
            let cells = side.pow(3);
            run(&self.setup, 1, offset);
            run(&self.clear, cells, offset);
            run(&self.scatter, count, offset);
            for blur in &self.blur {
                run(blur, cells, offset);
            }
            run(&self.measure, cells, offset);
            if is_sky {
                for ray in 0..rays.len() {
                    // All rays start on the top face or within two cells
                    // of an incident side face, including the diagonal case.
                    run(&self.sky, 3 * side * side, offset + (ray * step) as u32);
                }
            } else {
                run(&self.sun, cells, offset);
            }
            run(&self.sample, count, offset);
            if grouping > 0. && stride != 0 {
                run(&self.group, count / stride, offset);
            }
            offset += (step * if is_sky { rays.len() } else { 1 }) as u32;
        }
        values
    }
}
