use std::collections::HashMap;
use std::sync::Arc;

use kurbo::Affine;

use craft_resource_manager::ResourceManager;
use craft_resource_manager::image::ImageResource;
use craft_resource_manager::resource::Resource;
use craft_resource_manager::resource_type::ResourceType;

use vello_common::kurbo;
use vello_common::paint::ImageSource;
use vello_common::peniko::ImageAlphaType;
use vello_common::pixmap::{PixelMetadata, Pixmap};

use vello_cpu::RenderContext;

use crate::render_command::DrawImageCmd;
#[cfg(feature = "video")]
use crate::render_command::DrawImageFrameCmd;
use crate::resource_mapper::{RendererResourceId, ResourceMapper};
use craft_primitives::geometry::Rectangle;

pub(crate) fn upload_image(
    cmd: &DrawImageCmd,
    resource_manager: Arc<ResourceManager>,
    images: &mut HashMap<RendererResourceId, Arc<Pixmap>>,
    resource_mapper: &mut ResourceMapper,
) -> Option<RendererResourceId> {
    let resource = resource_manager.get(&cmd.resource_id)?;
    let image = resource_to_image_resource(resource.as_ref())?;

    // TODO: Handle expired images
    let resource_id = if let Some(resource_id) = resource_mapper.get(&cmd.resource_id) {
        resource_id
    } else {
        let pixmap = to_pixmap(image)?;
        let image_id = resource_mapper
            .resources
            .values()
            .map(|id| id.0)
            .max()
            .unwrap_or(0)
            .checked_add(1)?;
        images.insert(RendererResourceId(image_id), Arc::new(pixmap));
        let renderer_resource_id = RendererResourceId(image_id);

        resource_mapper.add_mapping(cmd.resource_id.clone(), renderer_resource_id.clone());

        renderer_resource_id
    };

    Some(resource_id)
}

pub(super) fn to_pixmap(image: &ImageResource) -> Option<Pixmap> {
    let width = u16::try_from(image.get_width()).ok().filter(|&v| v > 0)?;
    let height = u16::try_from(image.get_height()).ok().filter(|&v| v > 0)?;
    let pixmap = Pixmap::from_parts(
        image.image.as_raw().clone(),
        width,
        height,
        PixelMetadata::new(ImageAlphaType::Alpha, true),
    );
    Some(pixmap)
}

#[cfg(feature = "video")]
pub(crate) fn draw_image_frame(cmd: &DrawImageFrameCmd, scene: &mut RenderContext) {
    if let Some(pixmap) = to_pixmap(&cmd.image) {
        paint_image(scene, cmd.rect, cmd.transform, &cmd.image, Arc::new(pixmap));
    }
}

pub(crate) fn draw_image(
    cmd: &DrawImageCmd,
    scene: &mut RenderContext,
    resource_manager: Arc<ResourceManager>,
    resource_id: RendererResourceId,
    images: &HashMap<RendererResourceId, Arc<Pixmap>>,
) {
    let Some(resource) = resource_manager.get(&cmd.resource_id) else {
        return;
    };
    let Some(image) = resource_to_image_resource(resource.as_ref()) else {
        return;
    };

    paint_image(scene, cmd.rect, cmd.transform, image, images[&resource_id].clone());
}

fn paint_image(scene: &mut RenderContext, rect: Rectangle, parent: Affine, image: &ImageResource, pixmap: Arc<Pixmap>) {
    let mut transform = Affine::IDENTITY;
    transform = transform.with_translation(kurbo::Vec2::new(rect.x() as f64, rect.y() as f64));
    transform = transform.pre_scale_non_uniform(
        rect.width() as f64 / image.get_width() as f64,
        rect.height() as f64 / image.get_height() as f64,
    );

    let vello_image = vello_common::paint::Image {
        image: ImageSource::Pixmap(pixmap),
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
