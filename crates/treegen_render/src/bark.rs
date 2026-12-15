use super::*;
use bevy::{
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use treegen_core::{
    bark::{self, Bark},
    leaf::{self, Leaf},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tile {
    Wood(Bark),
    Foliage(Leaf),
}

// One 256² RGBA8 tile with all mip levels is about 341 KiB. Bound this cache
// separately from plant geometry, so a grove can reuse maps across many LODs.
#[derive(Default)]
pub(super) struct Tiles(VecDeque<(Tile, Handle<Image>)>);

impl Tiles {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn handle(
        &mut self,
        p: &Value,
        foliage: bool,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let key = if foliage {
            Tile::Foliage(Leaf::from_recipe(p)?)
        } else {
            Tile::Wood(Bark::from_recipe(p)?)
        };
        let image = if let Some(i) = self.0.iter().position(|(b, _)| *b == key) {
            self.0.remove(i).unwrap().1
        } else {
            images.add(texture(key))
        };
        self.0.push_front((key, image.clone()));
        self.0.truncate(16);
        Some(image)
    }
}

fn texture(tile: Tile) -> Image {
    let (size, wrap, mips) = match tile {
        Tile::Wood(b) => (bark::SIZE, ImageAddressMode::Repeat, b.rgba_mips()),
        Tile::Foliage(l) => (leaf::SIZE, ImageAddressMode::ClampToEdge, l.rgba_mips()),
    };
    let mut image = Image::new_uninit(
        Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: wrap,
        address_mode_v: wrap,
        ..ImageSamplerDescriptor::linear()
    });
    image.texture_descriptor.mip_level_count = size.ilog2() + 1;
    image.data = Some(mips);
    image
}
