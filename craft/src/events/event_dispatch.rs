use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use craft_primitives::geometry::Point;
use craft_renderer::HitTestTargets;

use crate::app::{FOCUS, dequeue_event};
use crate::elements::{DynElement, Element, ElementInternals, Window};
use crate::events::click::ClickState;
use crate::events::helpers::{TargetPath, call_user_event_handlers, freeze_target_list, find_target, nearest_common_ancestor};
use crate::events::{ClickEvent, ContextRequestedEvent, Event, EventKind, PointerEnterEvent, PointerLeaveEvent};
use crate::events::{PointerButton, PointerId, PointerKind};
use crate::text::text_context::TextContext;

pub(super) fn dispatch_event(
    event: &mut EventKind,
    targets: &[Rc<RefCell<dyn ElementInternals>>],
    text_context: &mut TextContext,
) {
    // Capture Phase
    for current_target in targets.iter().rev() {
        event.base_mut().current_target = DynElement::new(current_target.clone());
        call_user_event_handlers(event, true);
        if event.is_propagation_stopped() {
            break;
        }
    }

    // Bubble phase
    if !event.is_propagation_stopped() {
        for current_target in targets.iter() {
            event.base_mut().current_target = DynElement::new(current_target.clone());
            call_user_event_handlers(event, false);
            if event.is_propagation_stopped() {
                break;
            }
        }
    }

    if !event.is_default_prevented() {
        // Call the default on_event element functions.
        for current_target in targets.iter() {
            event.base_mut().current_target = DynElement::new(current_target.clone());
            current_target.borrow_mut().on_event(event, text_context);
            if let EventKind::ContextRequested(request) = event
                && !request.is_default_prevented()
                && let Some(menu) = request.base().current_target.get_context_menu()
            {
                menu.show(&request.base().current_target, request.position);
                break;
            }
            if event.is_propagation_stopped() {
                break;
            }
        }
    }
}

pub(super) fn dispatch_event_once(event: &mut EventKind, text_context: &mut TextContext) {
    call_user_event_handlers(event, true);
    if !event.is_propagation_stopped() {
        call_user_event_handlers(event, false);
    }

    if !event.is_default_prevented() {
        let target = event.target();
        target.inner.borrow_mut().on_event(event, text_context);
    }
}

type ActivePress = (Weak<RefCell<dyn ElementInternals>>, u32);

/// Responsible for dispatching events.
pub(crate) struct EventDispatcher {
    /// A "frozen" target list used to diff against the current target list.
    /// This is useful for pointer enter, leave, etc.
    previous_targets: Vec<Weak<RefCell<dyn ElementInternals>>>,
    active_pointer_targets: HashMap<(PointerId, Option<PointerButton>), ActivePress>,
    last_press: Option<ClickState>,
    hit_test_targets: HitTestTargets,
}

impl EventDispatcher {
    /// Creates an event dispatcher and zeros out the previous target list.
    pub fn new() -> Self {
        Self {
            previous_targets: Default::default(),
            active_pointer_targets: HashMap::new(),
            last_press: None,
            hit_test_targets: HitTestTargets::default(),
        }
    }

    pub(crate) fn reset_click_sequence(&mut self) {
        self.last_press = None;
    }

    pub(crate) fn on_focus_lost(&mut self) {
        self.reset_click_sequence();
        self.active_pointer_targets.clear();
    }

    fn cancel_press(&mut self, pointer: PointerId, button: Option<PointerButton>) {
        if let Some(last) = &self.last_press
            && last.pointer_id == pointer
            && last.button == button
        {
            self.last_press = None;
        }
    }

    /// Take the renderer hit test targets.
    pub fn take_renderer_hit_test_targets(&mut self, targets: &mut HitTestTargets) {
        self.hit_test_targets.clear();
        std::mem::swap(&mut self.hit_test_targets, targets);
    }

    /// Dispatch queued events for the given window and return whether any were dispatched.
    pub(crate) fn dispatch_queued_events(&mut self, window: &Window, text_context: &mut TextContext) -> bool {
        let mut dispatched = false;
        while let Some(mut event) = dequeue_event(window.clone()) {
            let targets = freeze_target_list(event.target().inner);
            dispatch_event(&mut event, &targets, text_context);
            dispatched = true;
        }
        dispatched
    }

    /// Diffs the current and previous target lists and dispatches
    /// `pointer_leave` to any element that was present in the previous list
    /// but is not present in the current one.
    ///
    /// Note: This event does not bubble.
    pub(super) fn maybe_dispatch_pointer_leave(
        &self,
        pointer_id: PointerId,
        text_context: &mut TextContext,
        targets: &[Rc<RefCell<dyn ElementInternals>>],
    ) {
        for prev_target in self.previous_targets.iter() {
            let mut found = false;

            let prev_target = prev_target.upgrade();
            if prev_target.is_none() {
                continue;
            }
            let prev_target = prev_target.unwrap();

            let prev_target_id = prev_target.borrow().id();

            for target in targets.iter() {
                let target_id = target.borrow().id();

                if prev_target_id == target_id {
                    found = true;
                    break;
                }
            }

            // We had a prev target, but we don't in the new list. (PointerLeave)
            if !found {
                let mut event = EventKind::PointerLeave(PointerLeaveEvent::new(DynElement::new(prev_target.clone()), pointer_id));
                dispatch_event_once(&mut event, text_context);
            }
        }
    }

    fn prepare_pointer_button(
        &mut self,
        event: &mut EventKind,
        target: &Rc<RefCell<dyn ElementInternals>>,
    ) -> Option<Weak<RefCell<dyn ElementInternals>>> {
        match event {
            EventKind::PointerDown(button) => {
                let press = ClickState::press(self.last_press.as_ref(), target.borrow().id(), button);
                button.click_count = press.count;
                self.last_press = Some(press);
                self.active_pointer_targets.insert(
                    (button.pointer_id, button.button),
                    (Rc::downgrade(target), button.click_count),
                );
                None
            }
            EventKind::PointerUp(button) => {
                let key = (button.pointer_id, button.button);
                let ((pressed_id, _), (pressed_target, count)) = self.active_pointer_targets.remove_entry(&key)?;
                button.click_count = count;
                if !pressed_target.ptr_eq(&Rc::downgrade(target)) {
                    self.cancel_press(pressed_id, button.button);
                }
                // Android can change the primary flag as fingers lift.
                // Use the primary status from the start of the press.
                pressed_id.is_primary_pointer().then_some(pressed_target)
            }
            _ => None,
        }
    }

    fn maybe_dispatch_pointer_click(
        &self,
        window: &Window,
        pressed_target: Option<Weak<RefCell<dyn ElementInternals>>>,
        target_was_pointer_captured: bool,
        event_kind: &EventKind,
        text_context: &mut TextContext,
    ) {
        let EventKind::PointerUp(button) = event_kind else {
            return;
        };
        let Some(down_target) = pressed_target.and_then(|target| target.upgrade()) else {
            return;
        };
        let up_target = button.target().inner;
        let click_target = if target_was_pointer_captured {
            Some(up_target)
        } else {
            nearest_common_ancestor(&down_target, &up_target)
        };

        if let Some(target) = click_target {
            // Only synthesize requests for headless windows and backends that lack them.
            const NATIVE_CONTEXT_REQUESTS: bool = cfg!(any(
                windows,
                target_os = "macos",
                target_arch = "wasm32",
                all(unix, not(any(target_vendor = "apple", target_os = "android", target_os = "redox"))),
            ));
            let element = DynElement::new(target.clone());
            let mut event = match button.button {
                Some(PointerButton::Left) => EventKind::Click(ClickEvent::from_pointer(element, button)),
                Some(PointerButton::Right) if !NATIVE_CONTEXT_REQUESTS || window.inner.borrow().headless => {
                    EventKind::ContextRequested(ContextRequestedEvent::new(element, Some(button.position)))
                }
                _ => return,
            };
            dispatch_event(&mut event, &freeze_target_list(target), text_context);
        }
    }

    /// Diffs the current and previous target lists and dispatches
    /// `pointer_enter` to any element that exists in the current list
    /// but not in the previous one.
    ///
    /// Note: This event does not bubble.
    pub(super) fn maybe_dispatch_pointer_enter(
        &self,
        text_context: &mut TextContext,
        targets: &[Rc<RefCell<dyn ElementInternals>>],
    ) {
        for target in targets.iter().rev() {
            let mut found = false;
            let target_id = target.borrow().id();

            for prev_target in self.previous_targets.iter().rev() {
                let prev_target = prev_target.upgrade();
                if prev_target.is_none() {
                    continue;
                }
                let prev_target = prev_target.unwrap();
                let prev_target_id = prev_target.borrow().id();

                if prev_target_id == target_id {
                    found = true;
                    break;
                }
            }

            // We weren't in the prev target list, but we are in the new list. (PointerEnter)
            if !found {
                let mut event = EventKind::PointerEnter(PointerEnterEvent::new(DynElement::new(target.clone())));
                dispatch_event_once(&mut event, text_context);
            }
        }
    }

    /// Dispatches events.
    /// May emit multiple events from a single message (pointer enter, leave, etc.).
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_event(
        &mut self,
        event_kind: &mut EventKind,
        mouse_position: Option<Point>,
        root: Rc<RefCell<dyn ElementInternals>>,
        text_context: &mut TextContext,
    ) -> bool {
        let window = root
            .borrow()
            .element_data()
            .window
            .as_ref()
            .and_then(Weak::upgrade)
            .map(|inner| Window { inner })
            .expect("Could not get window");
        let pointer_capture = window.inner.borrow().pointer_capture.clone();

        // TODO: Should we do something when a non-touch pointer leaves the winit window?
        // Winit ends a canceled touch with PointerLeft and no release. A
        // normal tap has already removed its press before this notification.
        if let EventKind::PointerLeave(leave) = event_kind
            && matches!(leave.pointer_id.pointer_kind, PointerKind::Touch(_))
        {
            let key = (leave.pointer_id, Some(PointerButton::Left));
            if self.active_pointer_targets.remove(&key).is_some() {
                self.cancel_press(leave.pointer_id, Some(PointerButton::Left));
            }
            // Focus loss may already have cleared the press.
            pointer_capture.borrow_mut().release(&leave.pointer_id, text_context);
        }

        let mut targets = TargetPath::new();
        let mut is_pointer_captured = false;

        if event_kind.is_system_pointer_event()
            && let Some(pointer_id) = &event_kind.pointer_id()
        {
            let captured = pointer_capture.borrow().find_pointer_capture_target(event_kind, pointer_id);
            is_pointer_captured = captured.is_some();
            // Find the target and freeze the list, so the same set of elements are visited across sub event dispatches.
            let target = captured.unwrap_or_else(|| find_target(&root, mouse_position, &self.hit_test_targets));
            targets = freeze_target_list(target);
        } else if let EventKind::ContextRequested(request) = event_kind
            && request.position.is_some()
        {
            targets = freeze_target_list(find_target(&root, request.position, &self.hit_test_targets));
        } else if (event_kind.is_keyboard_event() || matches!(event_kind, EventKind::ContextRequested(_)))
            && let Some(focus) = FOCUS.with_borrow(|focus| focus.as_ref().and_then(Weak::upgrade))
        {
            let path = freeze_target_list(focus);
            // A native context request belongs to the window that received it.
            if event_kind.is_keyboard_event() || path.last().is_some_and(|node| Rc::ptr_eq(node, &root)) {
                targets = path;
            }
        }

        if targets.is_empty() {
            targets.push(root.clone());
        }

        let pressed_target = self.prepare_pointer_button(event_kind, &targets[0]);
        if event_kind.is_system_pointer_event() && let Some(pointer_id) = event_kind.pointer_id() {
            self.maybe_dispatch_pointer_leave(pointer_id, text_context, &targets);
            self.maybe_dispatch_pointer_enter(text_context, &targets);
        }

        event_kind.retarget(DynElement::new(targets[0].clone()));
        dispatch_event(event_kind, &targets, text_context);
        let prevent_defaults = event_kind.is_default_prevented();

        // NOTE: May dispatch gotpointercapture and lostpointercapture. Handles capturing and bubbling.
        // The event dispatch flow looks like this:
        // - pointer_event(capture), pointer_event(bubble) (Executed above)
        // - lostpointercapture(capture), lostpointercapture(bubble)
        // - gotpointercapture(capture), gotpointercapture(bubble)
        if event_kind.is_system_pointer_event()
            && let Some(pointer_id) = event_kind.pointer_id()
        {
            let buttons_still_pressed = self.active_pointer_targets.keys().any(|(id, _)| *id == pointer_id);
            let did_pointer_capture_change = pointer_capture.borrow_mut().maybe_handle_implicit_pointer_capture_release(
                event_kind,
                text_context,
                &pointer_id,
                buttons_still_pressed,
            );

            if did_pointer_capture_change {
                let captured = pointer_capture.borrow().find_pointer_capture_target(event_kind, &pointer_id);
                let target = captured.unwrap_or_else(|| find_target(&root, mouse_position, &self.hit_test_targets));
                targets = freeze_target_list(target);
                self.maybe_dispatch_pointer_leave(pointer_id, text_context, &targets);
                self.maybe_dispatch_pointer_enter(text_context, &targets);
            }
        }

        self.maybe_dispatch_pointer_click(&window, pressed_target, is_pointer_captured, event_kind, text_context);

        if event_kind.is_system_pointer_event() {
            self.previous_targets.clear();
            self.previous_targets.extend(targets.iter().map(Rc::downgrade));
        }

        // Handle Semantic Events (DropdownItemSelected, Click, and etc.)
        self.dispatch_queued_events(&window, text_context);

        prevent_defaults
    }
}
