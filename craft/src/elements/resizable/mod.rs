pub use handle::{ResizableHandle, WeakResizableHandle};
pub use panel::{ResizablePanel, WeakResizablePanel};

use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use craft_renderer::RenderList;

use craft_resource_manager::ResourceManager;

use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_container_layout, draw_generic_container, push_child_to_element};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals};
use crate::geometry::Size;
use crate::layout::GummyTree;
use crate::style::{Display, FlexDirection};
use crate::text::text_context::TextContext;

mod handle;
mod panel;

use handle::ResizableHandleInner;
use panel::ResizablePanelInner;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum ResizableDirection {
    #[default]
    Horizontal,
    Vertical,
}

impl ResizableDirection {
    fn length(self, size: Size<f32>) -> f32 {
        match self {
            Self::Horizontal => size.width,
            Self::Vertical => size.height,
        }
    }

    fn layout_direction(self) -> FlexDirection {
        match self {
            Self::Horizontal => FlexDirection::Row,
            Self::Vertical => FlexDirection::Column,
        }
    }
}

#[derive(Clone)]
pub struct Resizable {
    pub(crate) inner: Rc<RefCell<ResizableInner>>,
}

#[derive(Clone, Debug)]
pub struct WeakResizable {
    inner: Weak<RefCell<ResizableInner>>,
}

impl WeakResizable {
    pub fn upgrade(&self) -> Option<Resizable> {
        self.inner.upgrade().map(|inner| Resizable { inner })
    }
}

#[derive(Clone)]
pub(crate) struct ResizableInner {
    element_data: ElementData,
    direction: ResizableDirection,
}

impl Default for Resizable {
    fn default() -> Self {
        Self::new()
    }
}

impl Element for Resizable {}

impl Drop for ResizableInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl AsElement for Resizable {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for ResizableInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for ResizableInner {
    fn deep_clone(&self) -> DynElement {
        DynElement::new(clone_element::<Self, _>(self, |_, _| None))
    }

    fn apply_layout(
        &mut self,
        gummy_tree: &mut GummyTree,
        z_index: &mut u32,
        _text_context: &mut TextContext,
        scale_factor: f64,
    ) {
        apply_generic_container_layout(self, gummy_tree, z_index, scale_factor);
    }

    fn draw(
        &mut self,
        render_list: &mut RenderList,
        resource_manager: Arc<ResourceManager>,
        scale_factor: f64,
        text_context: &mut TextContext,
    ) {
        draw_generic_container(self, render_list, resource_manager, text_context, scale_factor);
    }

    fn draw_children(
        &mut self,
        list: &mut RenderList,
        resources: Arc<ResourceManager>,
        scale: f64,
        text: &mut TextContext,
    ) {
        for child in &self.element_data.children {
            let mut child = child.inner.borrow_mut();
            if !(&*child as &dyn Any).is::<ResizableHandleInner>() {
                child.draw_transformed(list, resources.clone(), scale, text);
            }
        }
        for (index, child) in self.element_data.children.iter().enumerate() {
            let mut child = child.inner.borrow_mut();
            if let Some(handle) = (&mut *child as &mut dyn Any).downcast_mut::<ResizableHandleInner>() {
                handle.update_range(self, index);
                handle.draw_transformed(list, resources.clone(), scale, text);
            }
        }
    }

    fn should_start_new_layer(&self) -> bool {
        true
    }

    fn set_flex_direction(&mut self, _: FlexDirection) {}

    fn push(&mut self, child: DynElement) {
        child.with(|element| {
            let element = element as &dyn Any;
            assert!(
                element.is::<ResizablePanelInner>() || element.is::<ResizableHandleInner>(),
                "Resizable only accepts ResizablePanel and ResizableHandle as direct children"
            );
        });
        push_child_to_element(self, child.inner);
    }
}

impl Resizable {
    pub fn downgrade(&self) -> WeakResizable {
        WeakResizable {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn new() -> Self {
        Self::row()
    }

    pub fn row() -> Self {
        Self::with_layout(ResizableDirection::Horizontal)
    }

    pub fn column() -> Self {
        Self::with_layout(ResizableDirection::Vertical)
    }

    pub fn set_direction(&self, direction: ResizableDirection) {
        let mut inner = self.inner.borrow_mut();
        if inner.direction != direction {
            inner.direction = direction;
            inner.style_mut().set_flex_direction(direction.layout_direction());
            inner.update_gummy_style();
        }
    }

    pub fn get_direction(&self) -> ResizableDirection {
        self.inner.borrow().direction
    }

    fn with_layout(direction: ResizableDirection) -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<ResizableInner>>| {
            let mut element_data = ElementData::new(me.clone(), false);
            element_data.set_accessibility_role(issho::Role::Group);
            element_data.style.set_display(Display::Flex);
            element_data.style.set_flex_direction(direction.layout_direction());
            element_data.create_layout_node(None);
            RefCell::new(ResizableInner {
                element_data,
                direction,
            })
        });
        Self { inner }
    }
}
