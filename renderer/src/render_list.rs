use std::sync::Arc;

use craft_primitives::brush::Brush;
use craft_primitives::geometry::{Affine, BezPath, Circle, Point, Rectangle, Shape};

use craft_resource_manager::ResourceId;
#[cfg(feature = "video")]
use craft_resource_manager::image::ImageResource;

#[cfg(feature = "video")]
use crate::render_command::DrawImageFrameCmd;

use crate::render_command::{BoxShadowCmd, DrawBoxShadow, DrawCircleCmd, DrawCircleOutlineCmd, DrawImageCmd, DrawRectCmd, DrawRectOutlineCmd, DrawTextCmd, DrawTextureCmd, FillBezPathCmd, PushLayerCmd, StrokeBezPathCmd};
use crate::text_renderer_data::{TextRender, TextScroll};
use crate::{HitTestTargets, RenderCommand, RendererProxy, TargetItem, TextureHandle};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RenderLayer {
    Normal,
    Overlay,
    Popup,
}

impl RenderLayer {
    pub const COUNT: usize = Self::Popup as usize + 1;
}

pub struct RenderList {
    renderer: RendererProxy,
    redraw_requested: bool,
    active_layer: RenderLayer,
    commands: [Vec<RenderCommand>; RenderLayer::COUNT],
    pub targets: HitTestTargets,
    pub cull: Option<Rectangle>,
    pub transform: Affine,
    /// Effective world-space clip while the render list is being built.
    pub(crate) current_clip: Option<Rectangle>,
    pub(crate) clip_stack: Vec<Option<Rectangle>>,
    overlay_stack: Vec<(RenderLayer, Option<Rectangle>)>,
}

impl Default for RenderList {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderList {
    pub fn new() -> Self {
        Self {
            renderer: RendererProxy::default(),
            redraw_requested: false,
            active_layer: RenderLayer::Normal,
            targets: HitTestTargets::default(),
            commands: Default::default(),
            cull: None,
            transform: Affine::IDENTITY,
            current_clip: None,
            clip_stack: Vec::new(),
            overlay_stack: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.redraw_requested = false;
        self.targets.clear();
        for commands in &mut self.commands {
            commands.clear();
        }
        self.active_layer = RenderLayer::Normal;
        self.transform = Affine::IDENTITY;
        self.clip_stack.clear();
        self.overlay_stack.clear();
        self.current_clip = self.cull;
    }

    pub fn renderer(&self) -> &RendererProxy {
        &self.renderer
    }
    
    /// Sets which render proxy to use.
    pub fn set_renderer(&mut self, renderer: RendererProxy) {
        assert!(self.commands.iter().all(Vec::is_empty));
        self.renderer = renderer;
    }
    
    pub fn request_redraw(&mut self) {
        self.redraw_requested = true;
    }

    pub fn redraw_requested(&self) -> bool {
        self.redraw_requested
    }

    #[inline(always)]
    pub fn set_transform(&mut self, transform: Affine) {
        self.transform = transform;
    }

    #[inline(always)]
    pub fn get_transform(&self) -> Affine {
        self.transform
    }

    /// Returns the effective world-space clip while building the render list.
    #[inline(always)]
    pub fn get_clip(&self) -> Option<Rectangle> {
        self.current_clip
    }

    /// Tests a physical rectangle in the current local coordinate system against the window.
    #[inline(always)]
    pub fn culls_rect(&self, rect: Rectangle) -> bool {
        let Some(window) = self.cull else { return false };
        let bounds = self.transform.transform_rect_bbox(rect.to_kurbo());
        !bounds.overlaps(window.to_kurbo())
    }

    pub fn draw_circle(&mut self, circle: Circle, brush: Brush) {
        let transform = self.get_transform();
        if self.culls_rect(circle.bounding_box()) {
            return;
        }

        self.record(RenderCommand::DrawCircle(DrawCircleCmd {
            circle,
            brush,
            transform,
        }));
    }

    pub fn draw_circle_outline(&mut self, circle: Circle, outline_brush: Brush, thickness: f32) {
        let transform = self.get_transform();
        if self.culls_rect(circle.bounding_box()) {
            return;
        }

        self.record(RenderCommand::DrawCircleOutline(DrawCircleOutlineCmd {
            circle,
            outline_brush,
            thickness,
            transform,
        }));
    }

    #[inline(always)]
    pub fn draw_rect(&mut self, rect: Rectangle, brush: Brush) {
        let transform = self.get_transform();
        if self.culls_rect(rect) {
            return;
        }

        self.record(RenderCommand::DrawRect(DrawRectCmd {
            rect,
            brush,
            transform,
        }));
    }

    #[inline(always)]
    pub fn push_hit_testable(&mut self, id: u64, bounding_box: Rectangle) {
        let transform = self.get_transform();
        if self.culls_rect(bounding_box) {
            return;
        }

        let mut bounding_box = Rectangle::from_kurbo(transform.transform_rect_bbox(bounding_box.to_kurbo()));
        if let Some(clip) = self.get_clip() {
            let Some(clipped) = bounding_box.intersection(&clip) else {
                return;
            };
            bounding_box = clipped;
        }

        self.targets.push(self.active_layer, TargetItem::new(id, bounding_box));
    }

    #[inline(always)]
    pub fn draw_rect_outline(&mut self, rect: Rectangle, outline_brush: Brush, thickness: f64) {
        let transform = self.get_transform();
        if let Some(window) = self.cull {
            let half_width = thickness * 0.5;
            let bounds = rect.to_kurbo().inflate(half_width, half_width);
            if !transform.transform_rect_bbox(bounds).overlaps(window.to_kurbo()) {
                return;
            }
        }

        self.record(RenderCommand::DrawRectOutline(DrawRectOutlineCmd {
            rect,
            outline_brush,
            thickness,
            transform,
        }));
    }

    #[inline(always)]
    pub fn fill_bez_path(&mut self, path: BezPath, brush: Brush) {
        let transform = self.get_transform();
        if should_cull_bez_path(&transform, &path, self.cull.as_ref()) {
            return;
        }

        self.record(RenderCommand::FillBezPath(FillBezPathCmd {
            path,
            brush,
            transform,
        }));
    }

    #[inline(always)]
    pub fn stroke_bez_path(&mut self, path: BezPath, brush: Brush, thickness: f64) {
        let transform = self.get_transform();
        if should_cull_bez_path(&transform, &path, self.cull.as_ref()) {
            return;
        }

        self.record(RenderCommand::StrokeBezPath(StrokeBezPathCmd {
            path,
            brush,
            thickness,
            transform,
        }));
    }

    #[inline(always)]
    pub fn draw_text(
        &mut self,
        data: &Arc<TextRender>,
        rect: Rectangle,
        text_scroll: Option<TextScroll>,
        show_cursor: bool,
        use_glyph_cache: bool,
    ) {
        self.draw_text_at(data, rect, rect.position(), text_scroll, show_cursor, use_glyph_cache);
    }

    pub fn draw_text_at(
        &mut self,
        data: &Arc<TextRender>,
        viewport: Rectangle,
        origin: Point,
        text_scroll: Option<TextScroll>,
        show_cursor: bool,
        use_glyph_cache: bool,
    ) {
        let transform = self.get_transform();
        if self.culls_rect(viewport) {
            return;
        }

        let mut rect = viewport;
        rect.set_x(origin.x as f32);
        rect.set_y(origin.y as f32);
        self.record(RenderCommand::DrawText(DrawTextCmd {
            rect,
            data: Arc::clone(data),
            text_scroll,
            show_cursor,
            use_glyph_cache,
            transform,
        }));
    }

    #[inline(always)]
    pub fn draw_image(&mut self, rect: Rectangle, resource_id: ResourceId) {
        let transform = self.get_transform();
        if self.culls_rect(rect) {
            return;
        }

        self.record(RenderCommand::DrawImage(DrawImageCmd {
            rect,
            resource_id,
            transform,
        }));
    }
    
    pub fn draw_texture(&mut self, texture: &TextureHandle, destination: Rectangle) {
        self.record_texture(texture, destination, None);
    }
    
    pub fn draw_texture_region(&mut self, texture: &TextureHandle, source: Rectangle, destination: Rectangle) {
        if !(source.x() >= 0.0
            && source.y() >= 0.0
            && source.right() > source.left()
            && source.bottom() > source.top()
            && source.right() <= texture.width() as f32
            && source.bottom() <= texture.height() as f32)
        {
            return;
        }
        self.record_texture(texture, destination, Some(source));
    }

    fn record_texture(&mut self, texture: &TextureHandle, rect: Rectangle, source: Option<Rectangle>) {
        if !self.renderer.owns(texture) || rect.width() == 0.0 || rect.height() == 0.0 || self.culls_rect(rect) {
            return;
        }
        self.record(RenderCommand::DrawTexture(DrawTextureCmd {
            texture: texture.clone(),
            rect,
            source,
            transform: self.get_transform(),
        }));
    }

    #[cfg(feature = "video")]
    pub fn draw_image_frame(&mut self, rect: Rectangle, image: &Arc<ImageResource>) {
        let transform = self.get_transform();
        if self.culls_rect(rect) {
            return;
        }

        self.record(RenderCommand::DrawImageFrame(DrawImageFrameCmd {
            rect,
            image: Arc::clone(image),
            transform,
        }));
    }

    #[inline(always)]
    pub fn push_layer(&mut self, rect: Rectangle) {
        let transform = self.get_transform();
        let world_rect = Rectangle::from_kurbo(transform.transform_rect_bbox(rect.to_kurbo()));
        let previous_clip = self.current_clip;
        let next_clip = match previous_clip {
            Some(clip) => Some(clip.intersection(&world_rect).unwrap_or_default()),
            None => Some(world_rect),
        };
        self.clip_stack.push(previous_clip);
        self.current_clip = next_clip;

        self.record(RenderCommand::PushLayer(PushLayerCmd::Rect(rect, transform)));
    }

    pub fn push_layer_with_bez_path(&mut self, path: BezPath) {
        let transform = self.get_transform();
        let world_rect = Rectangle::from_kurbo(transform.transform_rect_bbox(path.bounding_box()));
        let previous_clip = self.current_clip;
        let next_clip = match previous_clip {
            Some(clip) => Some(clip.intersection(&world_rect).unwrap_or_default()),
            None => Some(world_rect),
        };
        self.clip_stack.push(previous_clip);
        self.current_clip = next_clip;

        self.record(RenderCommand::PushLayer(PushLayerCmd::BezPath(path, transform)));
    }

    #[inline(always)]
    pub fn pop_layer(&mut self) {
        self.current_clip = self.clip_stack.pop().expect("renderer layer stack underflow");
        self.record(RenderCommand::PopLayer);
    }

    pub fn start_overlay(&mut self) {
        self.start_overlay_layer(RenderLayer::Overlay);
    }

    /// Popups are above overlays.
    pub fn start_popup(&mut self) {
        self.start_overlay_layer(RenderLayer::Popup);
    }
    
    pub fn clip_for_layer(&self, layer: RenderLayer) -> Option<Rectangle> {
        if layer > self.active_layer {
            self.cull
        } else {
            self.current_clip
        }
    }

    fn start_overlay_layer(&mut self, layer: RenderLayer) {
        self.overlay_stack.push((self.active_layer, self.current_clip));
        self.current_clip = self.clip_for_layer(layer);
        self.active_layer = self.active_layer.max(layer);
    }
    
    pub fn end_overlay(&mut self) {
        (self.active_layer, self.current_clip) = self.overlay_stack.pop().expect("renderer overlay stack underflow");
    }

    #[inline(always)]
    pub fn draw_outset_box_shadow(&mut self, box_shadow: DrawBoxShadow) {
        let transform = self.get_transform();

        self.record(RenderCommand::BoxShadowCmd(BoxShadowCmd {
            box_shadow,
            transform,
        }));
    }

    pub fn set_cull(&mut self, cull: Option<Rectangle>) {
        self.cull = cull;
        if self.clip_stack.is_empty() {
            self.current_clip = cull;
        }
    }

    fn record(&mut self, command: RenderCommand) {
        self.commands[self.active_layer as usize].push(command);
    }

    /// Visits normal content, overlays, and popups in paint order.
    pub fn commands(&self) -> impl Iterator<Item = &RenderCommand> {
        self.commands.iter().flatten()
    }
}

#[inline(always)]
fn should_cull_bez_path(transform: &Affine, path: &BezPath, cull: Option<&Rectangle>) -> bool {
    if let Some(cull) = cull {
        let bb = path.bounding_box();
        let bb_transformed = transform.transform_rect_bbox(bb);

        if !bb_transformed.overlaps(cull.to_kurbo()) {
            return true;
        }
    }

    false
}
