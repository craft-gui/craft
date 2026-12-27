pub mod image;

use std::collections::{HashMap, HashSet};
use std::num::{NonZero, NonZeroU32};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

#[cfg(feature = "video")]
use image::draw_image_frame;
use image::{draw_image, upload_image};

use peniko::Color;
use peniko::kurbo::Affine;

use craft_primitives::NonNegativeF32;
use craft_primitives::brush::Brush;
use craft_primitives::geometry::Rectangle;

use craft_resource_manager::ResourceManager as CraftResourceManager;

use softbuffer::Buffer;

use vello_common::reset::ResetOptions;

use vello_cpu::{Pixmap, RenderContext, Resources};

use winit_core::window::Window;

use crate::{GpuCommand, RenderCommand, TextureId};
use crate::helpers::{
    draw_box_shadow, draw_circle, draw_circle_outline, draw_filled_bez_path, draw_rect, draw_rect_outline,
    draw_stroked_bez_path, draw_text, fill_glyphs, push_layer, rgba_to_encoded_u32,
};
use crate::render_command::DrawRectCmd;
use crate::render_list::RenderList;
use crate::renderer::Renderer;
use crate::resource_mapper::{RendererResourceId, ResourceMapper};
use crate::screenshot::Screenshot;

pub(crate) struct VelloCpuRenderer {
    scene: RenderContext,
    pixmap: Pixmap,
    surface: Option<Surface>,
    clear_color: Color,
    window_width: u16,
    window_height: u16,
    resources: Resources,
    images: HashMap<RendererResourceId, Arc<Pixmap>>,
    textures: HashMap<TextureId, Arc<Pixmap>>,
    resource_mapper: ResourceMapper,
    resources_seen: HashSet<RendererResourceId>,
}

pub struct Surface {
    inner_surface: softbuffer::Surface<Arc<dyn Window>, Arc<dyn Window>>,
}

impl Surface {
    // Constructor for the SurfaceWrapper
    pub fn new(window: Arc<dyn Window>) -> Self {
        let context = softbuffer::Context::new(window.clone()).expect("Failed to create softbuffer context");
        Self {
            inner_surface: softbuffer::Surface::new(&context, window.clone()).expect("Failed to create surface"),
        }
    }
}

#[cfg(target_arch = "wasm32")]
unsafe impl Send for Surface {}

// Implement Deref to expose all methods from the inner Surface
impl Deref for Surface {
    type Target = softbuffer::Surface<Arc<dyn Window>, Arc<dyn Window>>;

    fn deref(&self) -> &Self::Target {
        &self.inner_surface
    }
}

// Implement DerefMut to expose mutable methods from the inner Surface
impl DerefMut for Surface {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner_surface
    }
}

impl VelloCpuRenderer {
    pub fn new(window: Arc<dyn Window>) -> Self {
        let width = window.surface_size().width as u16;
        let height = window.surface_size().height as u16;

        let render_context = RenderContext::new(width, height);

        let pixmap = Pixmap::new(width, height);

        let mut surface = Surface::new(window.clone());
        surface
            .resize(
                NonZeroU32::new(width as u32).unwrap_or(NonZero::new(1).unwrap()),
                NonZeroU32::new(height as u32).unwrap_or(NonZero::new(1).unwrap()),
            )
            .expect("TODO: panic message");

        Self {
            scene: render_context,
            pixmap,
            surface: Some(surface),
            clear_color: Color::WHITE,
            window_width: width,
            window_height: height,
            resources: Resources::new(),
            images: Default::default(),
            textures: HashMap::new(),
            resource_mapper: ResourceMapper::new(),
            resources_seen: HashSet::with_capacity(20),
        }
    }

    pub fn new_headless(width: u16, height: u16) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        Self {
            scene: RenderContext::new(width, height),
            pixmap: Pixmap::new(width, height),
            surface: None,
            clear_color: Color::WHITE,
            window_width: width,
            window_height: height,
            resources: Resources::new(),
            images: Default::default(),
            textures: HashMap::new(),
            resource_mapper: ResourceMapper::new(),
            resources_seen: HashSet::with_capacity(20),
        }
    }

    pub(crate) fn delete_unseen_resources(&mut self) {
        self.resource_mapper.resources.retain(|_key, value| {
            if self.resources_seen.contains(value) {
                true
            } else {
                self.images.remove(value);

                false
            }
        });
    }
}

impl Renderer for VelloCpuRenderer {
    fn surface_width(&self) -> f32 {
        self.window_width as f32
    }

    fn surface_height(&self) -> f32 {
        self.window_height as f32
    }

    fn resize_surface(&mut self, width: f32, height: f32) {
        let width = width.max(1.0);
        let height = height.max(1.0);
        self.window_width = width as u16;
        self.window_height = height as u16;
        if let Some(surface) = &mut self.surface {
            surface
                .resize(
                    NonZeroU32::new(width as u32).unwrap(),
                    NonZeroU32::new(height as u32).unwrap(),
                )
                .expect("TODO: panic message");
        }
        self.pixmap = Pixmap::new(self.window_width, self.window_height);
        self.scene.reset_with(ResetOptions {
            size: Some((self.window_width, self.window_height)),
            ..Default::default()
        });
    }

    fn surface_set_clear_color(&mut self, color: Color) {
        self.clear_color = color;
    }

    fn gpu_command(&mut self, command: GpuCommand) {
        match command {
            GpuCommand::CreateTexture {
                id,
                width,
                height,
                image,
                ..
            } => {
                let pixmap = match image {
                    Some(image) => image::to_pixmap(&image),
                    None => Some(Pixmap::new(width as u16, height as u16)),
                };
                if let Some(pixmap) = pixmap {
                    self.textures.insert(id, Arc::new(pixmap));
                }
            }
            GpuCommand::WriteTexture { id, image } => {
                if let Some(texture) = self.textures.get_mut(&id)
                    && let Some(pixmap) = image::to_pixmap(&image)
                {
                    *texture = Arc::new(pixmap);
                }
            }
            GpuCommand::FreeTexture(id) => {
                self.textures.remove(&id);
            }
        }
    }

    fn prepare(&mut self, render_list: &mut RenderList, resource_manager: Arc<CraftResourceManager>, window: Rectangle) {
        self.resources_seen.clear();

        // Clear the bg color.
        draw_rect(
            &mut self.scene,
            &DrawRectCmd {
                rect: Rectangle::new(
                    0.0,
                    0.0,
                    NonNegativeF32::new(self.window_width as f32).unwrap(),
                    NonNegativeF32::new(self.window_height as f32).unwrap(),
                ),
                brush: Brush::Color(self.clear_color),
                transform: Affine::IDENTITY,
            },
        );

        for command in render_list.commands() {
            match command {
                RenderCommand::DrawRect(cmd) => {
                    draw_rect(&mut self.scene, cmd);
                }
                RenderCommand::DrawRectOutline(cmd) => {
                    draw_rect_outline(&mut self.scene, cmd);
                }
                RenderCommand::DrawImage(cmd) => {
                    if let Some(resource_id) = upload_image(
                        cmd,
                        resource_manager.clone(),
                        &mut self.images,
                        &mut self.resource_mapper,
                    ) {
                        draw_image(
                            cmd,
                            &mut self.scene,
                            resource_manager.clone(),
                            resource_id,
                            &self.images,
                        );
                    }

                    // Track the resources used.
                    if let Some(resource) = self.resource_mapper.get(&cmd.resource_id) {
                        self.resources_seen.insert(resource);
                    }
                }
                RenderCommand::DrawTexture(cmd) => {
                    if let Some(pixmap) = self.textures.get(&cmd.texture.id()) {
                        crate::helpers::draw_texture(
                            &mut self.scene,
                            cmd,
                            vello_common::paint::ImageSource::Pixmap(pixmap.clone()),
                        );
                    }
                }
                #[cfg(feature = "video")]
                RenderCommand::DrawImageFrame(cmd) => draw_image_frame(cmd, &mut self.scene),
                RenderCommand::DrawText(cmd) => draw_text(&mut self.scene, cmd, &window, |scene, item| {
                    let run = scene.glyph_run(&mut self.resources, &item.font);
                    fill_glyphs(run, item, cmd.use_glyph_cache).expect("Failed to prepare CPU glyph run");
                }),
                RenderCommand::PushLayer(cmd) => push_layer(&mut self.scene, cmd),
                RenderCommand::PopLayer => self.scene.pop_layer(),
                RenderCommand::FillBezPath(cmd) => draw_filled_bez_path(&mut self.scene, cmd),
                RenderCommand::StrokeBezPath(cmd) => draw_stroked_bez_path(&mut self.scene, cmd),
                RenderCommand::BoxShadowCmd(cmd) => draw_box_shadow(&mut self.scene, cmd),
                RenderCommand::DrawCircleOutline(cmd) => draw_circle_outline(&mut self.scene, cmd),
                RenderCommand::DrawCircle(cmd) => draw_circle(&mut self.scene, cmd),
            }
        }

        self.delete_unseen_resources();
    }

    fn submit(&mut self) {
        self.scene.flush();
        self.scene.render(&mut self.pixmap, &mut self.resources);
        if let Some(surface) = &self.surface {
            let window = Arc::clone(surface.window());
            let buffer = self.copy_pixmap_to_softbuffer(self.pixmap.width() as usize, self.pixmap.height() as usize);

            /*
                This has to be called before present. Current only works on Wayland.
                https://github.com/gfx-rs/wgpu/blob/bfa9aff16046e7e248e58129369d4bffeeb33d8d/examples/standalone/02_hello_window/src/main.rs#L144
                It throttles the redraw event to the compositor refresh rate, but still allows for other events to be processed.
                TODO: Don't call this when the F3 menu is enabled / VSync is off.
            */
            window.pre_present_notify();
            buffer.present().expect("Failed to present buffer");
        }
        self.scene.reset();
    }

    fn screenshot(&self) -> Screenshot {
        Screenshot {
            width: self.pixmap.width(),
            height: self.pixmap.height(),
            pixels: self.pixmap.data_as_u8_slice().to_vec(),
        }
    }
}

impl VelloCpuRenderer {
    fn copy_pixmap_to_softbuffer(
        &mut self,
        width: usize,
        height: usize,
    ) -> Buffer<'_, Arc<dyn Window>, Arc<dyn Window>> {
        let mut buffer = self.surface.as_mut().unwrap().buffer_mut().unwrap();

        let pixmap = &self.pixmap.data_as_u8_slice();

        for offset in 0..(width * height) {
            let red = pixmap[4 * offset];
            let green = pixmap[4 * offset + 1];
            let blue = pixmap[4 * offset + 2];
            let alpha = pixmap[4 * offset + 3];

            buffer[offset] = rgba_to_encoded_u32(red as u32, green as u32, blue as u32, alpha as u32);
        }

        buffer
    }
}
