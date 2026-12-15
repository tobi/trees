//! Native verification of mesh expansion and culling, independent of a window.
//! Run with cargo test -p treegen_render --lib gpu::validation -- --ignored --nocapture
use super::Placement;
use bevy::{
    math::{Mat4, Vec3},
    tasks::block_on,
};
use serde_json::Value;
use treegen_core::{generate, plan, preset_by_name};
use wgpu::{util::DeviceExt, *};

fn compute(source: &'static str) -> (Device, Queue, ComputePipeline) {
    let instance = Instance::new(&InstanceDescriptor::from_env_or_default());
    let adapter = block_on(instance.request_adapter(&RequestAdapterOptions::default())).unwrap();
    eprintln!("Adapter {:?}", adapter.get_info());
    let (device, queue) = block_on(adapter.request_device(&DeviceDescriptor::default())).unwrap();
    let module = device.create_shader_module(ShaderModuleDescriptor {
        label: None,
        source: ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
        label: Some("TreeGen compute validation"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    (device, queue, pipeline)
}

#[test]
#[ignore = "requires a native wgpu compute adapter (hardware or lavapipe)"]
fn compute_matches_cpu() {
    let (device, queue, expand) = compute(include_str!("expand.wgsl"));
    for species in [
        "English Oak",
        "Red Maple",
        "Blue Blossom",
        "Blue Fescue",
        "Pampas Grass",
    ] {
        let recipe = &preset_by_name(species).unwrap().recipe;
        for lod in 0..=2 {
            eprintln!("Checking {species} LOD {lod}");
            check_geometry(&device, &queue, &expand, recipe, lod);
        }
    }
    for species in ["English Oak", "Blue Blossom", "Pampas Grass"] {
        let mut p = preset_by_name(species).unwrap().recipe.clone();
        p["age"] = 24.into();
        for habit in ["snow", "moss", "uprooted"] {
            eprintln!("Checking {species} {habit}");
            p["habit"] = habit.into();
            check_geometry(&device, &queue, &expand, &p, 1);
        }
    }
}

fn buffer(device: &Device, size: u64, usage: BufferUsages) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: None,
        size,
        usage,
        mapped_at_creation: false,
    })
}

// One blocking readback per check. The staging buffer is discarded after inspection.
fn submit<'a>(
    device: &Device,
    queue: &Queue,
    encoder: CommandEncoder,
    staging: &'a Buffer,
) -> BufferView<'a> {
    queue.submit([encoder.finish()]);
    let slice = staging.slice(..);
    let (send, recv) = std::sync::mpsc::channel();
    slice.map_async(MapMode::Read, move |r| send.send(r).unwrap());
    device.poll(PollType::Wait).unwrap();
    recv.recv().unwrap().unwrap();
    slice.get_mapped_range()
}

fn check_geometry(
    device: &Device,
    queue: &Queue,
    pipeline: &ComputePipeline,
    recipe: &Value,
    lod: u8,
) {
    let plan = plan::build(recipe, lod).unwrap();
    let model = generate(recipe, lod);
    let wood = &model.wood;
    let leaves = &model.foliage;
    assert_eq!(plan.wood_vertices as usize, wood.positions.len());
    assert_eq!(
        plan.vertices as usize,
        wood.positions.len() + leaves.positions.len()
    );
    assert_eq!(plan.wood_indices as usize, wood.indices.len());
    assert_eq!(plan.leaf_indices as usize, leaves.indices.len());
    let [lo, hi] = plan.bounds;
    assert!(lo.is_finite() && hi.is_finite() && lo.cmple(hi).all());

    let data = device.create_buffer_init(&util::BufferInitDescriptor {
        label: Some("Expansion records"),
        contents: bytemuck::cast_slice(&plan.data),
        usage: BufferUsages::STORAGE,
    });
    let storage = BufferUsages::STORAGE | BufferUsages::COPY_SRC;
    let verts = buffer(
        device,
        u64::from(plan.vertices) * super::VERTEX_BYTES as u64,
        storage,
    );
    let indices = buffer(
        device,
        u64::from(plan.wood_indices + plan.leaf_indices) * 4,
        storage,
    );
    let group = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[(0, &data), (1, &verts), (2, &indices)].map(|(binding, buf)| BindGroupEntry {
            binding,
            resource: buf.as_entire_binding(),
        }),
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(plan.workgroups, 1, 1);
    }
    let staging = buffer(
        device,
        verts.size() + indices.size(),
        BufferUsages::COPY_DST | BufferUsages::MAP_READ,
    );
    encoder.copy_buffer_to_buffer(&verts, 0, &staging, 0, verts.size());
    encoder.copy_buffer_to_buffer(&indices, 0, &staging, verts.size(), indices.size());
    let bytes = submit(device, queue, encoder, &staging);
    let (v, i) = bytes.split_at(verts.size() as usize);
    // WGSL packs xyz, colour, normal, UV into 24 bytes.
    let vertices: &[[u32; 6]] = bytemuck::cast_slice(v);
    let positions = wood.positions.iter().chain(&leaves.positions);
    for (index, (packed, &expected)) in vertices.iter().zip(positions).enumerate() {
        let p = Vec3::new(
            f32::from_bits(packed[0]),
            f32::from_bits(packed[1]),
            f32::from_bits(packed[2]),
        );
        assert!(
            p.is_finite() && p.cmpge(lo).all() && p.cmple(hi).all(),
            "vertex {index} out of bounds: {p:?}"
        );
        // Parallel arithmetic and fused multiply-add may round differently.
        assert!(
            p.abs_diff_eq(Vec3::from_array(expected), 1e-4),
            "vertex {index}: {p:?} vs {expected:?}"
        );
        assert_eq!(packed[3] >> 24, 255, "unwritten vertex {index}");
        let (part, local) = if index < wood.positions.len() {
            (wood, index)
        } else {
            (leaves, index - wood.positions.len())
        };
        // Allow one quantization step for rounding and small differences in
        // shader trigonometry when evaluating moss and snow coverage.
        for channel in 0..3 {
            let color = packed[3].to_le_bytes()[channel] as f32 / 255.;
            let normal = packed[4].to_le_bytes()[channel] as i8 as f32 / 127.;
            assert!(
                (color - part.colors[local][channel]).abs() < 1.1 / 255.,
                "vertex {index} colour {channel}"
            );
            assert!(
                (normal - part.normals[local][channel]).abs() < 1.1 / 127.,
                "vertex {index} normal {channel}"
            );
        }
    }
    let actual: &[u32] = bytemuck::cast_slice(i);
    let expected = wood
        .indices
        .iter()
        .copied()
        .chain(leaves.indices.iter().map(|&k| plan.wood_vertices + k));
    for (at, (&gpu, cpu)) in actual.iter().zip(expected).enumerate() {
        assert!(gpu < plan.vertices);
        assert_eq!(gpu, cpu, "index {at}");
    }
}

#[test]
#[ignore = "requires a native wgpu compute adapter (hardware or lavapipe)"]
fn compute_cull_lod_and_shadow_streams() {
    let (device, queue, pipeline) = compute(concat!(
        include_str!("frame.wgsl"),
        "\n",
        include_str!("cull.wgsl")
    ));
    // A translated reverse-Z perspective camera and a shorter orthographic
    // shadow volume. Distances below are relative to the camera's -Z axis.
    let eye = Vec3::new(512., 0., 0.);
    let view = Mat4::from_translation(-eye);
    let clip = Mat4::perspective_infinite_reverse_rh(std::f32::consts::FRAC_PI_2, 1., 0.1) * view;
    let light = Mat4::orthographic_rh(-32., 32., -32., 32., 64., 0.01) * view;
    let mut frame = [[0f32; 4]; 12];
    frame[..4].copy_from_slice(&clip.to_cols_array_2d());
    frame[4..8].copy_from_slice(&light.to_cols_array_2d());
    frame[8] = eye.extend(0.).to_array();

    // Span two 64-lane workgroups with a partially filled final group.
    // Unused placements are behind both cameras.
    const N: usize = 67;
    let mut trees = [Placement::new(eye + Vec3::Z * 10., 0., 1.); N];
    for (i, d) in [10., 19.25, 30., 47., 70., 98., 130., 205., 220., 250.]
        .into_iter()
        .enumerate()
    {
        trees[i] = Placement::new(eye - Vec3::Z * d, 0.31 * i as f32, 1.);
    }
    // 10 is a caster outside the view. 11 and 12 differ only in scale,
    // so only the larger sphere crosses the camera's right clipping plane.
    // 13 is above the view after applying the bounds' vertical offset.
    trees[10] = Placement::new(eye + Vec3::new(24., 0., -10.), 0.2, 1.);
    trees[11] = Placement::new(eye + Vec3::new(12., 0., -10.), 0.3, 1.);
    trees[12] = Placement::new(eye + Vec3::new(12., 0., -10.), 0.3, 2.);
    trees[13] = Placement::new(eye + Vec3::new(0., 11., -10.), 0.4, 1.);
    // A racing camera sees a fine tree and a second one crossing the
    // 7–10 m dither band. The standard camera sees both at full detail.
    trees[14] = Placement::new(eye - Vec3::Z * 5., 0.5, 1.);
    trees[15] = Placement::new(eye - Vec3::Z * 7.75, 0.6, 1.);
    trees[66] = Placement::new(eye - Vec3::Z * 15., -0.5, 1.);

    let upload = |contents: &[u8], usage| {
        device.create_buffer_init(&util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let placements = upload(bytemuck::cast_slice(&trees), BufferUsages::STORAGE);
    let uniform = upload(
        bytemuck::cast_slice(&frame),
        BufferUsages::UNIFORM | BufferUsages::COPY_DST,
    );
    let view_group = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(1),
        entries: &[BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }],
    });

    // IDs and signed screen-door coverage per destination. The outgoing
    // and incoming slots share complementary masks at 25%, 50% and 75%.
    let casters = [
        (0, 1.),
        (1, 1.),
        (2, 1.),
        (3, 1.),
        (10, 1.),
        (11, 1.),
        (12, 1.),
        (13, 1.),
        (14, 1.),
        (15, 1.),
        (66, 1.),
    ];
    let adaptive: [&[(usize, f32)]; 5] = [
        &[
            (0, 1.),
            (1, 0.84375),
            (12, 1.),
            (14, 1.),
            (15, 1.),
            (66, 1.),
        ],
        &[(1, -0.84375), (2, 1.), (3, 0.5)],
        &[(3, -0.5), (4, 1.), (5, 0.15625)],
        &[(5, -0.15625), (6, 1.), (7, 0.5)],
        &casters,
    ];
    // Fixed meshes have no 220 m cutoff or LOD transitions.
    let fixed_ids = (0..10)
        .chain([12, 14, 15, 66])
        .map(|id| (id, 1.))
        .collect::<Vec<_>>();
    let fixed: [&[(usize, f32)]; 5] = [&fixed_ids, &[], &[], &[], &casters];
    // The racing bands are 7–10, 12–16 and 23–31 m. Placement 12 is
    // sqrt(12² + 10²) metres away. Its scale affects culling, not distance.
    let t = (244_f32.sqrt() - 12.) / 4.;
    let fade12 = 1. - t * t * (3. - 2. * t);
    let racing: [&[(usize, f32)]; 5] = [
        &[(14, 1.), (15, 0.84375)],
        &[(0, 1.), (12, fade12), (15, -0.84375), (66, 0.15625)],
        &[(1, 1.), (2, 0.04296875), (12, -fade12), (66, -0.15625)],
        &[
            (2, -0.04296875),
            (3, 1.),
            (4, 1.),
            (5, 1.),
            (6, 1.),
            (7, 0.5),
        ],
        &casters,
    ];
    let mut reused = racing;
    reused[4] = &[];
    let hidden: [&[(usize, f32)]; 5] = [&[]; 5];

    let output = BufferUsages::STORAGE | BufferUsages::COPY_SRC;
    let visible = buffer(&device, (5 * N * size_of::<Placement>()) as u64, output);
    for (case, mode, racing, reuse, ground, buckets) in [
        ("adaptive", 1, 0., 0., 0., adaptive),
        ("fixed", 0, 0., 0., 0., fixed),
        ("racing", 1, 1., 0., 1., racing),
        ("reused shadows", 1, 1., 1., 1., reused),
        ("hidden", 1, 1., 0., -1., hidden),
    ] {
        frame[10][3] = ground;
        frame[11] = [racing, reuse, 0., 0.];
        queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&frame));
        let bounds = [0, 1f32.to_bits(), 0, 1f32.to_bits(), N as u32, mode, 0, 0];
        let bounds = upload(bytemuck::cast_slice(&bounds), BufferUsages::UNIFORM);
        let mut initial = [1800u32, 900, 120, 96, 120, 0, 150, 90, 45].map(|n| [n, 0, 0, 0, 0]);
        for i in 0..3 {
            initial[6 + i][2] = initial[i][0];
        }
        let commands = upload(
            bytemuck::cast_slice(&initial),
            output | BufferUsages::INDIRECT,
        );
        let batch = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                (0, &placements),
                (1, &visible),
                (2, &commands),
                (3, &bounds),
            ]
            .map(|(binding, b)| BindGroupEntry {
                binding,
                resource: b.as_entire_binding(),
            }),
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &batch, &[]);
            pass.set_bind_group(1, &view_group, &[]);
            pass.dispatch_workgroups((N as u32).div_ceil(64), 1, 1);
        }
        let staging = buffer(
            &device,
            visible.size() + commands.size(),
            BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        );
        encoder.copy_buffer_to_buffer(&visible, 0, &staging, 0, visible.size());
        encoder.copy_buffer_to_buffer(&commands, 0, &staging, visible.size(), commands.size());
        let bytes = submit(&device, &queue, encoder, &staging);
        let (stream, args) = bytes.split_at(visible.size() as usize);
        let stream: &[Placement] = bytemuck::cast_slice(stream);
        let args: &[[u32; 5]] = bytemuck::cast_slice(args);
        for (slot, expected) in buckets.into_iter().enumerate() {
            let mut draw = initial[slot];
            draw[1] = expected.len() as u32;
            assert_eq!(args[slot], draw, "indirect draw {case}, slot {slot}");
            if slot < 3 {
                let mut leaves = initial[6 + slot];
                leaves[1] = draw[1];
                assert_eq!(args[6 + slot], leaves, "leaf draw {case}, slot {slot}");
            }
            // Atomic appends have no defined order across threads. Each
            // expected pose is unique, and the indirect count must match.
            let active = &stream[slot * N..slot * N + expected.len()];
            for &(id, fade) in expected {
                let actual = active
                    .iter()
                    .find(|p| p.pose == trees[id].pose)
                    .unwrap_or_else(|| panic!("missing instance {id} in {case}, slot {slot}"));
                assert_eq!(actual.axis[..2], trees[id].axis[..2]);
                let phase = actual.pose[0] * 0.16 + actual.pose[2] * 0.10;
                assert!((actual.axis[3] - phase.sin()).abs() < 2e-5);
                assert!(
                    (actual.axis[2] - fade).abs() < 1e-5,
                    "instance {id} in {case}, slot {slot} got {:?}, expected {fade}",
                    actual.axis
                );
            }
        }
    }
}

#[test]
#[ignore = "requires a native wgpu compute adapter (hardware or lavapipe)"]
fn graph_presets_on_gpu() {
    use super::{
        fields::Fields,
        graph::{Painter, Style},
        renderer::{bind, upload},
    };
    use treegen_core::nodes::PRESETS;
    let (d, q, expand) = compute(include_str!("expand.wgsl"));
    let fields = Fields::new(&d);
    let mut recipe = preset_by_name("English Oak").unwrap().recipe.clone();
    recipe["branches"] = 5.into();
    recipe["forks"] = 3.into();
    let plan = plan::build(&recipe, 2).unwrap();
    let inputs = upload(
        &d,
        "Graph verification inputs",
        BufferUsages::STORAGE,
        &plan.data,
    );
    let size = u64::from(plan.vertices) * super::VERTEX_BYTES as u64;
    let mesh = buffer(&d, size, BufferUsages::STORAGE | BufferUsages::COPY_SRC);
    let indices = buffer(
        &d,
        u64::from(plan.wood_indices + plan.leaf_indices) * 4,
        BufferUsages::STORAGE,
    );
    let expansion = bind(
        &d,
        &expand.get_bind_group_layout(0),
        &[
            inputs.as_entire_binding(),
            mesh.as_entire_binding(),
            indices.as_entire_binding(),
        ],
    );
    for &(name, _) in PRESETS {
        eprintln!("Graph {name}");
        recipe["shader"] = name.into();
        let style = Style::new(&recipe["shader"]).unwrap();
        let painter = Painter::new(&d, &style);
        let mut encoder = d.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&expand);
            pass.set_bind_group(0, &expansion, &[]);
            pass.dispatch_workgroups(plan.workgroups, 1, 1);
        }
        painter.paint(&d, &mut encoder, &fields, &style, &plan, &mesh);
        let stage = buffer(&d, size, BufferUsages::COPY_DST | BufferUsages::MAP_READ);
        encoder.copy_buffer_to_buffer(&mesh, 0, &stage, 0, size);
        let bytes = submit(&d, &q, encoder, &stage);
        let data: &[[u32; 6]] = bytemuck::cast_slice(&bytes);
        let cpu = generate(&recipe, 2);
        let positions = cpu.wood.positions.iter().chain(&cpu.foliage.positions);
        let colors = cpu.wood.colors.iter().chain(&cpu.foliage.colors);
        let mut error = 0.;
        for (i, (words, (&pos, &rgb))) in data.iter().zip(positions.zip(colors)).enumerate() {
            let p = Vec3::new(
                f32::from_bits(words[0]),
                f32::from_bits(words[1]),
                f32::from_bits(words[2]),
            );
            assert!(
                p.is_finite() && p.abs_diff_eq(Vec3::from_array(pos), 0.002),
                "{name} vertex {i} gave {p:?} vs {pos:?}"
            );
            for (&byte, &v) in words[3].to_le_bytes()[..3].iter().zip(&rgb) {
                error += (byte as f64 / 255.0 - f64::from(v.clamp(0., 1.))).abs();
            }
        }
        let mae = error / (3 * data.len()) as f64;
        eprintln!("{name} mean absolute RGB difference {mae:.5}");
        // Packed normals, colours and UVs may cross discrete cel thresholds.
        assert!(mae < 0.055, "{name} mean colour difference {mae}");
    }
}
