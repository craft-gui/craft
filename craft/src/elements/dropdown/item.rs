use std::any::Any;
use std::cell::{Ref, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use issho::{AccessEvent, IsshoError, Role, SelectionData, SelectionGroupItem};

use craft_renderer::RenderList;
use craft_resource_manager::ResourceManager;

use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{
    apply_generic_container_layout, draw_generic_container, push_child_to_element,
};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementData as _, ElementInternals};
use crate::layout::GummyTree;
use crate::text::text_context::TextContext;

use super::DropdownInner;

#[derive(Clone)]
pub struct DropdownItem {
    inner: Rc<RefCell<DropdownItemInner>>,
}

/// Holds a non-owning reference to a [`DropdownItem`] element.
#[derive(Clone, Debug)]
pub struct WeakDropdownItem {
    inner: Weak<RefCell<DropdownItemInner>>,
}

impl WeakDropdownItem {
    /// Attempts to upgrade to a [`DropdownItem`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<DropdownItem> {
        self.inner.upgrade().map(|inner| DropdownItem { inner })
    }
}

#[derive(Clone)]
pub(super) struct DropdownItemInner {
    element_data: ElementData,
}

impl DropdownItem {
    /// Creates a new [`WeakDropdownItem`] reference to this element.
    pub fn downgrade(&self) -> WeakDropdownItem {
        WeakDropdownItem {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn new(content: impl AsElement) -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<DropdownItemInner>>| {
            RefCell::new(DropdownItemInner {
                element_data: ElementData::new(me.clone(), false),
            })
        });
        let mut item = inner.borrow_mut();
        item.element_data.create_layout_node(None);
        item.element_data.set_accessibility_role(Role::Option);
        item.set_selected(false);
        push_child_to_element(&mut *item, content.with(|child| child.to_dyn_element().inner));
        drop(item);
        Self { inner }
    }
}

impl Element for DropdownItem {}

impl AsElement for DropdownItem {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl Drop for DropdownItemInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl crate::elements::ElementData for DropdownItemInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl DropdownItemInner {
    pub(super) fn borrow(child: &DynElement) -> Ref<'_, Self> {
        Ref::map(child.borrow(), |child| {
            (child as &dyn Any)
                .downcast_ref::<Self>()
                .expect("Dropdown children must be DropdownItem elements")
        })
    }

    pub(super) fn set_selected(&self, is_selected: bool) {
        self.element_data
            .set_accessibility_selection_data(Some(SelectionData::SelectionGroupItem(SelectionGroupItem {
                is_selected,
            })));
    }

    pub(super) fn accessible_name(&self) -> String {
        let data = &self.element_data;
        data.access_key
            .and_then(|key| data.access_tree.accessible_name(key))
            .unwrap_or_default()
    }
}

impl ElementInternals for DropdownItemInner {
    fn deep_clone(&self) -> DynElement {
        DynElement::new(clone_element::<Self, _>(self, |_, _| None))
    }

    fn is_keyboard_focusable(&self) -> bool {
        false
    }

    fn apply_layout(&mut self, tree: &mut GummyTree, z_index: &mut u32, _: &mut TextContext, scale_factor: f64) {
        apply_generic_container_layout(self, tree, z_index, scale_factor);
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
        render_list: &mut RenderList,
        resource_manager: Arc<ResourceManager>,
        scale_factor: f64,
        text_context: &mut TextContext,
    ) {
        if let Some(content) = self.element_data.children.first() {
            let targets = render_list.targets.layer_lengths();
            content
                .inner
                .borrow_mut()
                .draw_transformed(render_list, resource_manager, scale_factor, text_context);
            render_list.targets.truncate(targets);
        }
    }

    fn on_access_event(&mut self, event: AccessEvent) -> Result<(), IsshoError> {
        if matches!(event, AccessEvent::ShowContextMenu) {
            return self.element_data.on_access_event(event);
        }
        let Some(parent) = self.parent() else { return Ok(()) };
        let mut parent = parent.inner.borrow_mut();
        let Some(dropdown) = (&mut *parent as &mut dyn Any).downcast_mut::<DropdownInner>() else {
            return Ok(());
        };
        if dropdown.is_floating_window_hidden {
            return Ok(());
        }
        let target = self.to_dyn_element();
        let Some(index) = dropdown.get_children().iter().position(|item| item == &target) else {
            return Ok(());
        };
        match event {
            AccessEvent::Select | AccessEvent::AddToSelection | AccessEvent::Invoke => {
                dropdown.select_item(index, self);
                dropdown.queue_dropdown_item_selected(index);
                dropdown.close_menu();
            }
            AccessEvent::Focus => {
                if !dropdown.is_focused() {
                    dropdown.focus();
                }
                dropdown.highlight_item(index, self);
            }
            AccessEvent::ScrollIntoView if dropdown.scroll_item_into_view(self) => dropdown.request_window_redraw(),
            _ => {}
        }
        Ok(())
    }
}
