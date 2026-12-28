use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use craft_renderer::RenderList;
use craft_resource_manager::ResourceManager;

use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_container_layout, draw_generic_container, push_child_to_element};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals, scrollable};
use crate::events::EventKind;
use crate::layout::GummyTree;
use crate::px;
use crate::style::{BoxSizing, Display, Unit};
use crate::text::text_context::TextContext;

use super::ResizableDirection;

const AUTO_GROW: f32 = 1.0 / f32::EPSILON;

#[derive(Clone)]
pub struct ResizablePanel {
    inner: Rc<RefCell<ResizablePanelInner>>,
}

#[derive(Clone, Debug)]
pub struct WeakResizablePanel {
    inner: Weak<RefCell<ResizablePanelInner>>,
}

impl WeakResizablePanel {
    pub fn upgrade(&self) -> Option<ResizablePanel> {
        self.inner.upgrade().map(|inner| ResizablePanel { inner })
    }
}

#[derive(Clone)]
pub(super) struct ResizablePanelInner {
    data: ElementData,
    default_size: Unit,
    pending_resize: Option<(ResizableDirection, f32)>,
}

impl Default for ResizablePanel {
    fn default() -> Self {
        Self::new()
    }
}

impl ResizablePanel {
    pub fn new() -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<ResizablePanelInner>>| {
            let mut data = ElementData::new(me.clone(), true);
            data.style.set_display(Display::Flex);
            data.style.set_flex_basis(px(0));
            data.style.set_flex_grow(AUTO_GROW);
            data.style.set_min_width(px(0));
            data.style.set_min_height(px(0));
            data.create_layout_node(None);
            RefCell::new(ResizablePanelInner {
                data,
                default_size: Unit::Auto,
                pending_resize: None,
            })
        });
        Self { inner }
    }

    pub fn downgrade(&self) -> WeakResizablePanel {
        WeakResizablePanel {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn set_default_size(&self, size: Unit) {
        let mut panel = self.inner.borrow_mut();
        panel.default_size = size;
        panel.pending_resize = None;
        let style = panel.style_mut();
        style.set_flex_basis(if size.is_auto() { px(0) } else { size });
        style.set_flex_grow(if size.is_auto() { AUTO_GROW } else { 1.0 });
        style.set_flex_shrink(1.0);
        panel.update_gummy_style();
    }

    pub fn get_default_size(&self) -> Unit {
        self.inner.borrow().default_size
    }
}

impl Element for ResizablePanel {}

impl AsElement for ResizablePanel {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl Drop for ResizablePanelInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl crate::elements::ElementData for ResizablePanelInner {
    fn element_data(&self) -> &ElementData {
        &self.data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.data
    }
}

impl ResizablePanelInner {
    pub(super) fn content_length(&self, direction: ResizableDirection) -> f32 {
        direction.length(self.computed_box().content_rectangle_size()).max(0.0)
    }

    pub(super) fn resize(&mut self, direction: ResizableDirection, requested: Option<f32>, average: f32) {
        let content = self.content_length(direction);
        let inset = match self.style().get_box_sizing() {
            BoxSizing::BorderBox => direction.length(self.computed_box().size()) - content,
            BoxSizing::ContentBox => 0.0,
        };
        let flexible = if requested.is_some() { 1.0 } else { 0.0 };
        self.pending_resize = Some((direction, average));
        let style = self.style_mut();
        style.set_flex_basis(px(requested.unwrap_or(content) + inset));
        style.set_flex_grow(flexible);
        style.set_flex_shrink(flexible);
        self.update_gummy_style();
    }
}

impl ElementInternals for ResizablePanelInner {
    fn deep_clone(&self) -> DynElement {
        DynElement::new(clone_element::<Self, _>(self, |_, _| None))
    }

    fn apply_layout(&mut self, tree: &mut GummyTree, order: &mut u32, _: &mut TextContext, scale: f64) {
        apply_generic_container_layout(self, tree, order, scale);
        if let Some((direction, average)) = self.pending_resize.take() {
            let length = self.content_length(direction);
            let style = self.style_mut();
            style.set_flex_basis(px(0));
            style.set_flex_grow(AUTO_GROW * (length / average));
            style.set_flex_shrink(1.0);
            self.apply_style_to_layout_node_if_dirty(tree);
        }
    }

    fn draw(&mut self, list: &mut RenderList, resources: Arc<ResourceManager>, scale: f64, text: &mut TextContext) {
        draw_generic_container(self, list, resources, text, scale);
    }

    fn should_start_new_layer(&self) -> bool {
        true
    }

    fn on_event(&mut self, event: &mut EventKind, _: &mut TextContext) {
        scrollable::handle_scroll_logic(self, event);
    }

    fn push(&mut self, child: DynElement) {
        push_child_to_element(self, child.inner);
    }
}
