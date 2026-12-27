use std::collections::HashMap;
use std::sync::Arc;

use craft_resource_manager::image::ImageResource;
use vello_common::TextureId as VelloTextureId;
use vello_common::paint::{ImageSource, TextureRegion};
use vello_common::pixmap::premultiply_rgba8;
use vello_gpu::{Scene, TextureBindings};

use crate::vello_gpu::render_context::DeviceHandle;
use crate::{GpuCommand, TextureId};

pub(super) struct GpuTexture(wgpu::Texture);

impl GpuTexture {
    fn new(
        device: &DeviceHandle,
        bindings: &mut TextureBindings,
        id: VelloTextureId,
        width: u32,
        height: u32,
        image: Option<Arc<ImageResource>>,
    ) -> Option<Self> {
        let limit = device.device.limits().max_texture_dimension_2d.min(u16::MAX.into());
        if width == 0 || height == 0 || width > limit || height > limit {
            return None;
        }
        let texture = Self(device.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Craft texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        }));
        if let Some(image) = image {
            texture.write(&device.queue, image);
        }
        bindings.insert(id, texture.0.create_view(&Default::default()));
        Some(texture)
    }

    fn write(&self, queue: &wgpu::Queue, mut image: Arc<ImageResource>) {
        // Vello samples premultiplied colors. Opaque pixels can be uploaded directly.
        if image.image.as_raw().as_chunks::<4>().0.iter().any(|pixel| pixel[3] != u8::MAX) {
            premultiply_rgba8(Arc::make_mut(&mut image).image.as_mut());
        }
        queue.write_texture(
            self.0.as_image_copy(),
            image.image.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.0.width() * 4),
                rows_per_image: None,
            },
            self.0.size(),
        );
    }
}

pub(super) fn gpu_command(
    command: GpuCommand,
    textures: &mut HashMap<TextureId, GpuTexture>,
    bindings: &mut TextureBindings,
    device: &DeviceHandle,
) {
    match command {
        GpuCommand::CreateTexture {
            id,
            width,
            height,
            format: crate::TextureFormat::Rgba8,
            image,
        } => {
            if let Some(texture) = GpuTexture::new(device, bindings, VelloTextureId(id.0), width, height, image) {
                textures.insert(id, texture);
            }
        }
        GpuCommand::WriteTexture { id, image } => {
            if let Some(texture) = textures.get(&id) {
                texture.write(&device.queue, image);
            }
        }
        GpuCommand::FreeTexture(id) => {
            if textures.remove(&id).is_some() {
                bindings.remove(VelloTextureId(id.0));
            }
        }
    }
}

pub(super) fn draw_texture(
    cmd: &crate::render_command::DrawTextureCmd,
    scene: &mut Scene,
    textures: &HashMap<TextureId, GpuTexture>,
) {
    let id = cmd.texture.id();
    if textures.contains_key(&id) {
        let source = ImageSource::external_texture(VelloTextureId(id.0), TextureRegion::Full, true);
        crate::helpers::draw_texture(scene, cmd, source);
    }
}
