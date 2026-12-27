use std::cell::RefCell;
use std::ops::Deref;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use issho::IsshoError;

use winit::window::Window;

use crate::elements::{DynElement, ElementInternals};
use crate::text::text_context::TextContext;

#[derive(Clone)]
pub struct CraftAccessTree {
    tree: issho::AccessTree<Arc<dyn Window>, Weak<RefCell<dyn ElementInternals>>>,
    pub(crate) text_context: Rc<RefCell<Option<TextContext>>>,
}

impl CraftAccessTree {
    pub(crate) fn new() -> Self {
        Self {
            tree: issho::AccessTree::new(),
            text_context: Rc::new(RefCell::new(None)),
        }
    }
}

impl Deref for CraftAccessTree {
    type Target = issho::AccessTree<Arc<dyn Window>, Weak<RefCell<dyn ElementInternals>>>;

    fn deref(&self) -> &Self::Target {
        &self.tree
    }
}

thread_local! {
    pub(crate) static ACCESS_TREE: CraftAccessTree = {
        let tree = CraftAccessTree::new();
        tree.set_framework_name("Craft");
        tree.set_native_platform();
        let text_context = tree.text_context.clone();
        tree.set_on_access_event(move |tree, node_id, event| -> Result<(), IsshoError> {
            let target = tree.get_node(node_id)
                .and_then(|node| node.context().and_then(Weak::upgrade))
                .map(DynElement::new)
                .ok_or(IsshoError::MissingAccessNode(node_id))?;
            target.dispatch_access_event(event)?;
            let window = target.borrow().element_data().window.as_ref().and_then(Weak::upgrade);
            if let Some(window) = window
                && let Some(context) = text_context.borrow_mut().as_mut()
            {
                crate::elements::Window { inner: window }.dispatch_queued_events(context);
            }
            Ok(())
        });
        tree
    };
}

pub(crate) fn access_tree() -> CraftAccessTree {
    ACCESS_TREE.with(Clone::clone)
}

// A named container is a group. ARIA prohibits naming a purely generic container.
// https://www.w3.org/TR/wai-aria-1.2/#namefromprohibited
pub(crate) fn prepare_label_target(tree: &CraftAccessTree, key: issho::AccessKey) {
    if let Some(mut node) = tree.get_node_mut(key)
        && node.role() == issho::Role::GenericContainer
    {
        node.set_role(issho::Role::Group);
    }
}

pub(crate) fn set_subtree_context(
    element: &mut dyn ElementInternals,
    tree: &CraftAccessTree,
    root: issho::AccessKey,
    scale_factor: f64,
) {
    {
        let data = element.element_data_mut();
        data.access_tree = tree.clone();
        data.access_root = Some(root);
        data.access_scale_factor = scale_factor;
    }

    for child in element.element_data().children.clone() {
        set_subtree_context(&mut *child.inner.borrow_mut(), tree, root, scale_factor);
    }
}

pub(crate) fn reparent_subtree(
    element: &mut dyn ElementInternals,
    tree: &CraftAccessTree,
    parent: issho::AccessKey,
    root: issho::AccessKey,
    scale_factor: f64,
) {
    let key = {
        let data = element.element_data();
        assert!(
            data.access_tree.ptr_eq(tree),
            "elements from different accessibility trees cannot be reparented"
        );
        data.access_key.expect("element accessibility node was not created")
    };
    tree.append_child(parent, key);
    set_subtree_context(element, tree, root, scale_factor);
}

pub(crate) fn detach_subtree(element: &mut dyn ElementInternals) {
    let (tree, key) = {
        let data = element.element_data();
        (data.access_tree.clone(), data.access_key)
    };
    if let Some(key) = key {
        tree.detach_node(key);
        let scale_factor = element.element_data().access_scale_factor;
        set_subtree_context(element, &tree, key, scale_factor);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use issho::{AccessEvent, IsshoError};

    use craft_primitives::NonNegativeF32;
    use craft_primitives::geometry::{Affine, Size};

    use crate::app::{dequeue_event, queue_event};
    use crate::drivers::headless::run;
    use crate::elements::{
        Button, Container, ContextMenu, ContextMenuItem, DynElement, Element, ElementData as _, ElementInternals, Text, Window,
    };
    use crate::events::{ClickEvent, ClickTrigger, Event, EventKind};
    use crate::text::text_context::TextContext;

    #[test]
    fn context_menu_request_defers_to_issho_until_the_menu_owner_is_reached() {
        run("Accessible context menu", |test| {
            let window = Window::new("Owner");
            let host = Container::new();
            let child = Button::new();
            let menu = ContextMenu::new();
            host.set_context_menu(&menu);
            host.push_child(&child);
            window.push_child(&host);
            test.open(&window, Size::new(320.0, 240.0));

            let tree = window.inner.borrow().access_tree.clone();
            let key = child.inner.borrow().element_data().access_key.unwrap();
            assert!(matches!(
                tree.dispatch_access_event(key, AccessEvent::ShowContextMenu),
                Err(IsshoError::NoContextMenu)
            ));
            assert!(menu.get_parent().is_err());

            let parent = tree.get_parent(key).unwrap();
            assert!(tree.dispatch_access_event(parent, AccessEvent::ShowContextMenu).is_ok());
            test.drive();
            assert!(menu.is_focused());
        });
    }

    #[test]
    fn submenu_accessibility_actions_keep_focus_and_expansion_in_sync() {
        use issho::ExpandCollapseState::ExpandCollapseState::{Collapsed, Expanded, LeafNode};

        run("Accessible submenu", |test| {
            let window = Window::new("Owner");
            let menu = ContextMenu::column();
            let branch = ContextMenuItem::row();
            let submenu = ContextMenu::column();
            let command = ContextMenuItem::row();
            let invoked = Rc::new(Cell::new(false));
            let clicked = invoked.clone();
            command.add_click_listener(move |event| clicked.set(matches!(event.trigger, ClickTrigger::Accessibility)));
            submenu.push_child(&command);
            branch.set_context_menu(&submenu);
            menu.push_child(&branch);
            test.open(&window, Size::new(320.0, 240.0));
            menu.show(&window, None);
            test.drive();

            let tree = window.inner.borrow().access_tree.clone();
            let key = branch.inner.borrow().element_data().access_key.unwrap();
            let state = || tree.get_node(key).unwrap().expanded();
            assert_eq!(state(), Collapsed);
            assert!(tree.is_focused(key));
            assert!(tree.dispatch_access_event(key, AccessEvent::Expand).is_ok());
            test.drive();
            assert_eq!(state(), Expanded);
            assert!(command.is_focused());
            assert!(tree.dispatch_access_event(key, AccessEvent::Collapse).is_ok());
            test.drive();
            assert_eq!(state(), Collapsed);
            assert!(tree.is_focused(key));

            assert!(tree.dispatch_access_event(key, AccessEvent::ShowContextMenu).is_ok());
            test.drive();
            let leaf = command.inner.borrow().element_data().access_key.unwrap();
            assert!(tree.dispatch_access_event(leaf, AccessEvent::Invoke).is_ok());
            test.drive();
            assert!(invoked.get());
            assert!(menu.get_parent().is_err() && submenu.get_parent().is_err());
            assert_eq!(state(), Collapsed);
            branch.set_context_menu(None);
            assert_eq!(state(), LeafNode);
        });
    }

    #[test]
    fn context_menu_listener_can_handle_an_accessibility_request_without_a_pointer() {
        run("Accessible context request", |test| {
            let window = Window::new("Owner");
            let button = Button::new();
            let menu = ContextMenu::new();
            window.set_context_menu(&menu);
            window.push_child(&button);
            let calls = Rc::new(Cell::new(0));
            button.add_context_requested_listener({
                let calls = calls.clone();
                move |event| {
                    assert!(event.position.is_none());
                    assert!(event.target() == event.current_target());
                    event.prevent_default();
                    calls.set(calls.get() + 1);
                }
            });
            test.open(&window, Size::new(320.0, 240.0));

            let tree = window.inner.borrow().access_tree.clone();
            let key = button.inner.borrow().element_data().access_key.unwrap();
            assert!(tree.dispatch_access_event(key, AccessEvent::ShowContextMenu).is_ok());
            assert_eq!(calls.get(), 1);
            assert!(menu.get_parent().is_err());
        });
    }

    #[test]
    fn access_events_drain_every_queued_event() {
        let window = Window::new("Accessibility test");
        let other_window = Window::new("Other window");
        let button = Button::new();
        window.inner.borrow_mut().push(DynElement::new(button.inner.clone()));
        let (tree, key) = {
            let button = button.inner.borrow();
            let data = button.element_data();
            (data.access_tree.clone(), data.access_key.unwrap())
        };
        *tree.text_context.borrow_mut() = Some(TextContext::default());

        let target: Rc<RefCell<dyn ElementInternals>> = button.inner.clone();
        let target = Rc::downgrade(&target);
        let click_count = Rc::new(Cell::new(0));
        button.inner.borrow_mut().on_click({
            let click_count = click_count.clone();
            Rc::new(move |_event| {
                let next_count = click_count.get() + 1;
                click_count.set(next_count);
                if next_count == 1 {
                    let target = target.upgrade().expect("button should still be alive");
                    queue_event(EventKind::Click(ClickEvent::new(
                        DynElement::new(target),
                        ClickTrigger::Programmatic,
                    )));
                }
            })
        });

        let other_target = DynElement::new(other_window.inner.clone());
        queue_event(EventKind::Click(ClickEvent::new(other_target.clone(), ClickTrigger::Programmatic)));
        queue_event(EventKind::Click(ClickEvent::new(other_target, ClickTrigger::Accessibility)));

        let result = tree.dispatch_access_event(key, AccessEvent::Invoke);
        let pending = dequeue_event(window);
        let other_pending = (dequeue_event(other_window.clone()), dequeue_event(other_window.clone()), dequeue_event(other_window));
        assert!(result.is_ok());
        assert_eq!(click_count.get(), 2);
        assert!(pending.is_none());
        assert!(matches!(other_pending, (
            Some(EventKind::Click(ClickEvent { trigger: ClickTrigger::Programmatic, .. })),
            Some(EventKind::Click(ClickEvent { trigger: ClickTrigger::Accessibility, .. })),
            None,
        )));

        *tree.text_context.borrow_mut() = None;
    }

    #[test]
    fn accessibility_label_updates_the_retained_name() {
        let button = Button::new();
        button.set_accessibility_label("Save changes");
        let (tree, key) = {
            let button = button.inner.borrow();
            let data = button.element_data();
            (data.access_tree.clone(), data.access_key.unwrap())
        };

        assert_eq!(tree.get_node(key).unwrap().label(), "Save changes");

        button.set_accessibility_label("Submit");

        assert_eq!(tree.get_node(key).unwrap().label(), "Submit");
    }

    #[test]
    fn text_name_changes_are_retained_immediately() {
        let text = Text::new("before");
        let detached_key = text.inner.borrow().element_data().access_key.unwrap();
        let detached_tree = text.inner.borrow().element_data().access_tree.clone();
        assert!(detached_tree.contains_node(detached_key));
        assert_eq!(detached_tree.get_node(detached_key).unwrap().text_content(), "before");

        let window = Window::new("Accessibility test");
        window.inner.borrow_mut().push(DynElement::new(text.inner.clone()));

        let node = text.inner.borrow().element_data().access_key.unwrap();
        assert_eq!(node, detached_key);
        let tree = window.inner.borrow().access_tree.clone();
        assert_eq!(tree.get_node(node).unwrap().text_content(), "before");

        text.inner.borrow_mut().set_text("after");

        assert_eq!(tree.get_node(node).unwrap().text_content(), "after");
    }

    #[test]
    fn reparenting_preserves_the_existing_accessibility_node() {
        let window = Window::new("Accessibility test");
        let text = Text::new("child");
        let child = text.inner.clone();
        window.inner.borrow_mut().push(DynElement::new(child.clone()));

        let node = child.borrow().element_data().access_key.unwrap();
        let tree = window.inner.borrow().access_tree.clone();
        assert!(tree.contains_node(node));

        let child = window.inner.borrow_mut().remove_child(DynElement::new(child)).unwrap();
        assert_eq!(child.inner.borrow().element_data().access_key, Some(node));
        assert!(tree.contains_node(node));

        window.inner.borrow_mut().push(child);
        assert_eq!(text.inner.borrow().element_data().access_key, Some(node));
    }

    #[test]
    fn child_node_survives_its_detached_parent() {
        let parent = Container::new();
        let text = Text::new("child");
        parent.inner.borrow_mut().push(DynElement::new(text.inner.clone()));
        let key = text.inner.borrow().element_data().access_key.unwrap();
        let tree = text.inner.borrow().element_data().access_tree.clone();

        drop(parent);

        assert!(tree.contains_node(key));
        let new_parent = Container::new();
        new_parent.inner.borrow_mut().push(DynElement::new(text.inner.clone()));
        assert_eq!(text.inner.borrow().element_data().access_key, Some(key));
    }

    #[test]
    fn deep_clone_creates_a_distinct_retained_node() {
        let text = Text::new("clone me");
        let original_key = text.inner.borrow().element_data().access_key.unwrap();
        let clone = text.inner.borrow().deep_clone();
        let clone_key = clone.inner.borrow().element_data().access_key.unwrap();
        let tree = text.inner.borrow().element_data().access_tree.clone();

        assert_ne!(clone_key, original_key);
        assert_eq!(tree.get_node(clone_key).unwrap().text_content(), "clone me");
    }

    #[test]
    fn semantic_changes_do_not_rebuild_layout_bounds() {
        let container = Container::new();
        let (tree, key) = {
            let mut inner = container.inner.borrow_mut();
            let data = inner.element_data_mut();
            data.layout.computed_box.set_size(Size::new(
                NonNegativeF32::new(20.0).unwrap(),
                NonNegativeF32::new(30.0).unwrap(),
            ));
            data.layout.update_render_state(Affine::translate((4.0, 6.0)), None);
            data.set_accessibility_bounds_from_layout(2.0);
            (data.access_tree.clone(), data.access_key.unwrap())
        };

        let bounds = tree.get_node(key).unwrap().bounding_rect();
        assert_eq!(bounds, issho::AccessRect::new(8.0, 12.0, 40.0, 60.0));

        container
            .inner
            .borrow_mut()
            .element_data_mut()
            .set_accessibility_label("container");

        assert_eq!(tree.get_node(key).unwrap().bounding_rect(), bounds);
    }

    #[test]
    fn regaining_native_window_focus_restores_the_retained_focus() {
        let window = Window::new("Accessibility focus test");
        let root = window.inner.borrow().element_data().access_key.unwrap();
        let tree = window.inner.borrow().access_tree.clone();
        window.inner.borrow_mut().focus();

        window.on_focused(false);
        assert_eq!(tree.get_focus(root), None);

        window.on_focused(true);
        assert_eq!(tree.get_focus(root), Some(root));
    }
}
