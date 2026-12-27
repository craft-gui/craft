//! Context menus displayed in native popup windows.

pub use item::{ContextMenuItem, WeakContextMenuItem};

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gummy::AvailableSpace;
use issho::Role;

use craft_renderer::RenderList;

use craft_resource_manager::ResourceManager;

use crate::app::{App, GUMMY_TREE};
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_container_layout, draw_generic_container, push_child_to_element};
use crate::elements::traits::clone_element;
use crate::elements::window::{PopupAnchor, PopupContent};
use crate::elements::{AsElement, DynElement, Element, ElementInternals, Window, scrollable};
use crate::events::{Event, EventKind, Key, NamedKey};
use crate::geometry::{Point, Size, TrblRectangle};
use crate::layout::GummyTree;
use crate::px;
use crate::style::{Display, FlexDirection};
use crate::text::text_context::TextContext;
use crate::theme::ColorRole;

mod item;

/// A menu shown at the pointer when its host receives a context request.
/// Attach it with [`Element::set_context_menu`] or open it directly with [`ContextMenu::show`].
#[derive(Clone)]
pub struct ContextMenu {
    pub(crate) inner: Rc<RefCell<ContextMenuInner>>,
}

impl From<&ContextMenu> for Option<ContextMenu> {
    fn from(menu: &ContextMenu) -> Self {
        Some(menu.clone())
    }
}

/// Holds a non-owning reference to a [`ContextMenu`] element.
#[derive(Clone, Debug)]
pub struct WeakContextMenu {
    inner: Weak<RefCell<ContextMenuInner>>,
}

impl WeakContextMenu {
    /// Attempts to upgrade to a [`ContextMenu`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<ContextMenu> {
        self.inner.upgrade().map(|inner| ContextMenu { inner })
    }
}

#[derive(Clone)]
pub(crate) struct ContextMenuInner {
    element_data: ElementData,
}

impl Default for ContextMenu {
    fn default() -> Self {
        Self::new()
    }
}

impl Element for ContextMenu {}

impl Drop for ContextMenuInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl AsElement for ContextMenu {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for ContextMenuInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for ContextMenuInner {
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
        if let EventKind::KeyDown(key) = event
            && let Key::Named(mut action) = key.key
            && let Some(window) = menu_window(&self.element_data)
        {
            // A non-activating submenu can receive keys through its parent's native window.
            if action == NamedKey::Tab {
                action = if key.modifiers.shift_key() {
                    NamedKey::ArrowUp
                } else {
                    NamedKey::ArrowDown
                };
            }
            match action {
                NamedKey::Escape | NamedKey::ArrowLeft => {
                    if !ContextMenu::dismiss(&window)
                        && (action == NamedKey::Escape || window.inner.borrow().parent_menu_window().is_some())
                    {
                        window.close();
                    }
                }
                NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Home | NamedKey::End => {
                    ContextMenu::dismiss(&window);
                    self.focus_item(action);
                }
                _ => return,
            }
            key.prevent_default();
        }
        scrollable::handle_scroll_logic(self, event);
    }

    fn push(&mut self, child: DynElement) {
        push_child_to_element(self, child.inner);
    }
}

impl ContextMenuInner {
    fn focus_item(&mut self, action: NamedKey) {
        let items: Vec<_> = self
            .element_data
            .children
            .iter()
            .filter(|item| {
                let item = item.borrow();
                item.is_visible() && !item.element_data().accessibility_hidden && item.is_keyboard_focusable()
            })
            .collect();
        let len = items.len();
        if len == 0 {
            // Keep Escape working even for an empty menu.
            self.focus();
            return;
        }
        let current = items.iter().position(|item| item.is_focused());
        let index = match action {
            NamedKey::ArrowDown => current.map_or(0, |i| (i + 1) % len),
            NamedKey::ArrowUp => current.map_or(len - 1, |i| (i + len - 1) % len),
            NamedKey::End => len - 1,
            _ => 0,
        };
        let target = items[index].clone();
        // A menu that was empty when it opened can gain its first item later.
        if self.is_focused() {
            self.unfocus();
        }
        target.focus_element();
    }
}

fn menu_window(data: &ElementData) -> Option<Window> {
    let inner = data.window.as_ref()?.upgrade()?;
    inner.borrow().popup_menu()?;
    Some(Window { inner })
}

impl ContextMenu {
    pub(super) fn notify_visibility_changed(&self, visible: bool) {
        let menu = self.inner.borrow();
        let data = &menu.element_data;
        if let Some(key) = data.access_key {
            data.access_tree.notify_menu_visibility_changed(key, visible);
        }
    }

    pub(super) fn focus_first_item(&self) {
        self.inner.borrow_mut().focus_item(NamedKey::Home);
    }

    /// Opens the menu at the host's top-left corner, or at a position in logical
    /// pixels relative to the host window's content area. The host must be in a window.
    pub fn show(&self, host: &impl Element, position: Option<Point>) {
        let Some(inner) = host.with(|host| host.element_data().window.as_ref().and_then(Weak::upgrade)) else {
            return;
        };
        let position = position.unwrap_or_else(|| host.get_computed_box_transformed().position);
        self.show_in(&Window { inner }, PopupAnchor::Point(position));
    }

    fn show_in(&self, owner: &Window, anchor: PopupAnchor) {
        Self::dismiss(owner);
        if self.get_parent().is_ok() {
            return;
        }
        let popup = Window::popup(owner, anchor, PopupContent::ContextMenu(self.clone()));
        owner.inner.borrow_mut().active_menu = Some(popup.downgrade());
    }

    pub(super) fn dismiss(owner: &Window) -> bool {
        let active = owner.inner.borrow_mut().active_menu.take();
        if let Some(popup) = active.and_then(|popup| popup.upgrade()) {
            // Closing is deferred, but a second request can reuse this menu immediately.
            popup.close();
            Self::dismiss(&popup);
            popup.inner.borrow_mut().detach_menu();
            return true;
        }
        false
    }

    pub(super) fn measure(&self, app: &App) -> Size<f32> {
        let node = self.inner.borrow().element_data.layout.gummy_node_id();
        GUMMY_TREE.with_borrow_mut(|tree| {
            tree.compute_layout(
                node,
                gummy::Size {
                    width: AvailableSpace::MaxContent,
                    height: AvailableSpace::MaxContent,
                },
                app.text_context.borrow_mut().as_mut().unwrap(),
                app.resource_manager.clone(),
            );
            let size = tree.get_layout(node).size;
            Size::new(size.width.ceil().max(1.0), size.height.ceil().max(1.0))
        })
    }

    /// Creates a new [`WeakContextMenu`] reference to this element.
    pub fn downgrade(&self) -> WeakContextMenu {
        WeakContextMenu {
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
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<ContextMenuInner>>| {
            let mut element_data = ElementData::new(me.clone(), true);
            if let Some(direction) = flex_direction {
                element_data.style.set_display(Display::Flex);
                element_data.style.set_flex_direction(direction);
            } else {
                element_data.style.set_display(Display::Block);
            }
            element_data.style.background_role = Some(ColorRole::SurfaceContainer);
            element_data.style.set_padding(TrblRectangle::new_all(px(4)));
            element_data.create_layout_node(None);
            element_data.set_accessibility_role(Role::Menu);
            RefCell::new(ContextMenuInner { element_data })
        });
        Self { inner }
    }
}
