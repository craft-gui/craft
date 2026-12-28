pub use item::{MenuBarItem, MenuItem, WeakMenuBarItem, WeakMenuItem};

use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use craft_renderer::RenderList;
use craft_resource_manager::ResourceManager;

use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{
    apply_generic_container_layout, draw_generic_container, push_child_to_element,
};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals, WeakDynElement, Window, WindowType};
use crate::events::{ClickEvent, ClickTrigger, Event, EventKind, Key, KeyboardEvent, NamedKey};
use crate::geometry::TrblRectangle;
use crate::layout::GummyTree;
use crate::px;
use crate::style::{AlignItems, Display, FlexDirection};
use crate::text::text_context::TextContext;
use crate::theme::ColorRole;

mod item;
mod menu;

#[derive(Clone)]
pub struct MenuBar {
    inner: Rc<RefCell<MenuBarInner>>,
}

#[derive(Clone, Debug)]
pub struct WeakMenuBar {
    inner: Weak<RefCell<MenuBarInner>>,
}

impl WeakMenuBar {
    pub fn upgrade(&self) -> Option<MenuBar> {
        self.inner.upgrade().map(|inner| MenuBar { inner })
    }
}

#[derive(Clone)]
struct MenuBarInner {
    element_data: ElementData,
}

impl Default for MenuBar {
    fn default() -> Self {
        Self::new()
    }
}

impl MenuBar {
    pub fn new() -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<MenuBarInner>>| {
            let mut element_data = ElementData::new(me.clone(), false);
            element_data.set_accessibility_role(issho::Role::MenuBar);
            element_data.style.set_display(Display::Flex);
            element_data.style.set_flex_direction(FlexDirection::Row);
            element_data.style.set_align_items(AlignItems::Center);
            element_data.style.set_padding(TrblRectangle::new_all(px(4)));
            element_data.style.set_gap([px(4), px(0)]);
            element_data.style.background_role = Some(ColorRole::SurfaceContainer);
            element_data.create_layout_node(None);
            RefCell::new(MenuBarInner { element_data })
        });
        Self { inner }
    }

    pub fn downgrade(&self) -> WeakMenuBar {
        WeakMenuBar {
            inner: Rc::downgrade(&self.inner),
        }
    }
}

impl Element for MenuBar {}

impl AsElement for MenuBar {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl Drop for MenuBarInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl crate::elements::ElementData for MenuBarInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for MenuBarInner {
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
        let EventKind::KeyDown(key) = event else { return };
        if key.is_default_prevented() || !key.modifiers.is_empty() {
            return;
        }
        let Key::Named(direction @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) = key.key else {
            return;
        };
        let children = &self.element_data.children;
        let Some(current) = children.iter().position(Element::is_focused) else {
            return;
        };
        if let Some(next) = adjacent(children, current, direction) {
            next.focus_element();
            key.prevent_default();
            key.stop_propagation();
        }
    }
}

pub(super) fn update_menu_bars(bars: &mut Vec<WeakDynElement>, child: &DynElement, attached: bool) {
    let element = child.borrow();
    if (&*element as &dyn Any).is::<MenuBarInner>() {
        if attached {
            bars.push(child.downgrade());
        } else {
            bars.retain(|bar| bar.upgrade().is_some_and(|bar| bar != *child));
        }
    }
    for child in element.get_children() {
        update_menu_bars(bars, child, attached);
    }
}

pub(super) fn shortcut_target(window: &Window, key: &KeyboardEvent) -> Option<DynElement> {
    let owner = if window.window_type() == WindowType::Flyout {
        let trigger = window.popup_root().inner.borrow().popup_trigger()?;
        trigger.borrow().element_data().window()?
    } else {
        window.clone()
    };
    owner.inner.borrow().menu_bars.iter().filter_map(WeakDynElement::upgrade).find_map(|bar| {
        let bar = bar.borrow();
        let data = bar.element_data();
        if data.access_tree.is_hidden(data.access_key?) {
            return None;
        }
        item::find_shortcut(&data.children, key)
    })
}

pub(super) fn handle_shortcut(window: &Window, key: &KeyboardEvent, text: &mut TextContext) -> bool {
    if key.repeat || key.is_composing || key.is_default_prevented() || key.is_propagation_stopped() {
        return false;
    }
    let Some(target) = shortcut_target(window, key) else {
        return false;
    };
    let detached = target.borrow().element_data().window.is_none();
    let trigger = ClickTrigger::Keyboard {
        key: key.key.clone(),
    };
    let mut click = EventKind::Click(ClickEvent::new(target, trigger));
    click.dispatch_to_target(text);
    if detached && !click.is_default_prevented() && window.window_type() == WindowType::Flyout {
        window.close_popup_chain();
    }
    true
}

fn adjacent(children: &[DynElement], current: usize, direction: NamedKey) -> Option<&DynElement> {
    let mut others = children[current + 1..]
        .iter()
        .chain(&children[..current])
        .filter(|child| {
            let child = child.borrow();
            child.is_visible() && !child.element_data().accessibility_hidden && child.is_keyboard_focusable()
        });
    match direction {
        NamedKey::ArrowLeft => others.next_back(),
        NamedKey::ArrowRight => others.next(),
        _ => None,
    }
}

fn adjacent_item(item: &DynElement, direction: NamedKey) -> Option<DynElement> {
    let bar = item.get_parent().ok()?;
    let children = bar.get_children();
    let index = children.iter().position(|child| child == item)?;
    adjacent(&children, index, direction).cloned()
}
