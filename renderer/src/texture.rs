use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::watch;

use craft_resource_manager::image::ImageResource;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureId(pub(crate) u64);

impl TextureId {
    fn allocate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureFormat {
    Rgba8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuError {
    RendererUnavailable,
    WrongRenderer,
    InvalidSize,
    IncompatibleImage,
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::RendererUnavailable => "renderer unavailable",
            Self::WrongRenderer => "texture belongs to a different renderer",
            Self::InvalidSize => "texture dimensions are empty or exceed the renderer limit",
            Self::IncompatibleImage => "image dimensions or format do not match the texture",
        })
    }
}

impl std::error::Error for GpuError {}

pub enum GpuCommand {
    CreateTexture {
        id: TextureId,
        width: u32,
        height: u32,
        format: TextureFormat,
        image: Option<Arc<ImageResource>>,
    },
    WriteTexture {
        id: TextureId,
        image: Arc<ImageResource>,
    },
    FreeTexture(TextureId),
}

#[derive(Clone)]
pub struct TextureHandle(Arc<TextureInner>);

impl fmt::Debug for TextureHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextureHandle")
            .field("id", &self.id())
            .field("width", &self.width())
            .field("height", &self.height())
            .field("format", &self.format())
            .finish()
    }
}

struct TextureInner {
    id: TextureId,
    width: u32,
    height: u32,
    format: TextureFormat,
    owner: RendererProxy,
}

impl Drop for TextureInner {
    fn drop(&mut self) {
        let _ = self.owner.send(GpuCommand::FreeTexture(self.id));
    }
}

impl TextureHandle {
    pub fn id(&self) -> TextureId {
        self.0.id
    }

    pub fn width(&self) -> u32 {
        self.0.width
    }

    pub fn height(&self) -> u32 {
        self.0.height
    }

    pub fn format(&self) -> TextureFormat {
        self.0.format
    }

    fn matches_image(&self, image: &ImageResource) -> bool {
        self.width() == image.get_width()
            && self.height() == image.get_height()
            && self.format() == TextureFormat::Rgba8
    }
}

type SendCommand = dyn Fn(GpuCommand) -> Result<(), GpuError> + Send + Sync;

struct Destination {
    callback: watch::Sender<Option<Box<SendCommand>>>,
    limit: u32,
    submitted: AtomicU64,
}

#[derive(Clone, Default)]
pub struct RendererProxy(Option<Arc<Destination>>);

impl RendererProxy {
    pub fn new(limit: u32, send: impl Fn(GpuCommand) -> Result<(), GpuError> + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(Destination {
            callback: watch::Sender::new(Some(Box::new(send))),
            limit: limit.min(u16::MAX.into()),
            submitted: AtomicU64::new(0),
        })))
    }

    #[doc(hidden)]
    pub fn disconnect(&self) {
        if let Some(destination) = &self.0 {
            destination.callback.send_replace(None);
        }
    }

    fn send(&self, command: GpuCommand) -> Result<(), GpuError> {
        let destination = self.0.as_ref().ok_or(GpuError::RendererUnavailable)?;
        // Hold the borrow through the send so disconnect waits for in-flight commands.
        let send = destination.callback.borrow();
        send.as_ref().ok_or(GpuError::RendererUnavailable)?(command)
    }

    pub fn submitted_frames(&self) -> u64 {
        self.0.as_ref().map_or(0, |d| d.submitted.load(Ordering::Relaxed))
    }

    #[doc(hidden)]
    pub fn frame_submitted(&self) {
        if let Some(destination) = &self.0 {
            destination.submitted.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn owns(&self, texture: &TextureHandle) -> bool {
        matches!((&self.0, &texture.0.owner.0), (Some(a), Some(b)) if Arc::ptr_eq(a, b))
    }

    pub fn compatible(&self, texture: &TextureHandle, image: &ImageResource) -> bool {
        self.owns(texture) && texture.matches_image(image)
    }

    pub fn create_texture(&self, width: u32, height: u32, format: TextureFormat) -> Result<TextureHandle, GpuError> {
        self.create(width, height, format, None)
    }

    pub fn create_texture_from_image(&self, image: Arc<ImageResource>) -> Result<TextureHandle, GpuError> {
        self.create(image.get_width(), image.get_height(), TextureFormat::Rgba8, Some(image))
    }

    fn create(
        &self,
        width: u32,
        height: u32,
        format: TextureFormat,
        image: Option<Arc<ImageResource>>,
    ) -> Result<TextureHandle, GpuError> {
        let limit = self.0.as_ref().ok_or(GpuError::RendererUnavailable)?.limit;
        if width == 0 || height == 0 || width > limit || height > limit {
            return Err(GpuError::InvalidSize);
        }
        let id = TextureId::allocate();
        self.send(GpuCommand::CreateTexture {
            id,
            width,
            height,
            format,
            image,
        })?;
        Ok(TextureHandle(Arc::new(TextureInner {
            id,
            width,
            height,
            format,
            owner: self.clone(),
        })))
    }

    pub fn write_image(&self, texture: &TextureHandle, image: Arc<ImageResource>) -> Result<(), GpuError> {
        if self.0.is_none() {
            return Err(GpuError::RendererUnavailable);
        }
        if !self.owns(texture) {
            return Err(GpuError::WrongRenderer);
        }
        if !texture.matches_image(&image) {
            return Err(GpuError::IncompatibleImage);
        }
        self.send(GpuCommand::WriteTexture {
            id: texture.id(),
            image,
        })
    }
}
