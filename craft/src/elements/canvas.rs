use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use craft_primitives::geometry::{Affine, Rectangle};
use craft_resource_manager::ResourceManager;
use craft_resource_manager::resource_type::ResourceType;

use crate::app::PENDING_RESOURCES;
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::apply_generic_leaf_layout;
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals};
use crate::layout::GummyTree;
use crate::text::text_context::TextContext;
use crate::{Brush, ImageResource, RenderList, ResourceId, TextureHandle};

#[derive(Clone)]
pub struct Canvas {
    inner: Rc<RefCell<CanvasInner>>,
}

#[derive(Clone, Debug)]
pub struct WeakCanvas {
    inner: Weak<RefCell<CanvasInner>>,
}

impl WeakCanvas {
    pub fn upgrade(&self) -> Option<Canvas> {
        self.inner.upgrade().map(|inner| Canvas { inner })
    }
}

#[derive(Clone)]
enum Draw {
    Rect(Rectangle, Brush),
    Image(Rectangle, ResourceId),
    Sprite {
        source: Rectangle,
        destination: Rectangle,
    },
}

#[derive(Clone)]
struct CanvasInner {
    data: ElementData,
    draws: Vec<Draw>,
    spritesheet: Option<Arc<ImageResource>>,
    texture: Option<TextureHandle>,
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas {
    pub fn new() -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<CanvasInner>>| {
            RefCell::new(CanvasInner {
                data: ElementData::new(me.clone(), false),
                draws: Vec::new(),
                spritesheet: None,
                texture: None,
            })
        });
        inner.borrow_mut().data.create_layout_node(None);
        inner.borrow_mut().data.set_accessibility_role(issho::Role::Image);
        Self { inner }
    }

    pub fn downgrade(&self) -> WeakCanvas {
        WeakCanvas {
            inner: Rc::downgrade(&self.inner),
        }
    }
    
    pub fn clear(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.draws.clear();
        inner.request_window_redraw();
    }

    pub fn draw_rect(&self, rect: Rectangle, brush: Brush) {
        self.record(Draw::Rect(rect, brush));
    }

    pub fn draw_image(&self, rect: Rectangle, image: ResourceId) {
        PENDING_RESOURCES.with_borrow_mut(|pending| pending.push_back((image.clone(), ResourceType::Image)));
        self.record(Draw::Image(rect, image));
    }
    
    pub fn set_spritesheet(&self, image: Arc<ImageResource>) {
        let mut inner = self.inner.borrow_mut();
        if inner
            .spritesheet
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &image))
        {
            return;
        }
        inner.spritesheet = Some(image);
        inner.texture = None;
        inner.request_window_redraw();
    }
    
    pub fn draw_sprite(&self, source: Rectangle, destination: Rectangle) {
        self.record(Draw::Sprite {
            source,
            destination,
        });
    }

    fn record(&self, draw: Draw) {
        let mut inner = self.inner.borrow_mut();
        inner.draws.push(draw);
        inner.request_window_redraw();
    }
}

impl Element for Canvas {}

impl AsElement for Canvas {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for CanvasInner {
    fn element_data(&self) -> &ElementData {
        &self.data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.data
    }
}

impl Drop for CanvasInner {
    fn drop(&mut self) {
        ElementInternals::drop(self);
    }
}

impl ElementInternals for CanvasInner {
    fn deep_clone(&self) -> DynElement {
        DynElement::new(clone_element::<Self, _>(self, |_, _| None))
    }

    fn apply_layout(&mut self, tree: &mut GummyTree, order: &mut u32, _: &mut TextContext, scale: f64) {
        apply_generic_leaf_layout(self, tree, order, scale);
    }

    fn draw(&mut self, list: &mut RenderList, _: Arc<ResourceManager>, scale: f64, _: &mut TextContext) {
        if !self.is_visible() {
            return;
        }
        self.maybe_start_overlay(list);
        self.add_hit_testable(list, true, scale);
        self.draw_borders(list, scale);
        let content = self.data.layout.local_box().content_rectangle().scale(scale);
        if !self.draws.is_empty() && content.width() > 0.0 && content.height() > 0.0 && !list.culls_rect(content) {
            if let Some(sheet) = &self.spritesheet
                && self
                    .texture
                    .as_ref()
                    .is_none_or(|texture| !list.renderer().owns(texture))
                && self.draws.iter().any(|draw| matches!(draw, Draw::Sprite { .. }))
            {
                self.texture = list.renderer().create_texture_from_image(sheet.clone()).ok();
            }
            let parent = list.get_transform();
            list.push_layer(content);
            list.set_transform(parent * Affine::translate((content.x() as f64, content.y() as f64)));
            for draw in &self.draws {
                match draw {
                    Draw::Rect(rect, brush) => list.draw_rect(rect.scale(scale), brush.clone()),
                    Draw::Image(rect, image) => list.draw_image(rect.scale(scale), image.clone()),
                    Draw::Sprite {
                        source,
                        destination,
                    } => {
                        if let Some(texture) = &self.texture {
                            list.draw_texture_region(texture, *source, destination.scale(scale));
                        }
                    }
                }
            }
            list.set_transform(parent);
            list.pop_layer();
        }
        self.maybe_end_overlay(list);
    }
}
