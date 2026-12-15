//! Procedural material tiles. The CPU supplies bark parameters or the same
//! short vector paths used by treegen_core. Rasterization, shading, filtered
//! mips and coverage correction are compute passes, with no CPU readback.
use serde_json::Value;
use treegen_core::{
    bark::Bark,
    leaf::{self, Leaf, LeafCanvas, Vec2},
};
use wgpu::{util::DeviceExt, *};

const SIDE: u32 = leaf::SIZE as u32;
const LEVELS: u32 = SIDE.ilog2() + 1;
const BLOCK: u32 = 8;
const ROWS: usize = (SIDE / BLOCK) as usize;
const HEADER: usize = 8;
const BINS: usize = ROWS * ROWS;
const HISTOGRAM_BYTES: u64 = LEVELS as u64 * 256 * 4;
const _: () = assert!(SIDE == 256 && treegen_core::bark::SIZE == leaf::SIZE);

// A horizontal band lists its boundary edges in polygon order. A square
// block lists only nearby veins. The paths are independent of screen size.
struct Paths {
    data: Vec<u32>,
    bands: Vec<Vec<u32>>,
    blocks: Vec<Vec<u32>>,
    path: u32,
    width: f32,
}

impl Paths {
    fn encode(leaf: Leaf) -> Vec<u32> {
        let (width, intensity) = leaf.venation();
        let mut paths = Self {
            data: vec![0; HEADER + 2 * (ROWS + BINS)],
            bands: vec![vec![]; ROWS],
            blocks: vec![vec![]; BINS],
            path: 0,
            width,
        };
        paths.data[0] = 1;
        paths.data[1] = intensity.to_bits();
        leaf.draw(&mut paths);
        let mut data = paths.data;
        for (i, bin) in paths.bands.into_iter().chain(paths.blocks).enumerate() {
            let word = HEADER + i * 2;
            data[word] = data.len() as u32;
            data.extend(bin);
            data[word + 1] = data.len() as u32;
        }
        data
    }
}

impl LeafCanvas for Paths {
    fn fill(&mut self, polygon: &[Vec2]) {
        let Some(&end) = polygon.last() else { return };
        const GRID: u32 = SIDE * 4;
        let mut prev = end * GRID as f32;
        self.path += 1;
        for &point in polygon {
            let next = point * GRID as f32;
            let (a, b) = if prev.y <= next.y {
                (prev, next)
            } else {
                (next, prev)
            };
            prev = next;
            let first = ((a.y - 0.5).ceil() as u32).min(GRID);
            let last = ((b.y - 0.5).ceil() as u32).min(GRID);
            if first == last {
                continue;
            }
            let slope = (b.x - a.x) / (b.y - a.y);
            let edge = [
                self.path,
                a.x.to_bits(),
                a.y.to_bits(),
                slope.to_bits(),
                first | (last << 16),
            ];
            for j in first / (BLOCK * 4)..=(last - 1) / (BLOCK * 4) {
                self.bands[j as usize].extend_from_slice(&edge);
            }
        }
    }

    fn stroke(&mut self, a: Vec2, b: Vec2, r0: f32, r1: f32, strength: f32) {
        let a = a * SIDE as f32;
        let b = b * SIDE as f32;
        let d = b - a;
        let pad = Vec2::splat(r0 * self.width * 2. + 1.5);
        let lo = ((a.min(b) - pad) / BLOCK as f32).max(Vec2::ZERO).as_uvec2();
        let hi = ((a.max(b) + pad) / BLOCK as f32)
            .ceil()
            .min(Vec2::splat(ROWS as f32))
            .as_uvec2();
        let id = self.data.len() as u32;
        self.data.extend(
            [
                a.x,
                a.y,
                d.x,
                d.y,
                1. / d.length_squared().max(0.001),
                r0 * self.width,
                (r1 - r0) * self.width,
                strength,
            ]
            .map(f32::to_bits),
        );
        for y in lo.y..hi.y {
            for x in lo.x..hi.x {
                self.blocks[y as usize * ROWS + x as usize].push(id);
            }
        }
    }
}

fn inputs(p: &Value, leaf: bool) -> Vec<u32> {
    if leaf {
        if let Some(key) = Leaf::from_recipe(p) {
            return Paths::encode(key);
        }
    } else if let Some(key) = Bark::from_recipe(p) {
        let mut words = vec![0; HEADER];
        words[1..6].copy_from_slice(&key.parameters().map(f32::to_bits));
        return words;
    }
    // The geometry-only mode and non-botanical surfaces have no tile.
    vec![2, 0, 0, 0, 0, 0, 0, 0]
}

fn stride(side: u32) -> u32 {
    side.max(COPY_BYTES_PER_ROW_ALIGNMENT / 4)
}

pub(super) struct Maps {
    layout: BindGroupLayout,
    base: ComputePipeline,
    reduce: ComputePipeline,
    thresholds: ComputePipeline,
    correct: ComputePipeline,
    levels: Buffer,
    offsets: [u32; LEVELS as usize],
    alignment: u32,
    bytes: u64,
}

impl Maps {
    pub(super) fn new(device: &Device) -> Self {
        let module = device.create_shader_module(include_wgsl!("maps.wgsl"));
        let entry = |binding, ty| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::COMPUTE,
            count: None,
            ty: BindingType::Buffer {
                ty,
                has_dynamic_offset: binding == 2,
                min_binding_size: None,
            },
        };
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("TreeGen material tiles"),
            entries: &[
                entry(0, BufferBindingType::Storage { read_only: true }),
                entry(1, BufferBindingType::Storage { read_only: false }),
                entry(2, BufferBindingType::Uniform),
            ],
        });
        let shared = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("TreeGen material tile layout"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = |name| {
            device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&shared),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        // Copying from the compute buffer requires full rows aligned to 256
        // bytes. Dynamic uniform slices store side, offset, prior offset, mip.
        let alignment = device.limits().min_uniform_buffer_offset_alignment.max(16);
        let mut info = vec![0u8; (alignment * LEVELS) as usize];
        let mut offsets = [0u32; LEVELS as usize];
        let mut words = 0;
        let mut prev = 0;
        for i in 0..LEVELS {
            let n = SIDE >> i;
            let offset = (i * alignment) as usize;
            info[offset..offset + 16].copy_from_slice(bytemuck::bytes_of(&[n, words, prev, i]));
            offsets[i as usize] = words;
            prev = words;
            words += stride(n) * n;
        }
        let levels = device.create_buffer_init(&util::BufferInitDescriptor {
            label: Some("TreeGen mip addresses"),
            contents: &info,
            usage: BufferUsages::UNIFORM,
        });
        Self {
            layout,
            base: pipeline("base"),
            reduce: pipeline("reduce"),
            thresholds: pipeline("thresholds"),
            correct: pipeline("correct"),
            levels,
            offsets,
            alignment,
            bytes: HISTOGRAM_BYTES + words as u64 * 4,
        }
    }

    /// Record a complete tile bake in the caller's command encoder. Cache
    /// the view until the recipe's Leaf or Bark key changes.
    pub(super) fn create(
        &self,
        device: &Device,
        _queue: &Queue,
        encoder: &mut CommandEncoder,
        recipe: &Value,
        leaf: bool,
    ) -> (TextureView, bool) {
        let words = inputs(recipe, leaf);
        let is_leaf = words[0] == 1;
        let source = device.create_buffer_init(&util::BufferInitDescriptor {
            label: Some("TreeGen material paths"),
            contents: bytemuck::cast_slice(&words),
            usage: BufferUsages::STORAGE,
        });
        let pixels = device.create_buffer(&BufferDescriptor {
            label: Some("TreeGen material mips and coverage histograms"),
            size: self.bytes,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("TreeGen material bake bindings"),
            layout: &self.layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: source.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: pixels.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Buffer(BufferBinding {
                        buffer: &self.levels,
                        offset: 0,
                        size: BufferSize::new(16),
                    }),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("TreeGen material tile compute"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.base);
            pass.set_bind_group(0, &group, &[0]);
            pass.dispatch_workgroups(SIDE / BLOCK, SIDE / BLOCK, 1);
            pass.set_pipeline(&self.reduce);
            for mip in 1..LEVELS {
                let groups = (SIDE >> mip).div_ceil(BLOCK);
                pass.set_bind_group(0, &group, &[self.alignment * mip]);
                pass.dispatch_workgroups(groups, groups, 1);
            }
            if is_leaf {
                pass.set_pipeline(&self.thresholds);
                pass.dispatch_workgroups(1, 1, 1);
                pass.set_pipeline(&self.correct);
                pass.dispatch_workgroups(SIDE / (BLOCK * 2), SIDE / (BLOCK * 2), 1);
            }
        }
        let extent = |side| Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("TreeGen sRGB material"),
            size: extent(SIDE),
            mip_level_count: LEVELS,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_DST
                | TextureUsages::COPY_SRC,
            view_formats: &[TextureFormat::Rgba8UnormSrgb],
        });
        for mip in 0..LEVELS {
            let n = SIDE >> mip;
            encoder.copy_buffer_to_texture(
                TexelCopyBufferInfo {
                    buffer: &pixels,
                    layout: TexelCopyBufferLayout {
                        offset: HISTOGRAM_BYTES + self.offsets[mip as usize] as u64 * 4,
                        bytes_per_row: Some(stride(n) * 4),
                        rows_per_image: None,
                    },
                },
                TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: mip,
                    origin: Origin3d::ZERO,
                    aspect: TextureAspect::All,
                },
                extent(n),
            );
        }
        let view = texture.create_view(&TextureViewDescriptor {
            format: Some(TextureFormat::Rgba8UnormSrgb),
            ..Default::default()
        });
        (view, words[0] != 2)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    // The native adapter/device requests are immediately ready on most
    // backends. Keep the optional headless test free of runtime dependencies.
    fn wait<T>(f: impl std::future::Future<Output = T>) -> T {
        let mut f = std::pin::pin!(f);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::yield_now();
        }
    }

    #[test]
    #[ignore = "readback comparison requires a compute-capable wgpu adapter"]
    fn gpu_maps_match_reference() {
        let instance = Instance::default();
        let adapter = wait(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
        let maps = Maps::new(&device);
        for species in ["English Oak", "Red Maple", "Blue Spruce", "Silver Birch"] {
            let recipe = &treegen_core::preset_by_name(species).unwrap().recipe;
            for leaf in [true, false] {
                let expected = if leaf {
                    Leaf::from_recipe(recipe).unwrap().rgba_mips()
                } else {
                    Bark::from_recipe(recipe).unwrap().rgba_mips()
                };
                let mut encoder = device.create_command_encoder(&Default::default());
                let (view, baked) = maps.create(&device, &queue, &mut encoder, recipe, leaf);
                assert!(baked);
                let read = device.create_buffer(&BufferDescriptor {
                    label: Some("Tile test readback"),
                    size: maps.bytes - HISTOGRAM_BYTES,
                    usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                for mip in 0..LEVELS {
                    let n = SIDE >> mip;
                    encoder.copy_texture_to_buffer(
                        TexelCopyTextureInfo {
                            texture: view.texture(),
                            mip_level: mip,
                            origin: Origin3d::ZERO,
                            aspect: TextureAspect::All,
                        },
                        TexelCopyBufferInfo {
                            buffer: &read,
                            layout: TexelCopyBufferLayout {
                                offset: maps.offsets[mip as usize] as u64 * 4,
                                bytes_per_row: Some(stride(n) * 4),
                                rows_per_image: None,
                            },
                        },
                        Extent3d {
                            width: n,
                            height: n,
                            depth_or_array_layers: 1,
                        },
                    );
                }
                queue.submit([encoder.finish()]);
                let bytes = read.slice(..);
                bytes.map_async(MapMode::Read, |r| r.unwrap());
                device.poll(PollType::Wait).unwrap();
                let image = bytes.get_mapped_range();
                let mut offset = 0;
                for mip in 0..LEVELS {
                    let n = SIDE >> mip;
                    let mut error = 0usize;
                    let mut changed = 0usize;
                    for row in 0..n {
                        let start = ((maps.offsets[mip as usize] + stride(n) * row) * 4) as usize;
                        let len = n as usize * 4;
                        let actual = &image[start..start + len];
                        let cpu = &expected[offset..offset + len];
                        for (a, b) in actual.iter().zip(cpu) {
                            error += a.abs_diff(*b) as usize;
                        }
                        for (a, b) in actual.chunks_exact(4).zip(cpu.chunks_exact(4)) {
                            changed += usize::from((a[3] >= 110) != (b[3] >= 110));
                        }
                        offset += len;
                    }
                    let texels = (n * n) as usize;
                    let mae = error as f32 / (texels * 4) as f32;
                    eprintln!(
                        "{species} leaf={leaf} mip={mip}, mean error {mae:.4}, {changed} differing mask samples"
                    );
                    assert!(changed <= 1 + texels / 100);
                    assert!(mae < if n >= 16 { 1.5 } else { 6. });
                }
                assert_eq!(offset, expected.len());
            }
        }
    }
}
