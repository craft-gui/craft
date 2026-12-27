use std::collections::HashMap;
use std::sync::Arc;

use kurbo::Affine;

use craft_resource_manager::ResourceManager;
use craft_resource_manager::image::ImageResource;
use craft_resource_manager::resource::Resource;
use craft_resource_manager::resource_type::ResourceType;

use vello_common::paint::{ImageSource, TextureRegion};
use vello_common::pixmap::premultiply_rgba8;
use vello_common::{TextureId, kurbo};

use vello_gpu::{Scene, TextureBindings};

use crate::{GpuCommand, TextureId as CraftTextureId};

use crate::render_command::DrawImageCmd;
#[cfg(feature = "video")]
use crate::render_command::DrawImageFrameCmd;
use crate::resource_mapper::{RendererResourceId, ResourceMapper};
use crate::vello_gpu::render_context::DeviceHandle;
use craft_primitives::geometry::Rectangle;

pub(crate) fn upload_image(
    cmd: &DrawImageCmd,
    resource_manager: Arc<ResourceManager>,
    resource_mapper: &mut ResourceMapper,
    texture_bindings: &mut TextureBindings,
    device_handle: &DeviceHandle,
) -> Option<RendererResourceId> {
    let resource = resource_manager.get(&cmd.resource_id)?;
    let image = resource_to_image_resource(resource.as_ref())?;

    // TODO: Handle expired images
    let resource_id = if let Some(resource_id) = resource_mapper.get(&cmd.resource_id) {
        resource_id
    } else {
        let image_id = CraftTextureId::allocate().0;
        GpuTexture::new(
            device_handle,
            texture_bindings,
            TextureId(image_id),
            image.get_width(),
            image.get_height(),
            Some(image),
        )?;
        let renderer_resource_id = RendererResourceId(image_id);

        resource_mapper.add_mapping(cmd.resource_id.clone(), renderer_resource_id.clone());

        renderer_resource_id
    };

    Some(resource_id)
}

pub(super) struct GpuTexture(wgpu::Texture);

impl GpuTexture {
    fn new(
        device: &DeviceHandle,
        bindings: &mut TextureBindings,
        id: TextureId,
        width: u32,
        height: u32,
        image: Option<&ImageResource>,
    ) -> Option<Self> {
        let limit = device.device.limits().max_texture_dimension_2d.min(u16::MAX.into());
        if width == 0 || height == 0 || width > limit || height > limit {
            return None;
        }
        let texture = Self(device.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Craft image"),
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

    fn write(&self, queue: &wgpu::Queue, image: &ImageResource) {
        let pixels = image.image.as_raw();
        // Vello samples premultiplied colors. Opaque video can be uploaded directly.
        let mut converted;
        let data = if pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != u8::MAX) {
            converted = pixels.clone();
            premultiply_rgba8(&mut converted);
            &converted
        } else {
            pixels
        };
        queue.write_texture(
            self.0.as_image_copy(),
            data,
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
    textures: &mut HashMap<CraftTextureId, GpuTexture>,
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
            if let Some(texture) = GpuTexture::new(device, bindings, TextureId(id.0), width, height, image.as_deref()) {
                textures.insert(id, texture);
            }
        }
        GpuCommand::WriteTexture { id, image } => {
            if let Some(texture) = textures.get(&id) {
                texture.write(&device.queue, &image);
            }
        }
        GpuCommand::FreeTexture(id) => {
            if textures.remove(&id).is_some() {
                bindings.remove(TextureId(id.0));
            }
        }
    }
}

pub(super) fn draw_texture(
    cmd: &crate::render_command::DrawTextureCmd,
    scene: &mut Scene,
    textures: &HashMap<CraftTextureId, GpuTexture>,
) {
    let id = cmd.texture.id();
    if textures.contains_key(&id) {
        let source = ImageSource::external_texture(TextureId(id.0), TextureRegion::Full, true);
        crate::helpers::draw_texture(scene, cmd, source);
    }
}

#[cfg(feature = "video")]
pub(crate) fn draw_image_frame(
    cmd: &DrawImageFrameCmd,
    scene: &mut Scene,
    id: TextureId,
    bindings: &mut TextureBindings,
    device: &DeviceHandle,
) -> Option<()> {
    GpuTexture::new(
        device,
        bindings,
        id,
        cmd.image.get_width(),
        cmd.image.get_height(),
        Some(&cmd.image),
    )?;
    paint_image(scene, cmd.rect, cmd.transform, &cmd.image, id);
    Some(())
}

pub(crate) fn draw_image(
    cmd: &DrawImageCmd,
    scene: &mut Scene,
    resource_manager: Arc<ResourceManager>,
    resource_id: RendererResourceId,
) {
    let Some(resource) = resource_manager.get(&cmd.resource_id) else {
        return;
    };
    let Some(image) = resource_to_image_resource(resource.as_ref()) else {
        return;
    };

    paint_image(scene, cmd.rect, cmd.transform, image, TextureId(resource_id.0));
}

fn paint_image(scene: &mut Scene, rect: Rectangle, parent: Affine, image: &ImageResource, id: TextureId) {
    let mut transform = Affine::IDENTITY;
    transform = transform.with_translation(kurbo::Vec2::new(rect.x() as f64, rect.y() as f64));
    transform = transform.pre_scale_non_uniform(
        rect.width() as f64 / image.get_width() as f64,
        rect.height() as f64 / image.get_height() as f64,
    );

    let vello_image = vello_common::paint::Image {
        image: ImageSource::external_texture(id, TextureRegion::Full, true),
        sampler: Default::default(),
    };

    let bounds = kurbo::Rect::new(0.0, 0.0, image.get_width() as f64, image.get_height() as f64);
    scene.set_transform(parent * transform);
    scene.reset_paint_transform();
    scene.set_paint(vello_image);
    scene.fill_rect(&bounds);
}

fn resource_to_image_resource(resource: &Resource) -> Option<&ImageResource> {
    if resource.resource_type != ResourceType::Image {
        return None;
    }
    resource.data.downcast_ref::<ImageResource>()
}
