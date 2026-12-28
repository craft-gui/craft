//! An actionable item in a context menu.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use issho::ExpandCollapseState::ExpandCollapseState;
use issho::{AccessEvent, IsshoError, Role};

use craft_renderer::RenderList;

use craft_resource_manager::ResourceManager;

use super::PopupAnchor;
use crate::app::queue_event;
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_container_layout, draw_generic_container, push_child_to_element};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals, WindowType, scrollable};
use crate::events::{ClickEvent, ClickTrigger, Code, Event, EventKind, Key, NamedKey};
use crate::geometry::TrblRectangle;
use crate::layout::GummyTree;
use crate::px;
use crate::style::{AlignItems, Display, FlexDirection};
use crate::text::text_context::TextContext;
use crate::theme::{ColorRole, ShapeRole};

/// A menu item that opens its attached context menu as a submenu on hover or click.
/// Clicking an item without a submenu closes the whole menu unless the default is prevented.
#[derive(Clone)]
pub struct ContextMenuItem {
    pub(crate) inner: Rc<RefCell<ContextMenuItemInner>>,
}

/// Holds a non-owning reference to a [`ContextMenuItem`] element.
#[derive(Clone, Debug)]
pub struct WeakContextMenuItem {
    inner: Weak<RefCell<ContextMenuItemInner>>,
}

impl WeakContextMenuItem {
    /// Attempts to upgrade to a [`ContextMenuItem`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<ContextMenuItem> {
        self.inner.upgrade().map(|inner| ContextMenuItem { inner })
    }
}

#[derive(Clone)]
pub(crate) struct ContextMenuItemInner {
    element_data: ElementData,
}

impl Default for ContextMenuItem {
    fn default() -> Self {
        Self::new()
    }
}

impl Element for ContextMenuItem {}

impl Drop for ContextMenuItemInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl AsElement for ContextMenuItem {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for ContextMenuItemInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for ContextMenuItemInner {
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
        let background = self.element_data.style.background_role;
        if self.is_focused()
            || self
                .element_data
                .context_menu
                .as_ref()
                .is_some_and(|menu| menu.get_parent().is_ok())
        {
            self.element_data.style.background_role = Some(ColorRole::SurfaceContainerHighest);
        }
        draw_generic_container(self, render_list, resource_manager, text_context, scale_factor);
        self.element_data.style.background_role = background;
    }

    fn on_event(&mut self, event: &mut EventKind, _text_context: &mut TextContext) {
        match event {
            EventKind::PointerEnter(_) | EventKind::Click(_) | EventKind::ContextRequested(_) => {
                if self.element_data.context_menu.is_some() {
                    if let EventKind::ContextRequested(request) = event {
                        // Keep the submenu anchored to its row instead of reopening at the pointer.
                        request.prevent_default();
                    }
                    self.open_submenu(matches!(event, EventKind::PointerEnter(_)));
                } else if let Some(window) = self.element_data.window()
                    && window.window_type() == WindowType::Flyout
                {
                    if matches!(event, EventKind::Click(_)) {
                        window.close_popup_chain();
                    } else if matches!(event, EventKind::PointerEnter(_)) {
                        self.focus();
                        window.dismiss_popup();
                    }
                }
            }
            EventKind::KeyDown(key) if self.is_focused() => {
                if key.key == Key::Named(NamedKey::ArrowRight) && self.element_data.context_menu.is_some() {
                    self.open_submenu(false);
                    key.prevent_default();
                } else if !key.repeat && matches!(key.code, Code::Enter | Code::NumpadEnter | Code::Space) {
                    self.queue_click(ClickTrigger::Keyboard {
                        key: key.key.clone(),
                    });
                    key.prevent_default();
                }
            }
            _ => {}
        }
        scrollable::handle_scroll_logic(self, event);
    }

    fn push(&mut self, child: DynElement) {
        push_child_to_element(self, child.inner);
    }

    fn on_access_event(&mut self, event: AccessEvent) -> Result<(), IsshoError> {
        match event {
            AccessEvent::Invoke => self.queue_click(ClickTrigger::Accessibility),
            AccessEvent::Expand => self.open_submenu(false),
            AccessEvent::Collapse => {
                if let Some(menu) = &self.element_data.context_menu
                    && let Some(popup) = menu.inner.borrow().element_data.window()
                    && popup.window_type() == WindowType::Flyout
                {
                    popup.close();
                }
            }
            _ => return self.element_data.on_access_event(event),
        }
        Ok(())
    }
}

impl ContextMenuItemInner {
    fn queue_click(&self, trigger: ClickTrigger) {
        queue_event(EventKind::Click(ClickEvent::new(self.to_dyn_element(), trigger)));
    }

    fn open_submenu(&mut self, hover: bool) {
        let Some(window) = self.element_data.window() else {
            return;
        };
        if window.window_type() != WindowType::Flyout {
            return;
        }
        let Some(menu) = self.element_data.context_menu.clone() else {
            return;
        };
        if menu.get_parent().is_err() {
            self.focus();
            let bounds = self.get_computed_box_transformed().border_rectangle();
            let trigger = self
                .element_data
                .access_key
                .expect("menu item has no accessibility node");
            menu.show_in(&window, PopupAnchor::RightOf { bounds, trigger }, !hover);
            self.element_data
                .access_tree
                .set_expanded(trigger, ExpandCollapseState::Expanded);
        } else if !hover && self.is_focused() {
            self.unfocus();
            let popup = menu.inner.borrow().element_data.window();
            if let Some(popup) = popup
                && popup.window_type() == WindowType::Flyout
            {
                popup.activate_popup();
            }
        }
    }
}

impl ContextMenuItem {
    /// Creates a new [`WeakContextMenuItem`] reference to this element.
    pub fn downgrade(&self) -> WeakContextMenuItem {
        WeakContextMenuItem {
            inner: Rc::downgrade(&self.inner),
        }
    }

    /// Creates an empty block container.
    pub fn new() -> Self {
        Self::with_layout(None)
    }

    /// Creates a flex container that arranges children horizontally.
    pub fn row() -> Self {
        Self::with_layout(Some(FlexDirection::Row))
    }

    /// Creates a flex container that arranges children vertically.
    pub fn column() -> Self {
        Self::with_layout(Some(FlexDirection::Column))
    }

    fn with_layout(flex_direction: Option<FlexDirection>) -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<ContextMenuItemInner>>| {
            let mut element_data = ElementData::new(me.clone(), true);
            if let Some(direction) = flex_direction {
                element_data.style.set_display(Display::Flex);
                element_data.style.set_flex_direction(direction);
            } else {
                element_data.style.set_display(Display::Block);
            }
            let style = &mut element_data.style;
            style.set_height(px(40));
            style.set_align_items(AlignItems::Center);
            style.set_padding(TrblRectangle::new(px(0), px(12), px(0), px(12)));
            style.set_gap([px(12), px(0)]);
            style.shape_role = Some(ShapeRole::Small);
            element_data.create_layout_node(None);
            element_data.set_accessibility_role(Role::MenuItem);
            RefCell::new(ContextMenuItemInner { element_data })
        });
        Self { inner }
    }
}
