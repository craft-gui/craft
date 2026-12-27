#![recursion_limit = "256"]

#[allow(clippy::module_inception)]
pub mod renderer;

#[cfg(feature = "vello_cpu_renderer")]
pub mod vello_cpu;

pub mod blank_renderer;
#[cfg(any(feature = "vello_cpu_renderer", feature = "vello_gpu_renderer"))]
pub(crate) mod helpers;
mod image_adapter;
pub mod render_command;
mod render_list;
mod renderer_type;
pub mod resource_mapper;
mod screenshot;
mod target_item;
pub mod text_renderer_data;
mod texture;
#[cfg(feature = "vello_gpu_renderer")]
pub mod vello_gpu;
#[cfg(feature = "vello_gpu_renderer")]
mod redraw;

pub use render_command::RenderCommand;

pub use render_list::{RenderLayer, RenderList};

pub use renderer_type::RendererType;
pub use texture::{GpuCommand, GpuError, RendererProxy, TextureFormat, TextureHandle, TextureId};

pub use craft_primitives::brush::Brush;

pub use screenshot::Screenshot;

pub use target_item::{HitTestTargets, TargetItem};
