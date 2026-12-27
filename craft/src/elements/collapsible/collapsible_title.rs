//! A button that toggles a collapsible.

use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use issho::ExpandCollapseState::ExpandCollapseState;
use issho::{AccessEvent, AccessKey, IsshoError, Role};

use craft_renderer::RenderList;

use craft_resource_manager::ResourceManager;

use winit::keyboard::KeyCode;

use crate::accessibility::CraftAccessTree;
use crate::app::queue_event;
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_container_layout, draw_generic_container, push_child_to_element};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementData as _, ElementInternals};
use crate::events::{ClickEvent, ClickTrigger, EventKind};
use crate::layout::GummyTree;
use crate::fit_content;
use crate::text::text_context::TextContext;

use super::{Collapsible, CollapsibleInner, WeakCollapsible};

/// Toggles its direct [`Collapsible`] parent or the target set by [`set_target`](Self::set_target).
#[derive(Clone)]
pub struct CollapsibleTitle {
    pub(crate) inner: Rc<RefCell<CollapsibleTitleInner>>,
}

/// Holds a non-owning reference to a [`CollapsibleTitle`] element.
#[derive(Clone, Debug)]
pub struct WeakCollapsibleTitle {
    inner: Weak<RefCell<CollapsibleTitleInner>>,
}

impl WeakCollapsibleTitle {
    /// Attempts to upgrade to a [`CollapsibleTitle`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<CollapsibleTitle> {
        self.inner.upgrade().map(|inner| CollapsibleTitle { inner })
    }
}

#[derive(Clone)]
pub(crate) struct CollapsibleTitleInner {
    element_data: ElementData,
    target: Option<WeakCollapsible>,
}

impl Default for CollapsibleTitle {
    fn default() -> Self {
        Self::new()
    }
}

impl Element for CollapsibleTitle {}

impl Drop for CollapsibleTitleInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl AsElement for CollapsibleTitle {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for CollapsibleTitleInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for CollapsibleTitleInner {
    fn deep_clone(&self) -> DynElement {
        DynElement::new(clone_element::<Self, _>(self, |clone, _| {
            let mut clone = clone.borrow_mut();
            clone.target = None;
            clone.clear_expansion();
            None
        }))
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
        let activate = match event {
            EventKind::Click(_) => true,
            EventKind::KeyDown(key) => {
                !key.repeat
                    && matches!(key.code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space)
                    && self.is_focused()
            }
            _ => false,
        };
        if !activate || !self.can_activate() {
            return;
        }
        if matches!(event, EventKind::Click(_)) {
            self.focus();
        }
        self.with_collapsible(CollapsibleInner::toggle);
    }

    fn push(&mut self, child: DynElement) {
        push_child_to_element(self, child.inner);
    }

    fn on_access_event(&mut self, event: AccessEvent) -> Result<(), IsshoError> {
        match event {
            AccessEvent::Invoke if self.can_activate() => {
                queue_event(EventKind::Click(ClickEvent::new(self.to_dyn_element(), ClickTrigger::Accessibility)));
            }
            AccessEvent::Expand | AccessEvent::Collapse if self.can_activate() => {
                self.with_collapsible(|target| {
                    if matches!((event, target.collapsed), (AccessEvent::Expand, true) | (AccessEvent::Collapse, false)) {
                        target.toggle();
                    }
                });
            }
            _ => return self.element_data.on_access_event(event),
        }
        Ok(())
    }
}

impl CollapsibleTitle {
    /// Creates a new [`WeakCollapsibleTitle`] reference to this element.
    pub fn downgrade(&self) -> WeakCollapsibleTitle {
        WeakCollapsibleTitle {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn new() -> Self {
        Self {
            inner: CollapsibleTitleInner::new(),
        }
    }

    /// Sets the target for a nested or external title. Pass `None` to use the direct parent.
    /// Each collapsible uses the most recently associated title.
    pub fn set_target(&self, target: Option<&Collapsible>) {
        self.inner.borrow_mut().set_target(target);
    }
}

impl CollapsibleTitleInner {
    fn new() -> Rc<RefCell<Self>> {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<Self>>| {
            RefCell::new(Self {
                element_data: ElementData::new(me.clone(), true),
                target: None,
            })
        });
        let mut inner_mut = inner.borrow_mut();
        inner_mut.element_data.style.set_width(fit_content());
        inner_mut.element_data.create_layout_node(None);
        inner_mut.element_data.set_accessibility_role(Role::Button);
        inner_mut.element_data.set_accessibility_enabled(false);
        drop(inner_mut);
        inner
    }

    pub(super) fn implicit_key(child: &DynElement) -> Option<AccessKey> {
        let child = child.borrow();
        let title = (&*child as &dyn Any).downcast_ref::<Self>()?;
        if title.target.is_some() {
            return None;
        }
        title.element_data.access_key
    }

    fn set_target(&mut self, target: Option<&Collapsible>) {
        let key = self.element_data.access_key;
        self.with_collapsible(|previous| {
            if previous.title == key {
                previous.title = None;
            }
        });
        self.target = target.map(Collapsible::downgrade);
        let active = self.with_collapsible(|next| {
            next.set_title(key);
            next.has_window()
        });
        if active != Some(true) {
            self.clear_focus();
            self.clear_expansion();
        }
    }

    fn clear_expansion(&self) {
        if let Some(key) = self.element_data.access_key {
            Self::set_expansion(&self.element_data.access_tree, key, ExpandCollapseState::LeafNode);
        }
    }

    fn can_activate(&self) -> bool {
        let Some(key) = self.element_data.access_key else { return false };
        self.has_window() && self.with_collapsible(|target| target.title == Some(key) && target.has_window()) == Some(true)
    }

    pub(super) fn set_expansion(tree: &CraftAccessTree, key: AccessKey, state: ExpandCollapseState) {
        let Some(mut node) = tree.get_node_mut(key) else { return };
        node.set_enabled(state != ExpandCollapseState::LeafNode);
        drop(node);
        tree.set_expanded(key, state);
    }

    fn with_collapsible<R>(&self, action: impl FnOnce(&mut CollapsibleInner) -> R) -> Option<R> {
        if let Some(target) = &self.target {
            return Some(action(&mut target.upgrade()?.inner.borrow_mut()));
        }
        let parent = self.parent()?;
        let mut parent = parent.inner.borrow_mut();
        (&mut *parent as &mut dyn Any).downcast_mut::<CollapsibleInner>().map(action)
    }
}
