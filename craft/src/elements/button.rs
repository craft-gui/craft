//! Stores one or more elements.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use issho::{AccessEvent, IsshoError, Role, SelectionData};

use craft_renderer::RenderList;

use craft_resource_manager::ResourceManager;

use winit::keyboard::KeyCode;

use crate::app::queue_event;
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_container_layout, draw_generic_container, push_child_to_element};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals};
use crate::events::{ClickEvent, ClickTrigger, EventKind};
use crate::layout::GummyTree;
use crate::fit_content;
use crate::text::text_context::TextContext;
use crate::theme::{ColorRole, ShapeRole, TypographyRole};
use crate::{geometry::TrblRectangle, px};

#[derive(Clone)]
pub struct Button {
    pub(crate) inner: Rc<RefCell<ButtonInner>>,
}

/// Holds a non-owning reference to a [`Button`] element.
#[derive(Clone, Debug)]
pub struct WeakButton {
    inner: Weak<RefCell<ButtonInner>>,
}

impl WeakButton {
    /// Attempts to upgrade to a [`Button`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<Button> {
        self.inner.upgrade().map(|inner| Button { inner })
    }
}

/// Stores one or more elements.
///
/// If overflow is set to scroll, it will become scrollable.
#[derive(Clone)]
pub(crate) struct ButtonInner {
    element_data: ElementData,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ButtonState {
    Default,
    Hovered,
    Pressed,
    Focused,
}

impl Default for Button {
    fn default() -> Self {
        Self::new()
    }
}

impl Element for Button {}

impl Drop for ButtonInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl AsElement for Button {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for ButtonInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for ButtonInner {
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

    fn on_event(&mut self, event: &mut EventKind, _text_context: &mut TextContext) {
        if let EventKind::Click(_) = event {
            self.focus();
        } else if self.is_focused()
            && let EventKind::KeyDown(keyboard_event) = event
            && !keyboard_event.repeat
            && matches!(
                keyboard_event.code,
                KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space
            )
        {
            let Some(target) = self.element_data.me.upgrade() else {
                return;
            };
            queue_event(EventKind::Click(ClickEvent::new(
                DynElement::new(target),
                ClickTrigger::Keyboard {
                    key: keyboard_event.key.clone(),
                },
            )));
        }
    }

    fn push(&mut self, child: DynElement) {
        push_child_to_element(self, child.inner);
    }

    fn on_access_event(&mut self, event: AccessEvent) -> Result<(), IsshoError> {
        let data = &self.element_data;
        let key = data.access_key.expect("button has no accessibility node");
        let node = data
            .access_tree
            .get_node(key)
            .ok_or(IsshoError::MissingAccessNode(key))?;
        let activate = match event {
            AccessEvent::Invoke => true,
            AccessEvent::Select | AccessEvent::AddToSelection => matches!(
                node.selection_data(),
                Some(SelectionData::SelectionGroupItem(item)) if !item.is_selected
            ),
            _ => return data.on_access_event(event),
        };
        if node.enabled() && activate {
            let target = data.me.upgrade().ok_or(IsshoError::MissingAccessNode(key))?;
            queue_event(EventKind::Click(ClickEvent::new(
                DynElement::new(target),
                ClickTrigger::Accessibility,
            )));
        }
        Ok(())
    }
}

impl Button {
    /// Creates a new [`WeakButton`] reference to this element.
    pub fn downgrade(&self) -> WeakButton {
        WeakButton {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn new() -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<ButtonInner>>| {
            RefCell::new(ButtonInner {
                element_data: ElementData::new(me.clone(), true),
            })
        });
        let mut inner_mut = inner.borrow_mut();
        inner_mut.element_data.style.set_width(fit_content());
        inner_mut.element_data.style.background_role = Some(ColorRole::Primary);
        inner_mut.element_data.style.shape_role = Some(ShapeRole::Large);
        inner_mut.element_data.style.themed_padding = Some(TrblRectangle::new(px(10), px(24), px(10), px(24)));
        inner_mut.element_data.theme.typography = Some(TypographyRole::LabelLarge);
        inner_mut.element_data.create_layout_node(None);
        inner_mut.element_data.set_accessibility_role(Role::Button);
        drop(inner_mut);
        Self { inner }
    }
}
