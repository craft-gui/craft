use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gummy::AvailableSpace;
use issho::ExpandCollapseState::ExpandCollapseState;

use craft_logging::warn;
use craft_primitives::geometry::{Point, Rectangle, Size};

use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::HasWindowHandle;
use winit::window::{Window as WinitWindow, WindowAnchor, WindowAttributes, WindowConstraintAdjustment, WindowGravity, WindowPositioner, WindowType as WinitWindowType};

use super::{WeakWindow, Window, WindowInternal, WindowType};
use crate::app::{App, FOCUS, GUMMY_TREE};
use crate::elements::{DynElement, Element, ElementInternals};
use crate::events::{PointerButton, PointerButtonEvent};

/// Popup details.
pub(super) struct PopupState {
    /// The window that owns the popup.
    pub(super) owner: WeakWindow,
    /// Where to position the popup.
    pub(super) anchor: PopupAnchor,
    pub(super) content: PopupContent,
    /// The element which was focused prior to the popup opening.
    return_focus: Option<Weak<RefCell<dyn ElementInternals>>>,
}

/// Where to position the popup.
pub(crate) enum PopupAnchor {
    Point(Point),
    Below {
        bounds: Rectangle,
        trigger: issho::AccessKey,
    },
    RightOf {
        bounds: Rectangle,
        trigger: issho::AccessKey,
    },
}

impl PopupAnchor {
    pub(super) fn trigger(&self) -> Option<issho::AccessKey> {
        match *self {
            Self::Point(_) => None,
            Self::Below { trigger, .. } | Self::RightOf { trigger, .. } => Some(trigger),
        }
    }
}

pub(super) enum PopupContent {
    Popup(Size<f32>),
    Flyout {
        activate_on_open: bool,
        focus_lost: bool,
        on_activate: Rc<dyn Fn()>,
    },
}

impl PopupContent {
    pub(super) fn focus_lost(&self) -> bool {
        match self {
            Self::Flyout { focus_lost, .. } => *focus_lost,
            Self::Popup(_) => false,
        }
    }

    pub(super) fn set_focus_lost(&mut self, lost: bool) {
        if let Self::Flyout { focus_lost, .. } = self {
            *focus_lost = lost;
        }
    }

    pub(super) fn activate(&mut self, created: bool) -> Option<Rc<dyn Fn()>> {
        let Self::Flyout {
            activate_on_open,
            on_activate,
            ..
        } = self
        else {
            return None;
        };
        if !created {
            *activate_on_open = true;
            return None;
        }
        Some(on_activate.clone())
    }
}

fn measure_flyout(content: &DynElement, app: &App) -> Size<f32> {
    let node = content.borrow().element_data().layout.gummy_node_id();
    GUMMY_TREE.with_borrow_mut(|tree| {
        tree.compute_layout(
            node,
            gummy::Size {
                width: AvailableSpace::MaxContent,
                height: AvailableSpace::MaxContent,
            },
            app.text_context.borrow_mut().as_mut().unwrap(),
            app.resource_manager.clone(),
        );
        let size = tree.get_layout(node).size;
        Size::new(size.width.ceil().max(1.0), size.height.ceil().max(1.0))
    })
}

impl PopupState {
    pub(super) fn parent_flyout(&self) -> Option<Window> {
        let owner = self.owner.upgrade()?;
        (owner.window_type() == WindowType::Flyout).then_some(owner)
    }

    pub(super) fn create(
        &self,
        event_loop: &dyn ActiveEventLoop,
        attributes: WindowAttributes,
        size: Size<f32>,
    ) -> Option<Box<dyn WinitWindow>> {
        let owner = self.owner.upgrade()?;
        let active = match &self.content {
            PopupContent::Popup(_) => true,
            PopupContent::Flyout {
                activate_on_open, ..
            } => *activate_on_open,
        };
        let owner = owner.winit_window()?;
        let handle = owner.window_handle().ok()?;
        let (anchor, position, bounds, adjustment) = match self.anchor {
            PopupAnchor::Point(point) => (
                WindowAnchor::TopLeft,
                LogicalPosition::new(point.x, point.y),
                LogicalSize::new(1.0, 1.0),
                WindowConstraintAdjustment::all(),
            ),
            PopupAnchor::Below { bounds, .. } => (
                WindowAnchor::BottomLeft,
                LogicalPosition::new(bounds.left() as f64, bounds.top() as f64),
                LogicalSize::new(bounds.width() as f64, bounds.height() as f64),
                WindowConstraintAdjustment::FLIP_Y
                    | WindowConstraintAdjustment::SLIDE_X
                    | WindowConstraintAdjustment::RESIZE_Y,
            ),
            PopupAnchor::RightOf { bounds, .. } => {
                let parent = owner.surface_size().to_logical::<f64>(owner.scale_factor());
                (
                    WindowAnchor::TopRight,
                    LogicalPosition::new(0.0, bounds.top() as f64),
                    LogicalSize::new(parent.width, bounds.height() as f64),
                    WindowConstraintAdjustment::FLIP_X
                        | WindowConstraintAdjustment::SLIDE_Y
                        | WindowConstraintAdjustment::RESIZE_Y,
                )
            }
        };
        let attributes = attributes
            .with_window_type(WinitWindowType::Popup)
            .with_active(active)
            .with_decorations(false)
            .with_resizable(false)
            .with_surface_size(LogicalSize::new(size.width, size.height))
            .with_positioner(WindowPositioner::new(
                anchor,
                (position.into(), bounds.into()),
                LogicalPosition::new(0.0, 0.0).into(),
                WindowGravity::BottomRight,
                adjustment,
            ));
        // SAFETY: The owner is a live window on this event loop and stays alive through creation.
        let attributes = unsafe { attributes.with_parent_window(Some(handle.as_raw())) };
        event_loop
            .create_window(attributes)
            .inspect_err(|error| warn!("Cannot open popup: {error}"))
            .ok()
    }
}

pub(super) fn open(owner: &mut WindowInternal, anchor: PopupAnchor, content: PopupContent) -> Window {
    let window = Window::new_with_renderer("Popup", owner.renderer_type);
    {
        let mut inner = window.inner.borrow_mut();
        if let PopupContent::Popup(size) = &content {
            inner.window_size = *size;
        }
        inner.popup = Some(PopupState {
            owner: WeakWindow {
                inner: owner.element_data.window.clone().unwrap(),
            },
            anchor,
            content,
            return_focus: None,
        });
    }
    owner.popups.push(window.downgrade());
    window
}

pub(super) fn prepare(window: &mut WindowInternal, app: &App) {
    let Some(popup) = &window.popup else { return };
    if window.close_requested {
        return;
    }
    if popup
        .owner
        .upgrade()
        .is_none_or(|owner| owner.inner.borrow().close_requested)
    {
        window.close_requested = true;
    } else if let PopupContent::Popup(size) = &popup.content {
        window.window_size = *size;
    } else if let Some(content) = window.flyout_content() {
        window.window_size = measure_flyout(content, app);
    } else {
        window.close_requested = true;
    }
}

pub(super) fn on_created(window: &Window) {
    let mut inner = window.inner.borrow_mut();
    if !inner.close_requested
        && let Some(popup) = &mut inner.popup
        && let PopupContent::Flyout {
            activate_on_open,
            on_activate,
            ..
        } = &mut popup.content
    {
        popup.return_focus = FOCUS.with_borrow(Clone::clone);
        if *activate_on_open {
            let on_activate = on_activate.clone();
            drop(inner);
            on_activate();
        }
    }
}

pub(super) fn handle_pointer_down(window: &Window, button: &PointerButtonEvent) -> bool {
    if window.window_type() == WindowType::Flyout {
        return false;
    }
    let toggle = button.button == Some(PointerButton::Left)
        && window.inner.borrow().active_popup_trigger().is_some_and(|trigger| {
            trigger
                .get_computed_box_transformed()
                .border_rectangle()
                .contains(&button.position)
        });
    window.dismiss_popup();
    toggle
}

pub(super) fn dismiss(popup: Option<Window>) -> bool {
    let Some(popup) = popup else { return false };
    popup.close();
    popup.dismiss_popup();
    detach(&mut popup.inner.borrow_mut());
    true
}

fn detach(window: &mut WindowInternal) {
    let Some(content) = window.flyout_content() else { return };
    if window.winit_window.is_some() {
        crate::accessibility::popup_visibility_changed(content, false);
    }
    window.remove_all_children();
    let popup = window.popup.as_ref().unwrap();
    if let Some(key) = popup.anchor.trigger()
        && window
            .access_tree
            .get_node(key)
            .is_some_and(|node| node.expanded() == ExpandCollapseState::Expanded)
    {
        window.access_tree.set_expanded(key, ExpandCollapseState::Collapsed);
    }
    // Removing the focused row clears FOCUS. Don't steal it back from an outside click.
    if FOCUS.with_borrow(Option::is_none)
        && let Some(target) = popup.return_focus.as_ref().and_then(Weak::upgrade)
        && let Some(owner) = popup.owner.upgrade()
        && !owner.should_close()
        && let Ok(mut target) = target.try_borrow_mut()
        && target
            .element_data()
            .window
            .as_ref()
            .is_some_and(|window| window.ptr_eq(&popup.owner.inner))
        && target.is_visible()
        && let Some(key) = target.element_data().access_key
        && window.access_tree.get_node(key).is_some_and(|node| node.enabled())
    {
        target.focus();
    }
}

pub(super) fn close(window: &mut WindowInternal) {
    detach(window);
    if let Some(owner) = window.popup.as_ref().and_then(|popup| popup.owner.upgrade())
        && let Some(weak) = &window.element_data.window
    {
        let mut owner = owner.inner.borrow_mut();
        owner.popups.retain(|popup| !popup.inner.ptr_eq(weak));
        if owner
            .active_popup
            .as_ref()
            .is_some_and(|popup| popup.inner.ptr_eq(weak))
        {
            owner.active_popup = None;
        }
    }
}
