//! Shows or hides a designated content child.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use issho::ExpandCollapseState::ExpandCollapseState;
use issho::{AccessKey, Role};
use craft_renderer::RenderList;

use craft_resource_manager::ResourceManager;

use crate::app::{FOCUS, queue_event};
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{
    apply_generic_container_layout, default_on_removed_from_window, draw_generic_container, push_child_to_element,
};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals, scrollable};
use crate::events::{EventKind, ToggleEvent};
use crate::layout::GummyTree;
use crate::style::Display;
use crate::text::text_context::TextContext;

pub(super) mod collapsible_title;

use collapsible_title::CollapsibleTitleInner;

/// A container toggled by a [`CollapsibleTitle`](crate::elements::CollapsibleTitle).
/// A direct title child targets this collapsible by default.
#[derive(Clone)]
pub struct Collapsible {
    pub(crate) inner: Rc<RefCell<CollapsibleInner>>,
}

/// Holds a non-owning reference to a [`Collapsible`] element.
#[derive(Clone, Debug)]
pub struct WeakCollapsible {
    inner: Weak<RefCell<CollapsibleInner>>,
}

impl WeakCollapsible {
    /// Attempts to upgrade to a [`Collapsible`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<Collapsible> {
        self.inner.upgrade().map(|inner| Collapsible { inner })
    }
}

#[derive(Clone)]
pub(crate) struct CollapsibleInner {
    element_data: ElementData,
    collapsed: bool,
    title: Option<AccessKey>,
    content_child: Option<DynElement>,
    previous_display: Option<Display>,
}

impl Default for Collapsible {
    fn default() -> Self {
        Self::new()
    }
}

impl Element for Collapsible {}

impl Drop for CollapsibleInner {
    fn drop(&mut self) {
        self.set_title(None);
        self.restore_content_display();
        ElementInternals::drop(self)
    }
}

impl AsElement for Collapsible {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for CollapsibleInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for CollapsibleInner {
    fn deep_clone(&self) -> DynElement {
        let cloned = clone_element::<Self, _>(self, |_, _| None);
        let mut inner = cloned.borrow_mut();
        inner.title = self.title.and_then(|key| {
            let index = self
                .element_data
                .children
                .iter()
                .position(|child| child.borrow().element_data().access_key == Some(key))?;
            inner.element_data.children[index].borrow().element_data().access_key
        });
        if let Some(content) = &self.content_child {
            let index = self
                .element_data
                .children
                .iter()
                .position(|child| child == content)
                .expect("the content must be a direct child");
            inner.content_child = Some(inner.element_data.children[index].clone());
        }
        drop(inner);
        DynElement::new(cloned)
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
        scrollable::handle_scroll_logic(self, event);
    }

    fn on_added_to_window(&mut self) {
        if !self.element_data.animations.is_empty() {
            self.schedule_element_animations();
        }
        for child in &self.element_data.children {
            let mut child = child.inner.borrow_mut();
            child.element_data_mut().window = self.element_data.window.clone();
            child.on_added_to_window();
        }
        self.update_title();
    }

    fn on_removed_from_window(&mut self) {
        default_on_removed_from_window(self);
        self.disable_title();
    }

    fn on_child_removed(&mut self, child: &DynElement) {
        if self.title.is_some() && self.title == CollapsibleTitleInner::implicit_key(child) {
            self.set_title(None);
        }
        if self.content_child.as_ref() == Some(child) {
            self.restore_content_display();
            self.content_child = None;
        }
    }

    fn push(&mut self, child: DynElement) {
        let title = CollapsibleTitleInner::implicit_key(&child);
        push_child_to_element(self, child.inner);
        if title.is_some() {
            self.set_title(title);
        }
    }
}

impl Collapsible {
    /// Creates a new [`WeakCollapsible`] reference to this element.
    pub fn downgrade(&self) -> WeakCollapsible {
        WeakCollapsible {
            inner: Rc::downgrade(&self.inner),
        }
    }

    /// Creates an empty, initially collapsed container.
    pub fn new() -> Self {
        Self {
            inner: CollapsibleInner::new(),
        }
    }

    /// Sets the content child.
    ///
    /// # Panics
    /// Panics if the child does not belong to this collapsible.
    pub fn set_content_child(&self, child: impl AsElement) {
        let child = child.with(|element| element.to_dyn_element());
        let mut inner = self.inner.borrow_mut();
        if inner.content_child.as_ref() == Some(&child) {
            return;
        }
        assert!(
            inner.element_data.children.contains(&child),
            "content must be a direct child of this collapsible"
        );
        inner.restore_content_display();
        inner.content_child = Some(child);
        if inner.collapsed {
            inner.hide_content();
        }
    }

    /// Sets the collapsed state immediately without emitting a [`ToggleEvent`].
    pub fn set_collapsed(&self, collapsed: bool) {
        self.inner.borrow_mut().set_collapsed(collapsed);
    }

    /// Returns true if collapsed.
    pub fn collapsed(&self) -> bool {
        self.inner.borrow().collapsed
    }
}

impl CollapsibleInner {
    fn new() -> Rc<RefCell<Self>> {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<CollapsibleInner>>| {
            RefCell::new(Self {
                element_data: ElementData::new(me.clone(), true),
                collapsed: true,
                title: None,
                content_child: None,
                previous_display: None,
            })
        });
        let mut panel = inner.borrow_mut();
        panel.element_data.create_layout_node(None);
        panel.element_data.set_accessibility_role(Role::Group);
        drop(panel);
        inner
    }

    fn toggle(&mut self) {
        self.set_collapsed(!self.collapsed);
        queue_event(EventKind::Toggle(ToggleEvent::new(self.to_dyn_element(), self.collapsed)));
    }

    fn set_collapsed(&mut self, collapsed: bool) {
        if self.collapsed == collapsed {
            return;
        }
        self.collapsed = collapsed;
        if collapsed {
            self.hide_content();
        } else {
            self.restore_content_display();
        }
        self.update_title();
    }

    fn set_title(&mut self, title: Option<AccessKey>) {
        if self.title == title {
            return;
        }
        self.disable_title();
        self.title = title;
        self.update_title();
    }

    fn disable_title(&self) {
        let Some(key) = self.title else { return };
        // Window teardown can outlive the thread's focus state.
        if let Ok(Some(focused)) = FOCUS.try_with(|focus| focus.borrow().as_ref().and_then(Weak::upgrade))
            && let Ok(mut focused) = focused.try_borrow_mut()
            && focused.element_data().access_key == Some(key)
        {
            focused.clear_focus();
        }
        CollapsibleTitleInner::set_expansion(&self.element_data.access_tree, key, ExpandCollapseState::LeafNode);
    }

    fn update_title(&self) {
        if let Some(key) = self.title && self.has_window() {
            let state = if self.collapsed {
                ExpandCollapseState::Collapsed
            } else {
                ExpandCollapseState::Expanded
            };
            CollapsibleTitleInner::set_expansion(&self.element_data.access_tree, key, state);
        }
    }

    fn hide_content(&mut self) {
        if let Some(child) = &self.content_child {
            self.previous_display = Some(child.with(|element| element.style().get_display()));
            child.set_display(Display::None);
        }
    }

    fn restore_content_display(&mut self) {
        if let (Some(child), Some(display)) = (&self.content_child, self.previous_display.take()) {
            child.set_display(display);
        }
    }
}
