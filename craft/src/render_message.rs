#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
use std::sync::Mutex;

use craft_renderer::{RenderList, RendererProxy};
#[cfg(not(target_arch = "wasm32"))]
use craft_renderer::renderer::Renderer;

#[cfg(not(target_arch = "wasm32"))]
use craft_resource_manager::ResourceManager;

#[cfg(not(target_arch = "wasm32"))]
use crate::perf_stats::FrameStats;

pub(crate) struct RenderBuffers {
    slots: Mutex<[Option<RenderList>; 2]>,
}

impl RenderBuffers {
    pub(crate) fn new() -> Self {
        Self {
            slots: Mutex::new(std::array::from_fn(|_| Some(RenderList::new()))),
        }
    }

    pub(crate) fn acquire(&self, renderer: &RendererProxy) -> Option<(usize, RenderList)> {
        let mut slots = self.slots.lock().unwrap();
        let index = slots.iter().position(Option::is_some)?;
        let mut list = slots[index].take().unwrap();
        list.set_renderer(renderer.clone());
        Some((index, list))
    }

    pub(crate) fn has_available(&self) -> bool {
        self.slots.lock().unwrap().iter().any(Option::is_some)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn is_idle(&self) -> bool {
        self.slots.lock().unwrap().iter().all(Option::is_some)
    }

    pub(crate) fn recycle(&self, index: usize, mut list: RenderList) {
        list.clear();
        self.slots.lock().unwrap()[index] = Some(list);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[expect(
    clippy::large_enum_variant,
    reason = "Frames reuse the two render buffers. Boxing the list on each send would allocate every frame."
)]
pub enum RenderMessage {
    /// Wake the event loop when presentation work or a render buffer is ready.
    SetEventLoopProxy(winit::event_loop::EventLoopProxy),
    /// Set the render thread's renderer.
    SetRenderer(Box<dyn Renderer + Send>),
    /// Set the render thread's resource manager.
    SetResourceManager(Arc<ResourceManager>),
    Gpu(craft_renderer::GpuCommand),
    /// Render a frame.
    DoRender(usize, RenderList, FrameRequest, craft_primitives::geometry::Size<f32>),
    /// Control Vsync.
    SetVsync(bool),
    /// Take a screenshot.
    Screenshot(craft_runtime::sync::oneshot::Sender<craft_renderer::Screenshot>),
    /// Close the render thread.
    Close,
}

#[cfg(not(target_arch = "wasm32"))]
pub struct FrameRequest {
    pub(crate) stats: FrameStats,
    pub(crate) synchronize_with_window: bool,
}

pub(crate) enum RenderCompletion {
    #[cfg(not(target_arch = "wasm32"))]
    Frame(FrameStats),
    #[cfg(not(target_arch = "wasm32"))]
    Present {
        present: craft_renderer::renderer::Presentation,
        finished: craft_runtime::sync::oneshot::Sender<()>,
    },
}
