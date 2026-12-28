use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_renderer::RenderList;

use craft_resource_manager::ResourceManager;

use crate::CraftError;
use crate::app::{FOCUS, GUMMY_TREE};
use crate::elements::element_data::ElementData;
use crate::elements::{DynElement, ElementInternals, WindowInternal, menu_bar};
use crate::events::pointer_capture::PointerCapture;
use crate::layout::GummyTree;
use crate::text::text_context::TextContext;
use crate::theme::scope::{self, ThemeContext};

/// A helper to push children.
pub fn push_child_to_element(parent: &mut dyn ElementInternals, child: Rc<RefCell<dyn ElementInternals>>) {
    let layout_parent = parent.element_data().layout.gummy_node_id();
    push_child(parent, child, layout_parent);
}

/// Appends `child` to `parent`.
///
/// Sets the child's parent and propagates the parent's window and scale factor
/// to the child's subtree. If the parent belongs to a window, calls
/// [`ElementInternals::on_added_to_window`] on the child.
///
/// # Panics
///
/// Panics if `child` is a window or already has a parent.
pub(crate) fn push_child(
    parent: &mut dyn ElementInternals,
    child: Rc<RefCell<dyn ElementInternals>>,
    layout_parent: gummy::NodeId,
) {
    {
        let parent_data = parent.element_data();
        let mut child = child.borrow_mut();
        assert!(!child.is_window(), "a window cannot be a child");
        assert!(child.parent().is_none(), "child already has a parent");

        let child_data = child.element_data_mut();
        child_data.parent = Some(parent_data.me.clone());
        child_data.window = parent_data
            .window
            .as_ref()
            .filter(|window| window.strong_count() > 0)
            .cloned();
        scope::inherit(&mut *child, &parent_data.theme.context(&parent_data.style));
        if child.element_data().window.is_some() {
            child.on_added_to_window();
        }
        child.set_scale_factor(parent_data.applied_scale_factor);
    }
    parent.element_data_mut().children.push(DynElement::new(child.clone()));

    // Add the children's gummy node.
    GUMMY_TREE.with_borrow_mut(|gummy_tree| {
        let child_id = child.borrow().element_data().layout.gummy_node_id;
        if let Some(child_id) = child_id {
            gummy_tree.add_child(layout_parent, child_id);
        }
        child.borrow_mut().on_post_add_layout_tree(gummy_tree);
    });

    {
        let data = parent.element_data();
        if let Some((parent_node, root)) = data.access_key.zip(data.access_root) {
            crate::accessibility::reparent_subtree(
                &mut *child.borrow_mut(),
                &data.access_tree,
                parent_node,
                root,
                data.access_scale_factor,
            );
        }
    }
    if !parent.is_window() && let Some(window) = parent.element_data().window() {
        menu_bar::update_menu_bars(&mut window.inner.borrow_mut().menu_bars, &DynElement::new(child), true);
    }
    parent.request_window_redraw();
}

/// Removes a direct child from `parent` and returns it.
pub(crate) fn remove_child<T: ElementInternals + ?Sized>(
    parent: &mut T,
    child: DynElement,
) -> Result<DynElement, CraftError> {
    // Find the node.
    let children = &mut parent.element_data_mut().children;
    let position = children
        .iter()
        .position(|x| Rc::ptr_eq(&x.inner, &child.inner))
        .ok_or(CraftError::ElementNotFound)?;

    let child = children.remove(position);
    parent.on_child_removed(&child);
    if !parent.is_window() && let Some(window) = parent.element_data().window() {
        menu_bar::update_menu_bars(&mut window.inner.borrow_mut().menu_bars, &child, false);
    }

    // Remove the parent reference.
    child.inner.borrow_mut().element_data_mut().parent = None;

    GUMMY_TREE.with_borrow_mut(|gummy_tree| {
        let child_id = child.inner.borrow().element_data().layout.gummy_node_id;

        if let Some(child_id) = child_id {
            gummy_tree.unparent_node(child_id);
        }

        let parent_id = parent.element_data().layout.gummy_node_id;
        gummy_tree.mark_dirty(parent_id.unwrap());
    });

    fn remove_element_from_document(node: &DynElement, pointer_capture: Option<&RefCell<PointerCapture>>) {
        if let Some(pointer_capture) = pointer_capture {
            pointer_capture.borrow_mut().remove_element(&node.inner);
        }
        node.inner.borrow_mut().clear_focus();
        for child in &node.inner.borrow().element_data().children {
            remove_element_from_document(child, pointer_capture);
        }
    }

    remove_element_from_document(&child, parent.pointer_capture().as_deref());

    let mut child_element = child.inner.borrow_mut();
    detach_child(&mut *child_element);
    drop(child_element);

    parent.request_window_redraw();

    Ok(child)
}

pub(super) fn detach_child(child: &mut dyn ElementInternals) {
    crate::accessibility::detach_subtree(child);
    if child.element_data_mut().window.take().is_some() {
        child.on_removed_from_window();
    }
    scope::inherit(child, &ThemeContext::default());
}

pub(super) fn default_on_removed_from_window<T: ElementInternals + ?Sized>(element: &mut T) {
    if let Some(layout) = element.scroll_layout_mut() {
        layout.scroll_state.cancel_scroll();
    }
    for child in &element.element_data().children {
        let mut child = child.inner.borrow_mut();
        child.element_data_mut().window = None;
        child.on_removed_from_window();
    }
    if !element.element_data().animations.is_empty() {
        WindowInternal::cancel_element_animations(&element.element_data().me);
    }
}

/// Clears focus without queuing an unfocus event.
pub(crate) fn clear_focus<T: ElementInternals + ?Sized>(element: &mut T) -> bool {
    if !element.is_focused() {
        return false;
    }
    FOCUS.with_borrow_mut(|focus| *focus = None);
    let data = element.element_data_mut();
    if let Some(root) = data.access_root {
        data.access_tree.set_focus(root, Some(root));
    }
    restore_unfocused_outline(data);
    element.request_window_redraw();
    true
}

pub(super) fn restore_unfocused_outline(data: &mut ElementData) {
    if let Some(outline_color) = data.unfocused_outline_color.take() {
        data.style.set_outline_color(outline_color);
    }
    if let Some(outline_width) = data.unfocused_outline_width.take() {
        data.style.set_outline_width(outline_width);
    }
    data.apply_borders(data.applied_scale_factor);
}

pub fn apply_generic_container_layout(
    element: &mut dyn ElementInternals,
    gummy_tree: &mut GummyTree,
    z_index: &mut u32,
    scale_factor: f64,
) {
    let node = element.element_data_mut().layout.gummy_node_id.unwrap();
    let layout = gummy_tree.get_layout(node);
    let has_new_layout = gummy_tree.has_new_layout(node);

    element.element_data_mut().layout.has_new_layout = has_new_layout;
    if has_new_layout {
        element.resolve_box(layout, z_index);
        element.apply_borders(scale_factor);
        // For scroll changes from gummy;
        element.element_data_mut().apply_scroll(layout);
    }

    // For manual scroll updates.
    if !has_new_layout && element.element_data_mut().layout.scroll_state.is_new() {
        element.element_data_mut().apply_scroll(layout);
        element.element_data_mut().layout.scroll_state.mark_old();
    }

    if has_new_layout {
        gummy_tree.mark_seen(node);
    }
}

pub fn apply_generic_container_layout_non_dom(
    element: &mut ElementData,
    gummy_tree: &mut GummyTree,
    z_index: &mut u32,
    scale_factor: f64,
) {
    let node = element.layout.gummy_node_id.unwrap();
    let layout = gummy_tree.get_layout(node);
    let has_new_layout = gummy_tree.has_new_layout(node);

    element.layout.has_new_layout = has_new_layout;
    if has_new_layout {
        element.layout.resolve_box(layout, z_index);
        element.apply_borders(scale_factor);
        // For scroll changes from gummy;
        element.apply_scroll(layout);
    }

    // For manual scroll updates.
    if !has_new_layout && element.layout.scroll_state.is_new() {
        element.apply_scroll(layout);
        element.layout.scroll_state.mark_old();
    }

    if has_new_layout {
        gummy_tree.mark_seen(node);
    }
}

pub fn apply_generic_leaf_layout(
    element: &mut dyn ElementInternals,
    gummy_tree: &mut GummyTree,
    z_index: &mut u32,
    scale_factor: f64,
) {
    let node = element.element_data_mut().layout.gummy_node_id.unwrap();
    let layout = gummy_tree.get_layout(node);
    let has_new_layout = gummy_tree.has_new_layout(node);

    element.element_data_mut().layout.has_new_layout = has_new_layout;
    if has_new_layout {
        element.resolve_box(layout, z_index);
        element.apply_borders(scale_factor);
    }

    if has_new_layout {
        gummy_tree.mark_seen(node);
    }
}

pub fn draw_generic_container(
    element: &mut dyn ElementInternals,
    render_list: &mut RenderList,
    resource_manager: Arc<ResourceManager>,
    text_context: &mut TextContext,
    scale_factor: f64,
) {
    if !element.is_visible() {
        return;
    }

    element.maybe_start_overlay(render_list);

    if !element.element_data().layout.box_is_offscreen(render_list, scale_factor) {
        element.add_hit_testable(render_list, true, scale_factor);
        element.draw_borders(render_list, scale_factor);
    }
    element.maybe_start_layer(render_list, scale_factor);
    element.draw_children(render_list, resource_manager.clone(), scale_factor, text_context);
    element.maybe_end_layer(render_list);
    element.draw_scrollbar(render_list, scale_factor);

    element.maybe_end_overlay(render_list);
}

#[cfg(test)]
mod tests {
    use std::rc::Weak;

    use crate::elements::{Button, Container, Element, Window};

    use super::*;

    struct WindowCallbackSpy {
        element_data: ElementData,
        added_to_window_calls: usize,
        removed_from_window_calls: usize,
    }

    impl WindowCallbackSpy {
        fn new() -> Rc<RefCell<Self>> {
            let child = Rc::new_cyclic(|me: &Weak<RefCell<Self>>| {
                RefCell::new(Self {
                    element_data: ElementData::new(me.clone(), false),
                    added_to_window_calls: 0,
                    removed_from_window_calls: 0,
                })
            });
            child.borrow_mut().element_data.create_layout_node(None);
            child
        }
    }

    impl Drop for WindowCallbackSpy {
        fn drop(&mut self) {
            ElementInternals::drop(self);
        }
    }

    impl crate::elements::ElementData for WindowCallbackSpy {
        fn element_data(&self) -> &ElementData {
            &self.element_data
        }

        fn element_data_mut(&mut self) -> &mut ElementData {
            &mut self.element_data
        }
    }

    impl ElementInternals for WindowCallbackSpy {
        fn deep_clone(&self) -> DynElement {
            unreachable!()
        }

        fn apply_layout(&mut self, _: &mut GummyTree, _: &mut u32, _: &mut TextContext, _: f64) {}

        fn on_added_to_window(&mut self) {
            self.added_to_window_calls += 1;
        }

        fn on_removed_from_window(&mut self) {
            self.removed_from_window_calls += 1;
        }
    }

    #[test]
    fn push_child_when_child_has_no_parent_should_not_panic() {
        // blessed
        let parent = Container::new();
        let child = Container::new();

        parent.push_child(&child);

        assert!(child.get_parent().unwrap() == parent);
        assert!(parent.get_first_child().unwrap() == child);
    }

    #[test]
    fn push_child_when_parent_has_one_child_should_append_the_new_child() {
        // blessed
        let parent = Container::new();
        let first_child = Container::new();
        let new_child = Container::new();
        parent.push_child(&first_child);

        parent.push_child(&new_child);

        let children = parent.get_children();
        assert_eq!(children.len(), 2);
        assert!(children[0] == first_child);
        assert!(children[1] == new_child);
    }

    #[test]
    #[should_panic(expected = "child already has a parent")]
    fn push_child_when_child_already_has_a_parent_should_panic() {
        // blessed
        let first_parent = Container::new();
        let second_parent = Container::new();
        let child = Container::new();

        first_parent.push_child(&child);
        second_parent.push_child(child);
    }

    #[test]
    #[should_panic(expected = "a window cannot be a child")]
    fn push_child_when_child_is_a_window_should_panic() {
        // blessed
        let parent = Container::new();
        let window = Window::new("Test");

        parent.push_child(window);
    }

    #[test]
    fn push_child_when_parent_is_a_window_should_call_on_added_to_window_once() {
        // blessed
        let window = Window::new("Test");
        let child = WindowCallbackSpy::new();

        window.push_child(DynElement::new(child.clone()));

        assert_eq!(child.borrow().added_to_window_calls, 1);
    }

    #[test]
    fn push_child_when_adding_an_ancestor_should_call_on_added_to_window_once_for_the_leaf() {
        // blessed
        let window = Window::new("Test");
        let outer = Container::new();
        let middle = Container::new();
        let parent = Container::new();
        let leaf = WindowCallbackSpy::new();
        parent.push_child(DynElement::new(leaf.clone()));
        middle.push_child(parent);
        outer.push_child(middle);

        window.push_child(outer);

        assert_eq!(leaf.borrow().added_to_window_calls, 1);
    }

    #[test]
    fn push_child_when_parent_has_no_window_ancestor_should_not_call_on_added_to_window() {
        // blessed
        let root = Container::new();
        let parent = Container::new();
        root.push_child(&parent);
        let child = WindowCallbackSpy::new();

        parent.push_child(DynElement::new(child.clone()));

        assert_eq!(child.borrow().added_to_window_calls, 0);
    }

    #[test]
    fn remove_child_when_parent_has_one_child_should_leave_the_child_list_empty() {
        // blessed
        let parent = Container::new();
        let child = Container::new();
        parent.push_child(&child);

        parent.remove_child(child.as_dyn_element()).unwrap();

        assert!(parent.get_children().is_empty());
    }

    #[test]
    fn remove_child_when_removing_the_middle_child_should_clear_its_parent_window_and_siblings() {
        // blessed
        let window = Window::new("Test");
        let parent = Container::new();
        window.push_child(&parent);
        let middle = Container::new();
        parent.push_child(Container::new());
        parent.push_child(&middle);
        parent.push_child(Container::new());

        let removed = parent.remove_child(middle.as_dyn_element()).unwrap();

        assert!(removed.borrow().element_data().parent.is_none());
        assert!(removed.borrow().element_data().window.is_none());
        assert!(matches!(removed.get_previous_sibling(), Err(CraftError::ElementNotFound)));
        assert!(matches!(removed.get_next_sibling(), Err(CraftError::ElementNotFound)));
    }

    #[test]
    fn remove_child_when_child_is_attached_to_a_window_should_call_on_removed_from_window_once() {
        // blessed
        let window = Window::new("Test");
        let spy = WindowCallbackSpy::new();
        let child = DynElement::new(spy.clone());
        window.push_child(&child);

        window.remove_child(child).unwrap();

        assert_eq!(spy.borrow().removed_from_window_calls, 1);
    }

    #[test]
    fn remove_child_when_removing_an_ancestor_should_call_on_removed_from_window_once_for_the_leaf() {
        // blessed
        let window = Window::new("Test");
        let outer = Container::new();
        let middle = Container::new();
        let parent = Container::new();
        middle.push_child(&parent);
        outer.push_child(middle);
        window.push_child(&outer);
        let spy = WindowCallbackSpy::new();
        let child = DynElement::new(spy.clone());
        parent.push_child(&child);

        window.remove_child(outer.as_dyn_element()).unwrap();

        assert_eq!(spy.borrow().removed_from_window_calls, 1);
    }

    #[test]
    fn remove_child_when_child_is_focused_should_clear_its_focus() {
        // blessed
        let window = Window::new("Test");
        let parent = Container::new();
        let child = Button::new();
        window.push_child(&parent);
        parent.push_child(&child);
        child.focus_element();
        assert!(child.is_focused());

        parent.remove_child(child.as_dyn_element()).unwrap();

        assert!(!child.is_focused());
    }

    #[test]
    fn remove_child_when_a_descendant_is_focused_should_clear_its_focus() {
        // blessed
        let window = Window::new("Test");
        let outer = Container::new();
        let parent = Container::new();
        let child = Button::new();
        window.push_child(&outer);
        outer.push_child(&parent);
        parent.push_child(&child);
        child.focus_element();
        assert!(child.is_focused());

        window.remove_child(outer.as_dyn_element()).unwrap();

        assert!(!child.is_focused());
    }
}
