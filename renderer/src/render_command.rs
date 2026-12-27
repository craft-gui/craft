use std::sync::Arc;

use craft_primitives::Color;
use craft_primitives::brush::Brush;
use craft_primitives::geometry::{Affine, BezPath, Circle, Rectangle, Vec2};

use craft_resource_manager::ResourceId;
#[cfg(feature = "video")]
use craft_resource_manager::image::ImageResource;

use crate::text_renderer_data::{TextRender, TextScroll};
use crate::TextureHandle;

#[derive(Clone)]
pub enum RenderCommand {
    DrawCircle(DrawCircleCmd),
    DrawCircleOutline(DrawCircleOutlineCmd),
    DrawRect(DrawRectCmd),
    DrawRectOutline(DrawRectOutlineCmd),
    DrawImage(DrawImageCmd),
    DrawTexture(DrawTextureCmd),
    #[cfg(feature = "video")]
    DrawImageFrame(DrawImageFrameCmd),
    DrawText(DrawTextCmd),
    PushLayer(PushLayerCmd),
    PopLayer,
    FillBezPath(FillBezPathCmd),
    StrokeBezPath(StrokeBezPathCmd),
    BoxShadowCmd(BoxShadowCmd),
}

#[derive(Clone)]
pub struct DrawCircleCmd {
    pub circle: Circle,
    pub brush: Brush,
    pub transform: Affine,
}

#[derive(Clone)]
pub struct DrawCircleOutlineCmd {
    pub circle: Circle,
    pub outline_brush: Brush,
    pub thickness: f32,
    pub transform: Affine,
}

#[derive(Clone)]
pub struct DrawRectCmd {
    pub rect: Rectangle,
    pub brush: Brush,
    pub transform: Affine,
}

#[derive(Clone)]
pub struct DrawRectOutlineCmd {
    pub rect: Rectangle,
    pub outline_brush: Brush,
    pub thickness: f64,
    pub transform: Affine,
}

#[derive(Clone)]
pub struct DrawImageCmd {
    pub rect: Rectangle,
    pub resource_id: ResourceId,
    pub transform: Affine,
}

#[derive(Clone)]
pub struct DrawTextureCmd {
    pub texture: TextureHandle,
    pub rect: Rectangle,
    pub source: Option<Rectangle>,
    pub transform: Affine,
}

#[cfg(feature = "video")]
#[derive(Clone)]
pub struct DrawImageFrameCmd {
    pub rect: Rectangle,
    pub image: Arc<ImageResource>,
    pub transform: Affine,
}

#[derive(Clone)]
pub struct DrawTextCmd {
    pub rect: Rectangle,
    pub data: Arc<TextRender>,
    pub text_scroll: Option<TextScroll>,
    pub show_cursor: bool,
    pub use_glyph_cache: bool,
    pub transform: Affine,
}

#[derive(Clone)]
pub enum PushLayerCmd {
    BezPath(BezPath, Affine),
    Rect(Rectangle, Affine),
}

#[derive(Clone)]
pub struct FillBezPathCmd {
    pub path: BezPath,
    pub brush: Brush,
    pub transform: Affine,
}

#[derive(Clone)]
pub struct StrokeBezPathCmd {
    pub path: BezPath,
    pub brush: Brush,
    pub thickness: f64,
    pub transform: Affine,
}

#[derive(Clone)]
pub struct DrawBoxShadow {
    pub inset: bool,
    pub offset: Vec2,
    pub outline: BezPath,
    pub path: BezPath,
    pub blur_radius: f64,
    pub color: Color,
    pub border_box: Rectangle,
}

#[derive(Clone)]
pub struct BoxShadowCmd {
    pub box_shadow: DrawBoxShadow,
    pub transform: Affine,
}
