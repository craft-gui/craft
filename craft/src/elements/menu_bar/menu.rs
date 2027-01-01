//! The popup shared by menu bars, context menus, and submenus.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use craft_renderer::RenderList;
use craft_resource_manager::ResourceManager;

use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_container_layout, draw_generic_container, push_child_to_element};
use crate::elements::traits::clone_element;
use crate::elements::window::PopupAnchor;
use crate::elements::{AsElement, DynElement, Element, ElementInternals, Window, WindowType, scrollable};
use crate::events::{Event, EventKind, Key, NamedKey};
use crate::geometry::{Point, TrblRectangle};
use crate::layout::GummyTree;
use crate::style::{Display, FlexDirection};
use crate::text::text_context::TextContext;
use crate::theme::ColorRole;
use crate::{Role, px};

#[derive(Clone)]
pub struct Menu {
    pub(super) inner: Rc<RefCell<MenuInner>>,
}

impl From<&Menu> for Option<Menu> {
    fn from(menu: &Menu) -> Self {
        Some(menu.clone())
    }
}

#[derive(Clone, Debug)]
pub struct WeakMenu {
    inner: Weak<RefCell<MenuInner>>,
}

impl WeakMenu {
    pub fn upgrade(&self) -> Option<Menu> {
        self.inner.upgrade().map(|inner| Menu { inner })
    }
}

#[derive(PartialEq, Eq)]
pub(super) enum OpenMode {
    First,
    Last,
    Hover,
}

#[derive(Clone)]
pub(super) struct MenuInner {
    element_data: ElementData,
}

impl Default for Menu {
    fn default() -> Self {
        Self::new()
    }
}

impl Menu {
    pub fn new() -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<MenuInner>>| {
            let mut element_data = ElementData::new(me.clone(), true);
            element_data.set_accessibility_role(Role::Menu);
            element_data.style.set_display(Display::Flex);
            element_data.style.set_flex_direction(FlexDirection::Column);
            element_data.style.set_min_width(px(144));
            element_data.style.set_padding(TrblRectangle::new_all(px(4)));
            element_data.style.background_role = Some(ColorRole::SurfaceContainer);
            element_data.create_layout_node(None);
            RefCell::new(MenuInner { element_data })
        });
        Self { inner }
    }

    pub fn downgrade(&self) -> WeakMenu {
        WeakMenu {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn show(&self, host: &impl Element, position: Option<Point>) {
        let Some(owner) = host.with(|host| host.element_data().window()) else {
            return;
        };
        let position = position.unwrap_or_else(|| host.get_computed_box_transformed().position);
        self.show_in(&owner, PopupAnchor::Point(position), OpenMode::First);
    }

    pub(super) fn show_in(&self, owner: &Window, anchor: PopupAnchor, mode: OpenMode) {
        super::item::align_icons(&self.inner.borrow().element_data.children);
        let action = if mode == OpenMode::Last {
            NamedKey::End
        } else {
            NamedKey::Home
        };
        owner.show_popup(anchor, self.clone(), mode != OpenMode::Hover, move |menu| {
            menu.inner.borrow_mut().focus_item(action);
        });
    }
}

impl Element for Menu {}

impl AsElement for Menu {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl Drop for MenuInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl crate::elements::ElementData for MenuInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for MenuInner {
    fn deep_clone(&self) -> DynElement {
        DynElement::new(clone_element::<Self, _>(self, |_, _| None))
    }

    fn apply_layout(&mut self, tree: &mut GummyTree, order: &mut u32, _: &mut TextContext, scale: f64) {
        apply_generic_container_layout(self, tree, order, scale);
    }

    fn draw(&mut self, list: &mut RenderList, resources: Arc<ResourceManager>, scale: f64, text: &mut TextContext) {
        draw_generic_container(self, list, resources, text, scale);
    }

    fn push(&mut self, child: DynElement) {
        push_child_to_element(self, child.inner);
    }

    fn on_event(&mut self, event: &mut EventKind, _: &mut TextContext) {
        if event.is_default_prevented() {
            return;
        }
        if let EventKind::KeyDown(key) = event
            && let Key::Named(mut action) = key.key
            && let Some(window) = self.element_data.window()
            && window.window_type() == WindowType::Flyout
        {
            if action == NamedKey::Tab {
                action = if key.modifiers.shift_key() {
                    NamedKey::ArrowUp
                } else {
                    NamedKey::ArrowDown
                };
            }
            match action {
                NamedKey::Escape | NamedKey::ArrowLeft if window.dismiss_popup() => {}
                NamedKey::Escape => window.close(),
                NamedKey::ArrowLeft if window.parent_flyout().is_some() => window.close(),
                NamedKey::ArrowRight if window.parent_flyout().is_some() => return,
                NamedKey::ArrowLeft | NamedKey::ArrowRight if key.modifiers.is_empty() => {
                    let Some(item) = window.inner.borrow().popup_trigger() else {
                        return;
                    };
                    if let Some(next) = super::adjacent_item(&item, action) {
                        window.close();
                        self.focus_target(next);
                    }
                }
                NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Home | NamedKey::End => {
                    window.dismiss_popup();
                    self.focus_item(action);
                }
                _ => return scrollable::handle_scroll_logic(self, event),
            }
            key.prevent_default();
            return;
        }
        scrollable::handle_scroll_logic(self, event);
    }
}

impl MenuInner {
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
        if items.is_empty() {
            self.focus();
            return;
        }
        let current = items.iter().position(|item| item.is_focused());
        let last = items.len() - 1;
        let next = match action {
            NamedKey::ArrowDown => current.filter(|&i| i < last).map_or(0, |i| i + 1),
            NamedKey::ArrowUp => current.and_then(|i| i.checked_sub(1)).unwrap_or(last),
            NamedKey::End => last,
            _ => 0,
        };
        self.focus_target(items[next].clone());
    }

    fn focus_target(&mut self, target: DynElement) {
        // An empty menu can own focus. Release it before the target borrows the previous focus.
        if self.is_focused() {
            self.unfocus();
        }
        target.focus_element();
    }
}
