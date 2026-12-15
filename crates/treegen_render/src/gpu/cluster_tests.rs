//! Exercise GPU culling and Fine draw buffers without a window.
use super::super::Placement;
use super::*;
use bevy::tasks::block_on;
use std::f32::consts::FRAC_PI_2;

fn submit<'a>(
    device: &Device,
    queue: &Queue,
    encoder: CommandEncoder,
    staging: &'a Buffer,
) -> BufferView<'a> {
    queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    staging
        .slice(..)
        .map_async(MapMode::Read, move |r| tx.send(r).unwrap());
    device.poll(PollType::Wait).unwrap();
    rx.recv().unwrap().unwrap();
    staging.slice(..).get_mapped_range()
}

fn native_device() -> (Device, Queue) {
    let instance = Instance::new(&InstanceDescriptor::from_env_or_default());
    let adapter = block_on(instance.request_adapter(&RequestAdapterOptions::default())).unwrap();
    block_on(adapter.request_device(&DeviceDescriptor::default())).unwrap()
}

#[test]
#[ignore = "requires a native wgpu compute adapter (hardware or lavapipe)"]
fn fine_cluster_indirect_draws() {
    let (device, queue) = native_device();
    let view_layout = layout(
        &device,
        &[BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        }],
        ShaderStages::COMPUTE,
    );
    let programs = ClusterPrograms::new(&device, &view_layout);

    // The horizontal frustum at z = -8 spans [-8, 8]. Five complete clusters
    // are followed by a three-triangle tail. Reverse the storage order so the
    // bounds pass must follow the indices, not consecutive vertex addresses.
    const X: [f32; 6] = [0., 12., -12., 5., 8.06, 2.];
    const TRIANGLES: usize = 5 * 64 + 3;
    let mut vertices = Vec::new();
    for tri in 0..TRIANGLES {
        let x = X[tri / 64];
        for (dx, dy) in [(-0.005, 0.), (0.005, 0.), (0., 0.005)] {
            vertices.push([x + dx, 4. + dy, 0., 0., 0., 0.]);
        }
    }
    let indices: Vec<u32> = (0..vertices.len() as u32).rev().collect();
    vertices.reverse();
    let level = Level {
        vertex: upload(&device, "Vertices", BufferUsages::STORAGE, &vertices),
        index: upload(&device, "Indices", BufferUsages::STORAGE, &indices),
        material: bind(&device, &layout(&device, &[], ShaderStages::FRAGMENT), &[]),
        count: indices.len() as u32,
    };
    let writable = BufferUsages::COPY_DST;
    let visible = buffer(
        &device,
        "Fine candidates",
        BufferUsages::STORAGE | writable,
        64,
    );
    let uniform = buffer(
        &device,
        "View",
        BufferUsages::UNIFORM | writable,
        FRAME_BYTES,
    );
    let view = bind(&device, &view_layout, &[uniform.as_entire_binding()]);
    let mut encoder = device.create_command_encoder(&Default::default());
    let clusters = Clusters::new(&device, &mut encoder, &programs, &level, &visible, 4.);
    queue.submit([encoder.finish()]);

    let check = |case: &str, trees: [Placement; 2], wind: f32, expected: [&[usize]; 2]| {
        let mut frame = [0f32; FRAME_BYTES as usize / 4];
        let clip = Mat4::perspective_infinite_reverse_rh(FRAC_PI_2, 1., 0.1);
        frame[..16].copy_from_slice(&clip.to_cols_array());
        frame[39] = wind;
        queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&frame));
        queue.write_buffer(&visible, 0, bytemuck::cast_slice(&trees));
        let mut encoder = device.create_command_encoder(&Default::default());
        clusters.reset(&mut encoder);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            clusters.compact(&mut pass, &programs, &view);
        }
        let size = clusters.output.size();
        let staging = buffer(
            &device,
            "Fine draw readback",
            BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            size,
        );
        encoder.copy_buffer_to_buffer(&clusters.output, 0, &staging, 0, size);
        let bytes = submit(&device, &queue, encoder, &staging);
        let words: &[u32] = bytemuck::cast_slice(&bytes);
        for (slot, groups) in expected.into_iter().enumerate() {
            let mut wanted = Vec::new();
            for &id in groups {
                let start = id * 64 * 3;
                wanted.extend_from_slice(&indices[start..(start + 64 * 3).min(indices.len())]);
            }
            let count = wanted.len() as u32;
            assert_eq!(
                &words[5 * slot..5 * slot + 5],
                &[count, u32::from(count != 0), 0, 0, 0],
                "{case}, slot {slot} indirect command"
            );
            // Atomic appends can reorder clusters, but triangle membership
            // and each triangle's winding and original indices must survive.
            let offset = 10 + slot * indices.len();
            let mut actual = words[offset..offset + wanted.len()].to_vec();
            bytemuck::cast_slice_mut::<u32, [u32; 3]>(&mut actual).sort_unstable();
            bytemuck::cast_slice_mut::<u32, [u32; 3]>(&mut wanted).sort_unstable();
            assert_eq!(actual, wanted, "{case}, slot {slot} index stream");
        }
    };

    let at = |x, z, yaw, scale| Placement::new(Vec3::new(x, 0., z), yaw, scale);
    let front = at(0., -8., 0., 1.);
    let empty: Placement = bytemuck::Zeroable::zeroed();
    let all: &[usize] = &[0, 1, 2, 3, 4, 5];
    check("all indices", [at(0., -16., 0., 1.); 2], 0., [all; 2]);
    check(
        "clipped",
        [front, at(-12., -8., 0., 1.)],
        0.,
        [&[0, 3, 5], &[1, 3, 4]],
    );
    check(
        "scaled and rotated",
        [at(0., -8., 0., 2.), at(0., -8., FRAC_PI_2, 1.)],
        0.,
        [&[0, 5], &[0, 1, 3, 4, 5]],
    );
    // At height 4, wind can bend cluster 4 across the right clipping plane.
    // The previously occupied second slot must now emit an empty command.
    check("wind", [front, empty], 1., [&[0, 3, 4, 5], &[]]);
    check("behind camera", [at(0., 8., 0., 1.), empty], 0., [&[], &[]]);
    check_reservations(&device, &queue, &uniform);
}

fn cull_instances(
    d: &Device,
    queue: &Queue,
    uniform: &Buffer,
    poses: &[Placement],
    bounds: [u32; 8],
) -> (Vec<Placement>, Vec<[u32; 5]>) {
    let trees = upload(d, "Trees", BufferUsages::STORAGE, poses);
    let meta = upload(d, "Bounds", BufferUsages::UNIFORM, &bounds);
    let usage = BufferUsages::STORAGE | BufferUsages::COPY_SRC;
    let split = BUCKETS * trees.size();
    let visible = buffer(
        d,
        "Visibility",
        usage,
        split + f32::from_bits(bounds[0]) as u64 * INSTANCE_BYTES,
    );
    let args = buffer(d, "Commands", usage, COMMAND_BYTES);
    let cull = compute(d, "Instance routing", CULL, None);
    let group = bind(
        d,
        &cull.get_bind_group_layout(0),
        &[&trees, &visible, &args, &meta].map(|b| b.as_entire_binding()),
    );
    let view = bind(
        d,
        &cull.get_bind_group_layout(1),
        &[uniform.as_entire_binding()],
    );
    let mut encoder = d.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&cull);
        pass.set_bind_group(0, &group, &[]);
        pass.set_bind_group(1, &view, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    let staging = buffer(
        d,
        "Reservation readback",
        BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        visible.size() + args.size(),
    );
    encoder.copy_buffer_to_buffer(&visible, 0, &staging, 0, visible.size());
    encoder.copy_buffer_to_buffer(&args, 0, &staging, visible.size(), args.size());
    let bytes = submit(d, queue, encoder, &staging);
    let (stream, commands) = bytes.split_at(visible.size() as usize);
    (
        bytemuck::cast_slice(stream).to_vec(),
        bytemuck::cast_slice(commands).to_vec(),
    )
}

fn check_reservations(d: &Device, queue: &Queue, uniform: &Buffer) {
    // The central tree stays in Fine. Three clipped trees compete for two
    // slots, so one must fall back to the regular instanced draw.
    let poses = [0., 8.1, -8.3, 8.5].map(|x| Placement::new(Vec3::new(x, 0., -8.), 0., 1.));
    let bounds = [2f32.to_bits(), 0, 0, 1f32.to_bits(), 4, 1, 0, 0];
    let (instances, draws) = cull_instances(d, queue, uniform, &poses, bounds);
    assert_eq!(draws[0][1], 2);
    assert_eq!(draws[5][1], 3);
    let regular = &instances[..2];
    let reserved = &instances[BUCKETS as usize * poses.len()..];
    assert!(regular.iter().any(|p| p.pose == poses[0].pose));
    for tree in poses {
        let count = regular
            .iter()
            .chain(reserved)
            .filter(|p| p.pose == tree.pose)
            .count();
        assert_eq!(count, 1, "missing or duplicated Fine tree {tree:?}");
    }
}

#[test]
#[ignore = "requires a native wgpu compute adapter (hardware or lavapipe)"]
fn offscreen_road_shadow_casters() {
    let (device, queue) = native_device();
    // At z = -8 the view spans x = [-8, 8]. The sun projects the two
    // 8 m crowns to x = 3.5 and -19.5 on the road. The third tree is
    // outside the light volume, even when refreshing the Racing cache.
    let poses = [11.5, -11.5, 100.].map(|x| Placement::new(Vec3::new(x, 0., -8.), 0., 1.));
    let bounds = [
        0,
        4f32.to_bits(),
        8f32.to_bits(),
        5f32.to_bits(),
        3,
        1,
        0.25f32.to_bits(),
        4f32.to_bits(),
    ];
    let sun = Vec3::new(1., 1., 0.).normalize();
    let clip = Mat4::perspective_infinite_reverse_rh(FRAC_PI_2, 1., 0.1)
        * Mat4::from_translation(-Vec3::Y);
    let light = Mat4::orthographic_rh(-20., 20., -20., 20., 64., 0.01)
        * Mat4::look_at_rh(sun * 32., Vec3::ZERO, Vec3::Y);
    let mut frame = [0f32; FRAME_BYTES as usize / 4];
    frame[..16].copy_from_slice(&clip.to_cols_array());
    frame[16..32].copy_from_slice(&light.to_cols_array());
    frame[33] = 1.;
    frame[36..39].copy_from_slice(&sun.to_array());
    frame[43] = 8.; // The road centreline crosses (0, 0, -8).
    for (racing, action, shift, expected) in [
        (0., 0., 0., &poses[..1]),
        (1., 0., 0., &poses[..2]),
        (1., 1., 0., &poses[..0]),
        (1., 2., 0., &poses[..1]),
        (1., 3., 0., &poses[1..2]),
        (1., 4., 0., &poses[..0]),
        (1., 5., 0., &poses[..0]),
        // Preloading a distant map should test against its new centre.
        (1., 2., 40., &poses[..0]),
    ] {
        let n = expected.len();
        frame[44] = racing;
        frame[45] = action;
        frame[46] = shift;
        let view = upload(&device, "Road camera", BufferUsages::UNIFORM, &frame);
        let (stream, draws) = cull_instances(&device, &queue, &view, &poses, bounds);
        assert!(
            draws[..4].iter().all(|d| d[1] == 0),
            "all casters are off camera"
        );
        assert_eq!(
            draws[4][1] as usize, n,
            "racing={racing} action={action} shift={shift}"
        );
        let shadows = &stream[4 * poses.len()..][..n];
        for tree in expected {
            assert!(
                shadows.iter().any(|s| s.pose == tree.pose),
                "missing caster {tree:?}"
            );
        }
    }
}

#[test]
#[ignore = "requires a native wgpu compute adapter (hardware or lavapipe)"]
fn card_bands_cover_sparse_atlas() {
    let (device, queue) = native_device();
    let pipeline = compute(
        &device,
        "Impostor bounds",
        include_str!("card_bounds.wgsl"),
        None,
    );
    // Distinct tile rows and columns, both sides of a band boundary, two
    // isolated pixels in a single band, and the very last texel of the atlas.
    let hits = [
        (0, 2, 0),
        (3, 318, 19),
        (4, 0, 20),
        (9, 47, 127),
        (9, 201, 134),
        (14, 156, 199),
        (14, 211, 200),
        (15, 319, 319),
    ];
    let tile = TILE as usize;
    let mut pixels = vec![[255u8, 255, 255, 0]; 16 * tile * tile];
    for (view, x, y) in hits {
        let row = view / 4 * tile + y;
        pixels[row * 4 * tile + view % 4 * tile + x][3] = 255;
    }
    let desc = |side, format, usage| TextureDescriptor {
        label: None,
        size: Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    };
    let atlas = device.create_texture_with_data(
        &queue,
        &desc(
            4 * TILE,
            TextureFormat::Rgba8UnormSrgb,
            TextureUsages::TEXTURE_BINDING,
        ),
        util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(&pixels),
    );
    let bounds = device.create_texture(&desc(
        16,
        TextureFormat::Rgba8Unorm,
        TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC,
    ));
    let group = bind(
        &device,
        &pipeline.get_bind_group_layout(0),
        &[
            BindingResource::TextureView(&atlas.create_view(&Default::default())),
            BindingResource::TextureView(&bounds.create_view(&Default::default())),
        ],
    );
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(16, 16, 1);
    }
    let stride = COPY_BYTES_PER_ROW_ALIGNMENT;
    let staging = buffer(
        &device,
        "Impostor bounds readback",
        BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        16 * u64::from(stride),
    );
    encoder.copy_texture_to_buffer(
        bounds.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &staging,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: None,
            },
        },
        bounds.size(),
    );
    let bytes = submit(&device, &queue, encoder, &staging);
    let span = |view: usize, band: usize| {
        let i = band * stride as usize + view * 4;
        [bytes[i], bytes[i + 1]]
    };
    for (view, x, y) in hits {
        let [lo, hi] = span(view, y * 16 / tile);
        // Retain the four-pixel filter margin even after byte quantization.
        assert!(
            usize::from(lo) * tile <= x.saturating_sub(4) * 255
                && usize::from(hi) * tile >= (x + 5).min(tile) * 255,
            "view {view} lost texel ({x},{y}) with bounds [{lo},{hi}]"
        );
    }
    assert_eq!(span(14, 9), span(14, 10), "bands share the filtered seam");
    assert!(
        span(0, 0)[1] < 32 && span(3, 0)[0] > 223,
        "edge bands should stay narrow"
    );
    for band in 0..16 {
        assert_eq!(
            span(1, band),
            [0, 0],
            "an empty view picked up its neighbour"
        );
    }
    assert_eq!(span(9, 0), [0, 0], "an empty band must emit no area");
}
