pub mod image;
mod presentation;
mod render_context;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft_primitives::Color;
use craft_primitives::geometry::Rectangle;

use craft_resource_manager::ResourceManager;

use vello_common::TextureId;
use vello_common::reset::ResetOptions;

use vello_gpu::{
    ClearSettings, RenderOptions, RenderTarget, Renderer as VelloRenderer, Resources, Scene, TargetInit,
    TextureBindings,
};

use wgpu::{CurrentSurfaceTexture, TextureFormat};

use winit_core::window::Window;

use crate::RenderCommand;
use crate::helpers::{
    draw_box_shadow, draw_circle, draw_circle_outline, draw_filled_bez_path, draw_rect, draw_rect_outline,
    draw_stroked_bez_path, draw_text, fill_glyphs, push_layer,
};
use crate::redraw::request_redraw;
use crate::render_list::RenderList;
use crate::renderer::Renderer;
use crate::resource_mapper::{RendererResourceId, ResourceMapper};
#[cfg(feature = "video")]
use crate::vello_gpu::image::draw_image_frame;
use crate::vello_gpu::image::{draw_image, upload_image};
use crate::vello_gpu::render_context::{RenderContext, RenderSurface, create_vello_renderer};

const USE_WEBGL: bool = cfg!(all(not(windows), feature = "vello_gpu_renderer_webgl"));

pub struct ActiveRenderState {
    // The fields MUST be in this order, so that the surface is dropped before the window
    surface: RenderSurface<'static>,
    window_width: f32,
    window_height: f32,
}

// This enum is only a few hundred bytes.
#[allow(clippy::large_enum_variant)]
enum RenderState {
    Active(ActiveRenderState),
    Suspended,
}

pub struct VelloGpuRenderer {
    // The vello RenderContext which is a global context that lasts for the
    // lifetime of the application
    context: RenderContext,

    // An array of renderers, one per wgpu device
    renderers: Vec<Option<(VelloRenderer, Resources)>>,

    // State for our example where we store the winit Window and the wgpu Surface
    state: RenderState,

    // A vello Scene which is a data structure which allows one to build up a
    // description a scene to be drawn (with paths, fills, images, text, etc.)
    // which is then passed to a renderer for rendering
    scene: Scene,
    surface_clear_color: Color,

    resource_mapper: ResourceMapper,
    resources_seen: HashSet<RendererResourceId>,

    window: Arc<dyn Window>,

    texture_bindings: TextureBindings,
    textures: HashMap<crate::TextureId, image::GpuTexture>,
    #[cfg(feature = "video")]
    frame_textures: Vec<TextureId>,
    presentation: presentation::WindowPresentation,
}

impl Renderer for VelloGpuRenderer {
    fn surface_width(&self) -> f32 {
        match &self.state {
            RenderState::Active(active_render_state) => active_render_state.window_width,
            RenderState::Suspended => 0.0,
        }
    }

    fn surface_height(&self) -> f32 {
        match &self.state {
            RenderState::Active(active_render_state) => active_render_state.window_height,
            RenderState::Suspended => 0.0,
        }
    }

    fn resize_surface(&mut self, width: f32, height: f32) {
        let render_state = match &mut self.state {
            RenderState::Active(state) => state,
            _ => return,
        };
        render_state.window_height = height;
        render_state.window_width = width;
        self.context
            .resize_surface(&mut render_state.surface, width as u32, height as u32);
        self.scene.reset_with(ResetOptions {
            size: Some((width as u16, height as u16)),
            ..Default::default()
        });
    }

    fn surface_set_clear_color(&mut self, color: Color) {
        self.surface_clear_color = color;
    }

    fn set_vsync(&mut self, enabled: bool) {
        let render_state = match &mut self.state {
            RenderState::Active(state) => state,
            RenderState::Suspended => return,
        };

        render_state.surface.config.present_mode = present_mode_for_vsync(enabled);
        self.context.configure_surface(&render_state.surface);
        crate::redraw::request_redraw(&self.window);
    }

    fn max_texture_dimension_2d(&self) -> u32 {
        match &self.state {
            RenderState::Active(state) => {
                self.context.devices[state.surface.dev_id]
                    .device
                    .limits()
                    .max_texture_dimension_2d
            }
            RenderState::Suspended => 0,
        }
    }

    fn gpu_command(&mut self, command: crate::GpuCommand) {
        if let RenderState::Active(state) = &self.state {
            image::gpu_command(
                command,
                &mut self.textures,
                &mut self.texture_bindings,
                &self.context.devices[state.surface.dev_id],
            );
        }
    }

    fn prepare(&mut self, render_list: &mut RenderList, resource_manager: Arc<ResourceManager>, window: Rectangle) {
        let render_state = match &mut self.state {
            RenderState::Active(state) => state,
            _ => panic!("!!!"),
        };

        self.resources_seen.clear();
        #[cfg(feature = "video")]
        for id in self.frame_textures.drain(..) {
            self.texture_bindings.remove(id);
        }

        // Get the RenderSurface (surface + config)
        let surface = &render_state.surface;

        let (_renderer, resources) = self.renderers[surface.dev_id].as_mut().unwrap();
        let device_handle = &self.context.devices[surface.dev_id];

        for command in render_list.commands() {
            match command {
                RenderCommand::DrawCircle(cmd) => draw_circle(&mut self.scene, cmd),
                RenderCommand::DrawCircleOutline(cmd) => draw_circle_outline(&mut self.scene, cmd),
                RenderCommand::DrawRect(cmd) => draw_rect(&mut self.scene, cmd),
                RenderCommand::DrawRectOutline(cmd) => draw_rect_outline(&mut self.scene, cmd),
                RenderCommand::DrawImage(cmd) => {
                    if let Some(resource_id) = upload_image(
                        cmd,
                        resource_manager.clone(),
                        &mut self.resource_mapper,
                        &mut self.texture_bindings,
                        device_handle,
                    ) {
                        draw_image(cmd, &mut self.scene, resource_manager.clone(), resource_id);
                    }

                    // Track the resources used.
                    if let Some(resource) = self.resource_mapper.get(&cmd.resource_id) {
                        self.resources_seen.insert(resource);
                    }
                }
                RenderCommand::DrawTexture(cmd) => image::draw_texture(cmd, &mut self.scene, &self.textures),
                #[cfg(feature = "video")]
                RenderCommand::DrawImageFrame(cmd) => {
                    let id = TextureId(crate::TextureId::allocate().0);
                    if draw_image_frame(cmd, &mut self.scene, id, &mut self.texture_bindings, device_handle).is_some() {
                        self.frame_textures.push(id);
                    }
                }
                RenderCommand::DrawText(cmd) => draw_text(&mut self.scene, cmd, &window, |scene, item| {
                    let run = scene.glyph_run(resources, &item.font);
                    fill_glyphs(run, item, cmd.use_glyph_cache).ok();
                }),
                RenderCommand::PushLayer(cmd) => push_layer(&mut self.scene, cmd),
                RenderCommand::PopLayer => self.scene.pop_layer(),
                RenderCommand::FillBezPath(cmd) => draw_filled_bez_path(&mut self.scene, cmd),
                RenderCommand::StrokeBezPath(cmd) => draw_stroked_bez_path(&mut self.scene, cmd),
                RenderCommand::BoxShadowCmd(cmd) => draw_box_shadow(&mut self.scene, cmd),
            }
        }

        let has_unseen_resources = self
            .resource_mapper
            .get_all_renderer_resource_ids()
            .any(|resource_id| !self.resources_seen.contains(resource_id));
        if has_unseen_resources {
            Self::delete_unseen_resources(
                &mut self.resources_seen,
                &mut self.texture_bindings,
                &mut self.resource_mapper,
            );
        }
    }

    fn submit_frame(&mut self, synchronize_with_window: bool) -> Option<crate::renderer::Presentation> {
        self.presentation.begin_frame(synchronize_with_window);
        self.submit();
        self.presentation.finish_frame()
    }

    fn submit(&mut self) {
        let render_state = match &mut self.state {
            RenderState::Active(state) => state,
            _ => panic!("Todo: Handle a suspended render state."),
        };

        // Get the RenderSurface (surface + config)
        let surface = &render_state.surface;

        // Get the window size
        let _width = surface.config.width;
        let _height = surface.config.height;

        // Get a handle to the device
        let device_handle = &self.context.devices[surface.dev_id];

        self.presentation.configure(surface);

        // Get the surface's texture
        let surface_texture = match surface.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(surface_texture) => surface_texture,
            CurrentSurfaceTexture::Lost => panic!("Surface was lost"),
            CurrentSurfaceTexture::Validation => {
                panic!("Validation error getting surface")
            }
            unavailable => {
                // Even a skipped frame must flush write_texture staging allocations.
                device_handle.queue.submit([]);
                if matches!(
                    unavailable,
                    CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Suboptimal(_)
                ) {
                    // Drop the acquired surface before reconfiguring (wgpu #9360).
                    drop(unavailable);
                    self.context.configure_surface(surface);
                }
                request_redraw(&self.window);
                self.scene.reset();
                return;
            }
        };

        let mut encoder = device_handle
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Vello Render to Surface pass"),
            });
        let texture_view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut options = RenderOptions::default();
        options.target_init = TargetInit::Clear(ClearSettings::Viewport {
            color: self.surface_clear_color,
        });

        let (renderer, resources) = self.renderers[surface.dev_id].as_mut().unwrap();
        renderer
            .render(
                &self.scene,
                resources,
                &mut encoder,
                RenderTarget {
                    view: &texture_view,
                    depth_view: None,
                },
                &self.texture_bindings,
                options,
            )
            .unwrap();

        device_handle.queue.submit([encoder.finish()]);

        /*
            This has to be called before present. Current only works on Wayland.
            https://github.com/gfx-rs/wgpu/blob/bfa9aff16046e7e248e58129369d4bffeeb33d8d/examples/standalone/02_hello_window/src/main.rs#L144
            It throttles the redraw event to the compositor refresh rate, but still allows for other events to be processed.
            TODO: Don't call this when the F3 menu is enabled / VSync is off.
        */
        self.window.pre_present_notify();

        // Queue the texture to be presented on the surface
        self.presentation.present(&device_handle.queue, surface_texture);

        self.scene.reset();
    }
}

impl VelloGpuRenderer {
    pub(crate) async fn new(window: Arc<dyn Window>) -> VelloGpuRenderer {
        // Create a vello Surface
        let surface_size = window.surface_size();

        let width = surface_size.width.max(1);
        let height = surface_size.height.max(1);

        let mut vello_renderer = VelloGpuRenderer {
            context: RenderContext::new(),
            renderers: vec![],
            state: RenderState::Suspended,
            scene: Scene::new(width as u16, height as u16),
            surface_clear_color: Color::WHITE,
            resource_mapper: ResourceMapper::new(),
            resources_seen: HashSet::with_capacity(20),
            window: window.clone(),
            texture_bindings: Default::default(),
            textures: HashMap::new(),
            #[cfg(feature = "video")]
            frame_textures: Vec::new(),
            presentation: Default::default(),
        };

        let surface = vello_renderer
            .context
            .create_surface(
                window.clone(),
                width,
                height,
                present_mode_for_vsync(true),
                if USE_WEBGL {
                    TextureFormat::Rgba8Unorm
                } else {
                    TextureFormat::Bgra8Unorm
                },
            )
            .await;

        // Create a vello Renderer for the surface (using its device id)
        vello_renderer
            .renderers
            .resize_with(vello_renderer.context.devices.len(), || None);
        vello_renderer.renderers[0].get_or_insert_with(|| create_vello_renderer(&vello_renderer.context, &surface));

        // Save the Window and Surface to a state variable
        vello_renderer.state = RenderState::Active(ActiveRenderState {
            surface,
            window_width: width as f32,
            window_height: height as f32,
        });

        vello_renderer
    }

    pub(crate) fn delete_unseen_resources(
        resources_seen: &mut HashSet<RendererResourceId>,
        texture_bindings: &mut TextureBindings,
        resource_mapper: &mut ResourceMapper,
    ) {
        resource_mapper.resources.retain(|_key, value| {
            if resources_seen.contains(value) {
                true
            } else {
                texture_bindings.remove(TextureId(value.0));

                false
            }
        });
    }
}

fn present_mode_for_vsync(enabled: bool) -> wgpu::PresentMode {
    if enabled {
        wgpu::PresentMode::AutoVsync
    } else {
        wgpu::PresentMode::AutoNoVsync
    }
}
