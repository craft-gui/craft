//! Stores a generic Element.

use std::cell::{Ref, RefCell};
use std::rc::{Rc, Weak};

use issho::{AccessEvent, IsshoError, SelectionData};

use crate::elements::{AsElement, Element, ElementInternals, scrollable, set_focus_outline_visible};

#[derive(Clone)]
pub struct DynElement {
    pub(crate) inner: Rc<RefCell<dyn ElementInternals>>,
}

/// Holds a non-owning reference to a [`DynElement`] element.
#[derive(Clone, Debug)]
pub struct WeakDynElement {
    inner: Weak<RefCell<dyn ElementInternals>>,
}

impl WeakDynElement {
    /// Attempts to upgrade to a [`DynElement`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<DynElement> {
        self.inner.upgrade().map(DynElement::new)
    }
}

impl<E: Element> PartialEq<E> for DynElement {
    fn eq(&self, other: &E) -> bool {
        Rc::ptr_eq(&self.inner, &other.as_dyn_element().inner)
    }
}

impl Eq for DynElement {}

impl Element for DynElement {
    fn as_dyn_element(&self) -> DynElement {
        self.clone()
    }
}

impl AsElement for DynElement {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl DynElement {
    /// Creates a new [`WeakDynElement`] reference to this element.
    pub fn downgrade(&self) -> WeakDynElement {
        WeakDynElement {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub(crate) const fn new(inner: Rc<RefCell<dyn ElementInternals>>) -> DynElement {
        Self { inner }
    }

    pub(crate) fn borrow(&self) -> Ref<'_, dyn ElementInternals> {
        self.inner.borrow()
    }

    pub(crate) fn dispatch_access_event(&self, event: AccessEvent) -> Result<(), IsshoError> {
        if matches!(event, AccessEvent::UnSelect) {
            // The selection owner can update this child while handling the event.
            let owner = {
                let target = self.borrow();
                let data = target.element_data();
                let tree = &data.access_tree;
                let Some(key) = data.access_key else { return Ok(()) };
                let node = tree.get_node(key).ok_or(IsshoError::MissingAccessNode(key))?;
                if !matches!(node.selection_data(), Some(SelectionData::SelectionGroupItem(item)) if item.is_selected) {
                    return Ok(());
                }
                std::iter::successors(tree.get_parent(key), |&parent| tree.get_parent(parent))
                    .filter_map(|parent| tree.get_node(parent))
                    .find(|node| matches!(node.selection_data(), Some(SelectionData::SelectionGroup(_))))
                    .and_then(|node| node.context().and_then(Weak::upgrade))
            };
            if let Some(owner) = owner {
                return owner.borrow_mut().on_access_event(event);
            }
        }

        if matches!(event, AccessEvent::Focus) {
            let target = self.borrow();
            let data = target.element_data();
            if !target.is_visible() || data.access_key.is_some_and(|key| data.access_tree.is_hidden(key)) {
                return Ok(());
            }
            let focusable = target.is_keyboard_focusable();
            // Restoring the outline can borrow this same element if it already has focus.
            drop(target);
            set_focus_outline_visible(true);
            if focusable {
                self.focus_element();
                return Ok(());
            }
        }

        let mut target = self.inner.borrow_mut();
        scrollable::handle_accessibility_scroll_event(&mut *target, &event);
        target.on_access_event(event)
    }
}
