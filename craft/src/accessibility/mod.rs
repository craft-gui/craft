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

pub(crate) fn popup_visibility_changed(content: &DynElement, visible: bool) {
    let content = content.borrow();
    let data = content.element_data();
    if let Some(key) = data.access_key
        && data
            .access_tree
            .get_node(key)
            .is_some_and(|node| node.role() == issho::Role::Menu)
    {
        data.access_tree.notify_menu_visibility_changed(key, visible);
    }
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
