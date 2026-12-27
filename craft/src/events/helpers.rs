use std::cell::RefCell;
use std::rc::{Rc, Weak};

use smallvec::SmallVec;

use craft_primitives::geometry::Point;

use craft_renderer::HitTestTargets;

use crate::app::ELEMENTS;
use crate::elements::ElementInternals;
use crate::events::{Event, EventCallback, EventCallbackKind, EventKind};

pub(super) type TargetPath = SmallVec<[Rc<RefCell<dyn ElementInternals>>; 8]>;

/// Gather and "freeze" the elements we will visit.
pub(super) fn freeze_target_list(target: Rc<RefCell<dyn ElementInternals>>) -> TargetPath {
    let mut current_target = Some(target);
    let mut targets = TargetPath::new();
    while let Some(node) = current_target {
        current_target = node.borrow().parent().map(|parent| parent.inner);
        targets.push(node);
    }

    targets
}

pub(super) fn nearest_common_ancestor(
    a: &Rc<RefCell<dyn ElementInternals>>,
    b: &Rc<RefCell<dyn ElementInternals>>,
) -> Option<Rc<RefCell<dyn ElementInternals>>> {
    let a_targets = freeze_target_list(a.clone());
    let b_targets = freeze_target_list(b.clone());

    for b_target in b_targets {
        let b_id = b_target.borrow().id();

        if a_targets.iter().any(|a_target| a_target.borrow().id() == b_id) {
            return Some(b_target);
        }
    }

    None
}

/// Find the target that should be visited.
pub(super) fn find_target(
    root: &Rc<RefCell<dyn ElementInternals>>,
    mouse_position: Option<Point>,
    targets: &HitTestTargets,
) -> Rc<RefCell<dyn ElementInternals>> {
    let Some(position) = mouse_position else {
        return Rc::clone(root);
    };
    let scale = root.borrow().element_data().applied_scale_factor;
    let physical_position = Point::new(position.x * scale, position.y * scale);

    for item in targets.front_to_back() {
        if !item.rectangle.contains(&physical_position) {
            continue;
        }
        let node = ELEMENTS.with_borrow(|elements| elements.get(item.custom_id).and_then(Weak::upgrade));
        if let Some(node) = node && node.borrow().in_bounds(position) {
            return node;
        }
    }

    Rc::clone(root)
}

pub(super) fn call_user_event_handlers(event: &mut EventKind, capturing: bool) {
    let current_target = event.current_target();
    let callbacks = current_target.inner.borrow().element_data().event_callbacks.clone();

    for EventCallback {
        callback,
        capturing: callback_capturing,
    } in callbacks
    {
        if callback_capturing != capturing {
            continue;
        }

        match (&mut *event, callback) {
            (EventKind::PointerEnter(event), EventCallbackKind::PointerEnter(handler)) => handler(event),
            (EventKind::PointerLeave(event), EventCallbackKind::PointerLeave(handler)) => handler(event),
            (EventKind::Click(event), EventCallbackKind::Click(handler)) => handler(event),
            (EventKind::ContextRequested(event), EventCallbackKind::ContextRequested(handler)) => handler(event),
            (EventKind::Toggle(event), EventCallbackKind::Toggle(handler)) => handler(event),
            (EventKind::Custom(event), EventCallbackKind::Custom(handler)) => handler(event),
            (EventKind::Focus(event), EventCallbackKind::Focus(handler)) => handler(event),
            (EventKind::GotPointerCapture(event), EventCallbackKind::GotPointerCapture(handler))
            | (EventKind::LostPointerCapture(event), EventCallbackKind::LostPointerCapture(handler)) => {
                handler(event);
            }
            (EventKind::Scroll(event), EventCallbackKind::Scroll(handler)) => handler(event),
            (EventKind::Unfocus(event), EventCallbackKind::Unfocus(handler)) => handler(event),
            (EventKind::PointerUp(event), EventCallbackKind::PointerButtonUp(handler))
            | (EventKind::PointerDown(event), EventCallbackKind::PointerButtonDown(handler)) => handler(event),
            (EventKind::KeyDown(event), EventCallbackKind::KeyboardInput(handler))
            | (EventKind::KeyUp(event), EventCallbackKind::KeyboardInput(handler)) => handler(event),
            (EventKind::PointerMoved(event), EventCallbackKind::PointerMoved(handler)) => handler(event),
            (EventKind::DropdownItemSelected(event), EventCallbackKind::DropdownItemSelected(handler)) => {
                handler(event);
            }
            (EventKind::SliderValueChanged(event), EventCallbackKind::SliderValueChanged(handler)) => handler(event),
            (EventKind::RadioValueChanged(event), EventCallbackKind::RadioValueChanged(handler)) => handler(event),
            (EventKind::CalendarDateSelected(event), EventCallbackKind::CalendarDateSelected(handler)) => handler(event),
            (EventKind::CheckboxToggled(event), EventCallbackKind::CheckboxToggled(handler)) => handler(event),
            (EventKind::TextInputChanged(event), EventCallbackKind::TextInputChanged(handler)) => handler(event),
            (EventKind::TextInputSubmitted(event), EventCallbackKind::TextInputSubmitted(handler)) => handler(event),
            _ => {}
        }
    }
}
