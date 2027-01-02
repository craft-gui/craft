use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use issho::ExpandCollapseState::ExpandCollapseState;
use issho::{AccessEvent, IsshoError, Role};

use craft_renderer::RenderList;
use craft_resource_manager::ResourceManager;

use super::menu::{Menu, OpenMode};
use crate::app::queue_event;
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{
    apply_generic_container_layout, default_on_removed_from_window, draw_generic_container, push_child_to_element,
    remove_child,
};
use crate::elements::traits::clone_element;
use crate::elements::window::{PopupAnchor, WindowType};
use crate::elements::{AsElement, Container, DynElement, Element, ElementData as _, ElementInternals, Text};
use crate::events::{ClickEvent, ClickTrigger, Code, Event, EventKind, Key, KeyboardEvent, NamedKey, Shortcut};
use crate::geometry::TrblRectangle;
use crate::layout::GummyTree;
use crate::style::{AlignItems, Display, FlexDirection, JustifyContent};
use crate::text::text_context::TextContext;
use crate::theme::{ColorRole, ShapeRole, TypographyRole};
use crate::{CraftError, fit_content, px};

#[derive(Clone)]
pub struct MenuBarItem {
    inner: Rc<RefCell<MenuItemInner>>,
}

#[derive(Clone, Debug)]
pub struct WeakMenuBarItem {
    inner: Weak<RefCell<MenuItemInner>>,
}

impl WeakMenuBarItem {
    pub fn upgrade(&self) -> Option<MenuBarItem> {
        self.inner.upgrade().map(|inner| MenuBarItem { inner })
    }
}

impl MenuBarItem {
    pub fn new(label: &str) -> Self {
        let text = Text::new(label);
        text.set_selectable(false);
        Self {
            inner: MenuItemInner::new(text, ItemKind::Bar),
        }
    }

    pub fn downgrade(&self) -> WeakMenuBarItem {
        WeakMenuBarItem {
            inner: Rc::downgrade(&self.inner),
        }
    }
}

impl Element for MenuBarItem {}

impl AsElement for MenuBarItem {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

#[derive(Clone)]
pub struct MenuItem {
    inner: Rc<RefCell<MenuItemInner>>,
}

#[derive(Clone, Debug)]
pub struct WeakMenuItem {
    inner: Weak<RefCell<MenuItemInner>>,
}

impl WeakMenuItem {
    pub fn upgrade(&self) -> Option<MenuItem> {
        self.inner.upgrade().map(|inner| MenuItem { inner })
    }
}

impl MenuItem {
    pub fn new(label: &str) -> Self {
        let text = Text::new(label);
        text.set_selectable(false);
        text.set_flex_grow(1.0);
        Self::with_content(text)
    }

    pub fn with_content(content: impl AsElement) -> Self {
        Self {
            inner: MenuItemInner::new(content, ItemKind::Row),
        }
    }

    pub fn downgrade(&self) -> WeakMenuItem {
        WeakMenuItem {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn set_icon(&self, icon: impl AsElement) {
        self.inner.borrow().set_icon(icon);
    }

    pub fn get_icon(&self) -> Option<DynElement> {
        self.inner.borrow().icon_slot().get_first_child().ok()
    }

    pub fn set_shortcut(&self, shortcut: impl Into<Option<Shortcut>>) {
        self.inner.borrow_mut().set_shortcut(shortcut.into());
    }

    pub fn get_shortcut(&self) -> Option<Shortcut> {
        self.inner.borrow().shortcut.clone()
    }
}

impl Element for MenuItem {}

impl AsElement for MenuItem {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ItemKind {
    Bar,
    Row,
}

#[derive(Clone)]
struct MenuItemInner {
    data: ElementData,
    kind: ItemKind,
    menu: Option<Menu>,
    shortcut: Option<Shortcut>,
}

impl Drop for MenuItemInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl crate::elements::ElementData for MenuItemInner {
    fn element_data(&self) -> &ElementData {
        &self.data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.data
    }
}

impl MenuItemInner {
    fn new(content: impl AsElement, kind: ItemKind) -> Rc<RefCell<Self>> {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<Self>>| {
            let mut data = ElementData::new(me.clone(), false);
            data.set_accessibility_role(Role::MenuItem);
            data.style.shape_role = Some(ShapeRole::ExtraSmall);
            match kind {
                ItemKind::Bar => {
                    data.style.set_width(fit_content());
                    data.style.set_padding(TrblRectangle::new(px(8), px(12), px(8), px(12)));
                    data.style.background_role = Some(ColorRole::SurfaceContainer);
                    data.theme.typography = Some(TypographyRole::LabelLarge);
                }
                ItemKind::Row => {
                    data.style.set_display(Display::Flex);
                    data.style.set_flex_direction(FlexDirection::Row);
                    data.style.set_align_items(AlignItems::Center);
                    data.style.set_height(px(40));
                    data.style.set_padding(TrblRectangle::new(px(0), px(12), px(0), px(12)));
                    data.style.set_gap([px(12), px(0)]);
                }
            }
            data.create_layout_node(None);
            RefCell::new(Self {
                data,
                kind,
                menu: None,
                shortcut: None,
            })
        });
        if kind == ItemKind::Row {
            let slot = Container::row();
            slot.set_accessibility_hidden(true);
            slot.set_width(px(16));
            slot.set_height(px(16));
            slot.set_align_items(AlignItems::Center);
            slot.set_justify_content(JustifyContent::Center);
            push_child_to_element(&mut *inner.borrow_mut(), slot.inner);
        }
        let content = content.with(|element| element.to_dyn_element());
        push_child_to_element(&mut *inner.borrow_mut(), content.inner);
        inner
    }

    fn icon_slot(&self) -> &DynElement {
        &self.data.children[0]
    }

    fn set_icon(&self, icon: impl AsElement) {
        let slot = self.icon_slot();
        slot.remove_all_children();
        slot.push_child(icon);
        if let Some(menu) = self.parent() {
            align_icons(menu.borrow().get_children());
        }
    }

    fn set_shortcut(&mut self, shortcut: Option<Shortcut>) {
        if self.shortcut == shortcut {
            return;
        }
        self.shortcut = shortcut;
        if self.menu.is_none() {
            self.update_hint();
        }
    }

    fn update_hint(&mut self) {
        if self.kind != ItemKind::Row {
            return;
        }
        if let Some(hint) = self.data.children.get(2).cloned() {
            remove_child(self, hint).expect("menu hint must be a child of the row");
        }
        let hint = if self.menu.is_some() {
            let arrow = Text::new("›");
            arrow.set_typography_role(TypographyRole::TitleLarge);
            arrow
        } else if let Some(shortcut) = &self.shortcut {
            let label = Text::new(&shortcut.to_string());
            label.set_color_role(ColorRole::OnSurfaceVariant);
            label.set_typography_role(TypographyRole::BodySmall);
            label
        } else {
            return;
        };
        hint.set_selectable(false);
        hint.set_accessibility_hidden(true);
        push_child_to_element(self, hint.inner);
    }

    fn menu(&self) -> Result<&Menu, CraftError> {
        self.menu.as_ref().ok_or(CraftError::ElementNotFound)
    }

    fn set_expanded(&self, state: ExpandCollapseState) {
        if let Some(key) = self.data.access_key {
            self.data.access_tree.set_expanded(key, state);
        }
    }

    fn open(&mut self, mode: OpenMode) {
        let Some(menu) = self.menu.clone() else { return };
        if let Some(window) = menu.with(|menu| menu.element_data().window())
            && window.window_type() == WindowType::Flyout
        {
            if self.kind == ItemKind::Row && mode != OpenMode::Hover && self.is_focused() {
                self.unfocus();
                window.activate_popup();
            }
            return;
        }
        let Some(owner) = self.data.window() else {
            return;
        };
        if self.kind == ItemKind::Row && owner.window_type() != WindowType::Flyout {
            return;
        }
        self.focus();
        let bounds = self.get_computed_box_transformed().border_rectangle();
        let trigger = self.data.access_key.expect("menu item has no accessibility node");
        let anchor = match self.kind {
            ItemKind::Bar => PopupAnchor::Below { bounds, trigger },
            ItemKind::Row => PopupAnchor::RightOf { bounds, trigger },
        };
        menu.show_in(&owner, anchor, mode);
        self.set_expanded(ExpandCollapseState::Expanded);
    }

    fn close(&self) {
        if let Some(menu) = &self.menu
            && let Some(window) = menu.with(|menu| menu.element_data().window())
            && window.window_type() == WindowType::Flyout
        {
            window.close();
        }
    }

    fn queue_click(&self, trigger: ClickTrigger) {
        queue_event(EventKind::Click(ClickEvent::new(self.to_dyn_element(), trigger)));
    }
}

pub(super) fn align_icons(children: &[DynElement]) {
    let slots: Vec<_> = children
        .iter()
        .filter_map(|child| {
            let child = child.borrow();
            let item = (&*child as &dyn Any).downcast_ref::<MenuItemInner>()?;
            (item.kind == ItemKind::Row && item.is_visible()).then(|| item.icon_slot().clone())
        })
        .collect();
    let has_icons = slots.iter().any(|slot| slot.get_first_child().is_ok());
    for slot in slots {
        if slot.borrow().is_visible() != has_icons {
            slot.set_display(if has_icons { Display::Flex } else { Display::None });
        }
    }
}

pub(super) fn find_shortcut(children: &[DynElement], key: &KeyboardEvent) -> Option<DynElement> {
    children.iter().find_map(|child| {
        let child = child.borrow();
        let item = (&*child as &dyn Any).downcast_ref::<MenuItemInner>()?;
        if !item.is_visible() || item.data.accessibility_hidden || !item.is_keyboard_focusable() {
            return None;
        }
        if let Some(menu) = &item.menu {
            return find_shortcut(menu.inner.borrow().get_children(), key);
        }
        item.shortcut.as_ref()?.matches(key).then(|| item.to_dyn_element())
    })
}

impl ElementInternals for MenuItemInner {
    fn deep_clone(&self) -> DynElement {
        let inner = clone_element::<Self, _>(self, |_, _| None);
        if let Some(menu) = &self.menu {
            inner.borrow_mut().menu = Some(Menu {
                inner: clone_element(&*menu.inner.borrow(), |_, _| None),
            });
            inner.borrow().set_expanded(ExpandCollapseState::Collapsed);
        }
        DynElement::new(inner)
    }

    fn apply_layout(&mut self, tree: &mut GummyTree, order: &mut u32, _: &mut TextContext, scale: f64) {
        apply_generic_container_layout(self, tree, order, scale);
    }

    fn draw(&mut self, list: &mut RenderList, resources: Arc<ResourceManager>, scale: f64, text: &mut TextContext) {
        let background = self.data.style.background_role;
        if (self.kind == ItemKind::Row && self.is_focused())
            || self.menu.as_ref().is_some_and(|menu| menu.get_parent().is_ok())
        {
            self.data.style.background_role = Some(ColorRole::SurfaceContainerHighest);
        }
        draw_generic_container(self, list, resources, text, scale);
        self.data.style.background_role = background;
    }

    fn push(&mut self, child: DynElement) {
        if let Some(menu) = &self.menu {
            menu.push_child(child);
            return;
        }
        let menu = Menu::new();
        if let Some(key) = self.data.access_key
            && let Some(label) = self.data.access_tree.accessible_name(key)
        {
            menu.set_accessibility_label(&label);
        }
        menu.push_child(child);
        self.menu = Some(menu);
        self.set_expanded(ExpandCollapseState::Collapsed);
        self.update_hint();
    }

    fn get_first_child(&self) -> Result<DynElement, CraftError> {
        self.menu()?.get_first_child()
    }

    fn get_last_child(&self) -> Result<DynElement, CraftError> {
        self.menu()?.get_last_child()
    }

    fn swap_child(&mut self, first: DynElement, second: DynElement) -> Result<(), CraftError> {
        self.menu()?.swap_child(first, second)
    }

    fn remove_child(&mut self, child: DynElement) -> Result<DynElement, CraftError> {
        let menu = self.menu()?;
        let child = menu.remove_child(child)?;
        if menu.with(|menu| menu.get_children().is_empty()) {
            self.remove_all_children();
        }
        Ok(child)
    }

    fn remove_all_children(&mut self) {
        let Some(menu) = &self.menu else { return };
        menu.remove_all_children();
        self.close();
        self.menu = None;
        self.set_expanded(ExpandCollapseState::LeafNode);
        self.update_hint();
    }

    fn on_removed_from_window(&mut self) {
        self.close();
        default_on_removed_from_window(self);
    }

    fn on_event(&mut self, event: &mut EventKind, _: &mut TextContext) {
        if event.is_default_prevented() {
            return;
        }
        match event {
            EventKind::PointerEnter(_) | EventKind::Focus(_) if self.kind == ItemKind::Bar => {
                let active = self
                    .data
                    .window()
                    .and_then(|owner| owner.inner.borrow().active_popup_trigger());
                if let Some(active) = active
                    && active != self.to_dyn_element()
                    && active.borrow().parent() == self.parent()
                {
                    self.open(OpenMode::First);
                }
            }
            EventKind::PointerEnter(_) => {
                if self.menu.is_some() {
                    self.open(OpenMode::Hover);
                } else if let Some(window) = self.data.window()
                    && window.window_type() == WindowType::Flyout
                {
                    self.focus();
                    window.dismiss_popup();
                }
            }
            EventKind::ContextRequested(request)
                if self.kind == ItemKind::Row && self.menu.is_some() && self.data.context_menu.is_none() =>
            {
                request.prevent_default();
                self.open(OpenMode::First);
            }
            EventKind::Click(_) => {
                if self.menu.is_some() {
                    self.open(OpenMode::First);
                } else if let Some(window) = self.data.window()
                    && window.window_type() == WindowType::Flyout
                {
                    window.close_popup_chain();
                } else if self.kind == ItemKind::Bar {
                    self.focus();
                }
            }
            EventKind::KeyDown(key) if self.is_focused() && key.modifiers.is_empty() => {
                let opens_menu = match self.kind {
                    ItemKind::Bar => matches!(key.key, Key::Named(NamedKey::ArrowDown | NamedKey::ArrowUp)),
                    ItemKind::Row => key.key == Key::Named(NamedKey::ArrowRight),
                };
                if opens_menu && self.menu.is_some() {
                    self.open(if key.key == Key::Named(NamedKey::ArrowUp) {
                        OpenMode::Last
                    } else {
                        OpenMode::First
                    });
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
    }

    fn on_access_event(&mut self, event: AccessEvent) -> Result<(), IsshoError> {
        match event {
            AccessEvent::Invoke => self.queue_click(ClickTrigger::Accessibility),
            AccessEvent::Expand => self.open(OpenMode::First),
            AccessEvent::Collapse => self.close(),
            AccessEvent::ShowContextMenu if self.kind == ItemKind::Row && self.menu.is_some() => {
                return self.data.request_context_menu();
            }
            _ => return self.data.on_access_event(event),
        }
        Ok(())
    }
}
