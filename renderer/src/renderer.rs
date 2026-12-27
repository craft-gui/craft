pub use crate::screenshot::Screenshot;

use std::any::Any;
use std::sync::Arc;

use craft_primitives::Color;
use craft_primitives::geometry::Rectangle;

use craft_resource_manager::ResourceManager;

use crate::render_list::RenderList;

/// Work that must finish on the GUI thread before a rendered frame is complete.
pub type Presentation = Box<dyn FnOnce() + Send>;

pub trait Renderer: Any {
    #[allow(dead_code)]
    fn surface_width(&self) -> f32;

    #[allow(dead_code)]
    fn surface_height(&self) -> f32;

    fn resize_surface(&mut self, width: f32, height: f32);

    fn surface_set_clear_color(&mut self, color: Color);

    fn set_vsync(&mut self, _enabled: bool) {}

    fn max_texture_dimension_2d(&self) -> u32 {
        u16::MAX.into()
    }

    fn gpu_command(&mut self, _command: crate::GpuCommand) {}

    fn prepare(&mut self, render_list: &mut RenderList, resource_manager: Arc<ResourceManager>, window: Rectangle);

    fn submit(&mut self);

    fn submit_frame(&mut self, _synchronize_with_window: bool) -> Option<Presentation> {
        self.submit();
        None
    }

    fn screenshot(&self) -> Screenshot {
        Screenshot {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        }
    }
}
