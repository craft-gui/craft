//! Typed events and event dispatch controls.
//!
//! Import [`Event`] to use the behavior shared by every concrete event type,
//! such as [`Event::stop_propagation`] and [`Event::prevent_default`].

pub use winit::event::{ElementState, Ime, Modifiers, MouseButton, MouseButton as PointerButton, MouseScrollDelta as ScrollDelta, PointerKind, DeviceId};
pub use winit::keyboard::{Key, KeyCode as Code, KeyLocation as Location, ModifiersState as KeyboardModifiers, NamedKey};

pub use crate::events::mouse_wheel::MouseWheel;
pub use crate::events::shortcut::Shortcut;

pub(crate) use event_dispatch::EventDispatcher;

use std::any::Any;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use craft_primitives::geometry::Point;

use winit::dpi::{LogicalPosition, PhysicalPosition};
use winit::event::{ButtonSource, KeyEvent, PointerSource};

use crate::elements::DynElement;
use crate::text::text_context::TextContext;

pub(crate) mod pointer_capture;

mod click;
mod event_dispatch;
mod helpers;
mod mouse_wheel;
mod shortcut;

/// Pointer Info similar to the web's PointerId.
#[derive(Clone, Copy, Debug, Eq)]
pub struct PointerId {
    device_id: Option<DeviceId>,
    pub pointer_kind: PointerKind,
    primary: bool,
}

impl PartialEq for PointerId {
    fn eq(&self, other: &Self) -> bool {
        self.device_id == other.device_id && self.pointer_kind == other.pointer_kind
    }
}

impl Hash for PointerId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.device_id.hash(state);
        self.pointer_kind.hash(state);
    }
}

impl PointerId {
    pub fn new(device_id: Option<DeviceId>, pointer_kind: PointerKind, primary: bool) -> Self {
        Self {
            device_id,
            pointer_kind,
            primary,
        }
    }

    pub fn is_primary_pointer(&self) -> bool {
        self.primary
    }

    pub(crate) fn from_source(device_id: Option<DeviceId>, source: &PointerSource, primary: bool) -> Self {
        let pointer_id = match source {
            PointerSource::Mouse => PointerKind::Mouse,
            PointerSource::Touch { finger_id, .. } => PointerKind::Touch(*finger_id),
            PointerSource::TabletTool { kind, .. } => PointerKind::TabletTool(*kind),
            PointerSource::Unknown => PointerKind::Unknown,
            _ => PointerKind::Unknown,
        };
        Self::new(device_id, pointer_id, primary)
    }

    pub(crate) fn from_button(device_id: Option<DeviceId>, source: &ButtonSource, primary: bool) -> Self {
        let pointer_id = match source {
            ButtonSource::Mouse(_) => PointerKind::Mouse,
            ButtonSource::Touch { finger_id, .. } => PointerKind::Touch(*finger_id),
            ButtonSource::TabletTool { kind, .. } => PointerKind::TabletTool(*kind),
            ButtonSource::Unknown(_) => PointerKind::Unknown,
            _ => PointerKind::Unknown,
        };
        Self::new(device_id, pointer_id, primary)
    }
}

/// Position and scale information attached to a pointer event.
#[derive(Clone, Debug, PartialEq)]
pub struct PointerState {
    pub position: PhysicalPosition<f64>,
    pub scale_factor: f64,
}

impl PointerState {
    pub(crate) fn new(position: PhysicalPosition<f64>, scale_factor: f64) -> Self {
        Self {
            position,
            scale_factor,
        }
    }

    pub fn logical_point(&self) -> Point {
        let position = self.logical_position();
        Point::new(position.x, position.y)
    }

    pub fn logical_position(&self) -> LogicalPosition<f64> {
        self.position.to_logical(self.scale_factor)
    }
}

/// State shared by every Craft event.
#[derive(Clone)]
pub struct BaseEvent {
    target: DynElement,
    current_target: DynElement,
    propagation_stopped: bool,
    default_prevented: bool,
}

impl BaseEvent {
    pub fn new(target: DynElement) -> Self {
        Self {
            target: target.clone(),
            current_target: target,
            propagation_stopped: false,
            default_prevented: false,
        }
    }

    fn retarget(&mut self, target: DynElement) {
        self.target = target.clone();
        self.current_target = target;
    }
}

/// Behavior shared by every concrete Craft event.
///
/// This trait must be in scope to call its methods on a concrete event.
pub trait Event {
    #[doc(hidden)]
    fn base(&self) -> &BaseEvent;

    #[doc(hidden)]
    fn base_mut(&mut self) -> &mut BaseEvent;

    /// Returns the element at which the event was originally dispatched.
    fn target(&self) -> DynElement {
        self.base().target.clone()
    }

    /// Returns the element whose handlers are currently being invoked.
    fn current_target(&self) -> DynElement {
        self.base().current_target.clone()
    }

    /// Stops the event from reaching any remaining elements.
    fn stop_propagation(&mut self) {
        self.base_mut().propagation_stopped = true;
    }

    /// Prevents Craft's default handling for the event.
    fn prevent_default(&mut self) {
        self.base_mut().default_prevented = true;
    }

    /// Returns whether propagation has been stopped.
    fn is_propagation_stopped(&self) -> bool {
        self.base().propagation_stopped
    }

    /// Returns whether default handling has been prevented.
    fn is_default_prevented(&self) -> bool {
        self.base().default_prevented
    }
}

/// What caused a click event.
#[derive(Clone, Debug)]
pub enum ClickTrigger {
    Pointer {
        button: Option<PointerButton>,
        position: Point,
    },
    Keyboard {
        key: Key,
    },
    Accessibility,
    Programmatic,
}

#[derive(Clone)]
pub struct ClickEvent {
    base: BaseEvent,
    pub trigger: ClickTrigger,
    click_count: u32,
}

/// A request to show a context menu, with a logical position for pointer input.
#[derive(Clone)]
pub struct ContextRequestedEvent {
    base: BaseEvent,
    pub position: Option<Point>,
}

/// Sent after a [`Collapsible`](crate::elements::Collapsible) toggles.
#[derive(Clone)]
pub struct ToggleEvent {
    base: BaseEvent,
    collapsed: bool,
}

impl ClickEvent {
    pub fn new(target: DynElement, trigger: ClickTrigger) -> Self {
        Self {
            base: BaseEvent::new(target),
            trigger,
            click_count: 1,
        }
    }

    fn from_pointer(target: DynElement, release: &PointerButtonEvent) -> Self {
        Self {
            base: BaseEvent::new(target),
            trigger: ClickTrigger::Pointer {
                button: release.button,
                position: release.position,
            },
            click_count: release.click_count,
        }
    }

    pub fn click_count(&self) -> u32 {
        self.click_count
    }
}

impl ContextRequestedEvent {
    pub fn new(target: DynElement, position: Option<Point>) -> Self {
        Self {
            base: BaseEvent::new(target),
            position,
        }
    }
}

impl ToggleEvent {
    pub fn new(target: DynElement, collapsed: bool) -> Self {
        Self {
            base: BaseEvent::new(target),
            collapsed,
        }
    }

    pub fn collapsed(&self) -> bool {
        self.collapsed
    }
}

#[derive(Clone)]
pub struct PointerButtonEvent {
    base: BaseEvent,
    click_count: u32,
    pub button: Option<PointerButton>,
    pub position: Point,
    pub pointer_id: PointerId,
    pub state: PointerState,
}

impl PointerButtonEvent {
    pub fn new(target: DynElement, button: Option<PointerButton>, pointer: PointerId, state: PointerState) -> Self {
        let position = state.logical_point();

        Self {
            base: BaseEvent::new(target),
            click_count: 1,
            button,
            position,
            pointer_id: pointer,
            state,
        }
    }

    pub fn click_count(&self) -> u32 {
        self.click_count
    }
}

#[derive(Clone)]
pub struct KeyboardEvent {
    base: BaseEvent,
    pub state: ElementState,
    pub key: Key,
    pub code: Code,
    pub location: Location,
    pub modifiers: KeyboardModifiers,
    pub repeat: bool,
    pub is_composing: bool,
}

impl KeyboardEvent {
    pub fn new(target: DynElement, event: KeyEvent, modifiers: KeyboardModifiers, is_composing: bool) -> Self {
        Self {
            base: BaseEvent::new(target),
            state: event.state,
            key: event.logical_key,
            code: event.physical_key.into(),
            location: event.location,
            modifiers,
            repeat: event.repeat,
            is_composing,
        }
    }
}

/// A semantic scroll notification.
#[derive(Clone)]
pub struct ScrollEvent {
    base: BaseEvent,
}

impl ScrollEvent {
    pub fn new(target: DynElement) -> Self {
        Self {
            base: BaseEvent::new(target),
        }
    }
}

/// An element gaining focus.
#[derive(Clone)]
pub struct FocusEvent {
    base: BaseEvent,
}

impl FocusEvent {
    pub fn new(target: DynElement) -> Self {
        Self {
            base: BaseEvent::new(target),
        }
    }
}

/// An element losing focus.
#[derive(Clone)]
pub struct UnfocusEvent {
    base: BaseEvent,
}

impl UnfocusEvent {
    pub fn new(target: DynElement) -> Self {
        Self {
            base: BaseEvent::new(target),
        }
    }
}

/// A pointer entering an element.
#[derive(Clone)]
pub struct PointerEnterEvent {
    base: BaseEvent,
}

impl PointerEnterEvent {
    pub fn new(target: DynElement) -> Self {
        Self {
            base: BaseEvent::new(target),
        }
    }
}

/// A pointer leaving an element.
#[derive(Clone)]
pub struct PointerLeaveEvent {
    base: BaseEvent,
    pub pointer_id: PointerId,
}

impl PointerLeaveEvent {
    pub fn new(target: DynElement, pointer_id: PointerId) -> Self {
        Self {
            base: BaseEvent::new(target),
            pointer_id,
        }
    }
}

#[derive(Clone)]
pub struct PointerCaptureEvent {
    base: BaseEvent,
    pub pointer_id: PointerId,
}

impl PointerCaptureEvent {
    pub fn new(target: DynElement, pointer_id: PointerId) -> Self {
        Self {
            base: BaseEvent::new(target),
            pointer_id,
        }
    }
}

#[derive(Clone)]
pub struct PointerMovedEvent {
    base: BaseEvent,
    pub pointer_id: PointerId,
    pub current: PointerState,
    pub coalesced: Vec<PointerState>,
    pub predicted: Vec<PointerState>,
}

impl PointerMovedEvent {
    pub fn new(target: DynElement, pointer: PointerId, current: PointerState) -> Self {
        Self {
            base: BaseEvent::new(target),
            pointer_id: pointer,
            current,
            coalesced: Vec::new(),
            predicted: Vec::new(),
        }
    }
}

#[derive(Clone)]
pub struct PointerScrollEvent {
    base: BaseEvent,
    pub pointer_id: PointerId,
    pub delta: ScrollDelta,
    pub state: PointerState,
}

impl PointerScrollEvent {
    pub fn new(target: DynElement, pointer: PointerId, delta: ScrollDelta, state: PointerState) -> Self {
        Self {
            base: BaseEvent::new(target),
            pointer_id: pointer,
            delta,
            state,
        }
    }
}

#[derive(Clone)]
pub struct ImeEvent {
    base: BaseEvent,
    pub ime: Ime,
}

impl ImeEvent {
    pub fn new(target: DynElement, ime: Ime) -> Self {
        Self {
            base: BaseEvent::new(target),
            ime,
        }
    }
}

#[derive(Clone)]
pub struct TextInputChangedEvent {
    base: BaseEvent,
    pub value: String,
}

impl TextInputChangedEvent {
    pub fn new(target: DynElement, value: String) -> Self {
        Self {
            base: BaseEvent::new(target),
            value,
        }
    }
}

#[derive(Clone)]
pub struct TextInputSubmittedEvent {
    base: BaseEvent,
    pub value: String,
}

impl TextInputSubmittedEvent {
    pub fn new(target: DynElement, value: String) -> Self {
        Self {
            base: BaseEvent::new(target),
            value,
        }
    }
}

#[derive(Clone)]
pub struct LinkClickedEvent {
    base: BaseEvent,
    pub url: String,
}

impl LinkClickedEvent {
    pub fn new(target: DynElement, url: String) -> Self {
        Self {
            base: BaseEvent::new(target),
            url,
        }
    }
}

#[derive(Clone)]
pub struct DropdownToggledEvent {
    base: BaseEvent,
    pub is_open: bool,
}

impl DropdownToggledEvent {
    pub fn new(target: DynElement, is_open: bool) -> Self {
        Self {
            base: BaseEvent::new(target),
            is_open,
        }
    }
}

#[derive(Clone)]
pub struct DropdownItemSelectedEvent {
    base: BaseEvent,
    pub index: usize,
}

impl DropdownItemSelectedEvent {
    pub fn new(target: DynElement, index: usize) -> Self {
        Self {
            base: BaseEvent::new(target),
            index,
        }
    }
}

#[derive(Clone)]
pub struct SwitchToggledEvent {
    base: BaseEvent,
    pub toggled: bool,
}

impl SwitchToggledEvent {
    pub fn new(target: DynElement, toggled: bool) -> Self {
        Self {
            base: BaseEvent::new(target),
            toggled,
        }
    }
}

#[derive(Clone)]
pub struct SliderValueChangedEvent {
    base: BaseEvent,
    pub value: f64,
}

impl SliderValueChangedEvent {
    pub fn new(target: DynElement, value: f64) -> Self {
        Self {
            base: BaseEvent::new(target),
            value,
        }
    }
}

#[derive(Clone)]
pub struct RadioValueChangedEvent {
    base: BaseEvent,
    pub value: Rc<RefCell<String>>,
}

impl RadioValueChangedEvent {
    pub fn new(target: DynElement, value: Rc<RefCell<String>>) -> Self {
        Self {
            base: BaseEvent::new(target),
            value,
        }
    }
}

#[derive(Clone)]
pub struct CalendarDateSelectedEvent {
    base: BaseEvent,
    pub date: jiff::civil::Date,
}

impl CalendarDateSelectedEvent {
    pub fn new(target: DynElement, date: jiff::civil::Date) -> Self {
        Self {
            base: BaseEvent::new(target),
            date,
        }
    }
}

#[derive(Clone)]
pub struct CheckboxToggledEvent {
    base: BaseEvent,
    pub label: String,
    pub status: bool,
}

impl CheckboxToggledEvent {
    pub fn new(target: DynElement, label: String, status: bool) -> Self {
        Self {
            base: BaseEvent::new(target),
            label,
            status,
        }
    }
}

/// A type-erased application-defined event.
#[derive(Clone)]
pub struct CustomEvent {
    base: BaseEvent,
    pub data: Arc<UserEventData>,
}

impl CustomEvent {
    pub fn new<T>(target: DynElement, detail: T) -> Self
    where
        T: Any + 'static,
    {
        Self {
            base: BaseEvent::new(target),
            data: Arc::new(detail),
        }
    }

    pub fn from_arc(target: DynElement, detail: Arc<UserEventData>) -> Self {
        Self {
            base: BaseEvent::new(target),
            data: detail,
        }
    }

    pub fn data<T: Any>(&self) -> Option<&T> {
        self.data.downcast_ref()
    }
}

impl Event for ClickEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for ContextRequestedEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for ToggleEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for PointerButtonEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for KeyboardEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for ScrollEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for FocusEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for UnfocusEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for PointerCaptureEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for PointerEnterEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for PointerLeaveEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for PointerMovedEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for PointerScrollEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for ImeEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for TextInputChangedEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for TextInputSubmittedEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for LinkClickedEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for DropdownToggledEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for DropdownItemSelectedEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for SwitchToggledEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for SliderValueChangedEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for RadioValueChangedEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for CheckboxToggledEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for CalendarDateSelectedEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

impl Event for CustomEvent {
    fn base(&self) -> &BaseEvent {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        &mut self.base
    }
}

pub type CalendarDateSelectedHandler = Rc<dyn Fn(&mut CalendarDateSelectedEvent)>;

pub type CheckboxToggledHandler = Rc<dyn Fn(&mut CheckboxToggledEvent)>;
pub type ClickHandler = Rc<dyn Fn(&mut ClickEvent)>;
pub type ContextRequestedHandler = Rc<dyn Fn(&mut ContextRequestedEvent)>;
pub type CustomHandler = Rc<dyn Fn(&mut CustomEvent)>;
pub type DropdownItemSelectedHandler = Rc<dyn Fn(&mut DropdownItemSelectedEvent)>;
pub type FocusHandler = Rc<dyn Fn(&mut FocusEvent)>;
pub type KeyboardInputHandler = Rc<dyn Fn(&mut KeyboardEvent)>;
pub type PointerCaptureHandler = Rc<dyn Fn(&mut PointerCaptureEvent)>;
pub type PointerEnterHandler = Rc<dyn Fn(&mut PointerEnterEvent)>;
pub type PointerEventHandler = Rc<dyn Fn(&mut PointerButtonEvent)>;
pub type PointerLeaveHandler = Rc<dyn Fn(&mut PointerLeaveEvent)>;
pub type PointerMovedHandler = Rc<dyn Fn(&mut PointerMovedEvent)>;
pub type PointerUpdateHandler = PointerMovedHandler;
pub type RadioValueChangedHandler = Rc<dyn Fn(&mut RadioValueChangedEvent)>;
pub type ScrollHandler = Rc<dyn Fn(&mut ScrollEvent)>;
pub type SliderValueChangedHandler = Rc<dyn Fn(&mut SliderValueChangedEvent)>;
pub type TextInputChangedHandler = Rc<dyn Fn(&mut TextInputChangedEvent)>;
pub type TextInputSubmittedHandler = Rc<dyn Fn(&mut TextInputSubmittedEvent)>;
pub type ToggleHandler = Rc<dyn Fn(&mut ToggleEvent)>;
pub type UnfocusHandler = Rc<dyn Fn(&mut UnfocusEvent)>;
pub type UserEventData = dyn Any;

#[derive(Clone)]
pub enum EventCallbackKind {
    CalendarDateSelected(CalendarDateSelectedHandler),
    CheckboxToggled(CheckboxToggledHandler),
    Click(ClickHandler),
    ContextRequested(ContextRequestedHandler),
    Custom(CustomHandler),
    DropdownItemSelected(DropdownItemSelectedHandler),
    Focus(FocusHandler),
    GotPointerCapture(PointerCaptureHandler),
    KeyboardInput(KeyboardInputHandler),
    LostPointerCapture(PointerCaptureHandler),
    PointerButtonDown(PointerEventHandler),
    PointerButtonUp(PointerEventHandler),
    PointerEnter(PointerEnterHandler),
    PointerLeave(PointerLeaveHandler),
    PointerMoved(PointerMovedHandler),
    RadioValueChanged(RadioValueChangedHandler),
    Scroll(ScrollHandler),
    SliderValueChanged(SliderValueChangedHandler),
    TextInputChanged(TextInputChangedHandler),
    TextInputSubmitted(TextInputSubmittedHandler),
    Toggle(ToggleHandler),
    Unfocus(UnfocusHandler),
}

#[derive(Clone, Copy, Default)]
pub struct EventListenerOptions {
    pub capturing: bool,
}

#[derive(Clone)]
pub struct EventCallback {
    pub callback: EventCallbackKind,
    pub capturing: bool,
}

/// The inline event representation used by Craft's dispatcher and queue.
///
/// Most users should use concrete event types through the typed callback APIs.
#[doc(hidden)]
#[derive(Clone)]
pub enum EventKind {
    GotPointerCapture(PointerCaptureEvent),
    LostPointerCapture(PointerCaptureEvent),
    PointerEnter(PointerEnterEvent),
    PointerLeave(PointerLeaveEvent),
    PointerUp(PointerButtonEvent),
    PointerDown(PointerButtonEvent),
    Click(ClickEvent),
    ContextRequested(ContextRequestedEvent),
    Toggle(ToggleEvent),
    Focus(FocusEvent),
    KeyDown(KeyboardEvent),
    KeyUp(KeyboardEvent),
    PointerMoved(PointerMovedEvent),
    PointerScroll(PointerScrollEvent),
    Scroll(ScrollEvent),
    Ime(ImeEvent),
    TextInputChanged(TextInputChangedEvent),
    TextInputSubmitted(TextInputSubmittedEvent),
    LinkClicked(LinkClickedEvent),
    DropdownToggled(DropdownToggledEvent),
    DropdownItemSelected(DropdownItemSelectedEvent),
    SwitchToggled(SwitchToggledEvent),
    SliderValueChanged(SliderValueChangedEvent),
    Custom(CustomEvent),
    RadioValueChanged(RadioValueChangedEvent),
    Unfocus(UnfocusEvent),
    CalendarDateSelected(CalendarDateSelectedEvent),
    CheckboxToggled(CheckboxToggledEvent),
}

impl EventKind {
    pub(crate) fn dispatch_to_target(&mut self, text_context: &mut TextContext) {
        let targets = helpers::freeze_target_list(self.target().inner);
        event_dispatch::dispatch_event(self, &targets, text_context);
    }

    pub(super) fn is_system_pointer_event(&self) -> bool {
        matches!(
            self,
            Self::PointerMoved(_) | Self::PointerUp(_) | Self::PointerDown(_) | Self::PointerScroll(_) | Self::PointerLeave(_)
        )
    }

    pub(super) fn pointer_id(&self) -> Option<PointerId> {
        match self {
            Self::GotPointerCapture(event) | Self::LostPointerCapture(event) => Some(event.pointer_id),
            Self::PointerUp(event) | Self::PointerDown(event) => Some(event.pointer_id),
            Self::PointerMoved(event) => Some(event.pointer_id),
            Self::PointerScroll(event) => Some(event.pointer_id),
            _ => None,
        }
    }

    pub(super) fn is_keyboard_event(&self) -> bool {
        matches!(self, Self::KeyDown(_) | Self::KeyUp(_) | Self::Ime(_))
    }

    pub(crate) fn retarget(&mut self, target: DynElement) {
        self.base_mut().retarget(target);
    }
}

impl Event for EventKind {
    fn base(&self) -> &BaseEvent {
        match self {
            Self::GotPointerCapture(event) => event.base(),
            Self::LostPointerCapture(event) => event.base(),
            Self::PointerEnter(event) => event.base(),
            Self::PointerLeave(event) => event.base(),
            Self::PointerUp(event) => event.base(),
            Self::PointerDown(event) => event.base(),
            Self::Click(event) => event.base(),
            Self::ContextRequested(event) => event.base(),
            Self::Toggle(event) => event.base(),
            Self::Focus(event) => event.base(),
            Self::KeyDown(event) => event.base(),
            Self::KeyUp(event) => event.base(),
            Self::PointerMoved(event) => event.base(),
            Self::PointerScroll(event) => event.base(),
            Self::Scroll(event) => event.base(),
            Self::Ime(event) => event.base(),
            Self::TextInputChanged(event) => event.base(),
            Self::TextInputSubmitted(event) => event.base(),
            Self::LinkClicked(event) => event.base(),
            Self::DropdownToggled(event) => event.base(),
            Self::DropdownItemSelected(event) => event.base(),
            Self::SwitchToggled(event) => event.base(),
            Self::SliderValueChanged(event) => event.base(),
            Self::Custom(event) => event.base(),
            Self::RadioValueChanged(event) => event.base(),
            Self::Unfocus(event) => event.base(),
            Self::CalendarDateSelected(event) => event.base(),
            Self::CheckboxToggled(event) => event.base(),
        }
    }

    fn base_mut(&mut self) -> &mut BaseEvent {
        match self {
            Self::GotPointerCapture(event) => event.base_mut(),
            Self::LostPointerCapture(event) => event.base_mut(),
            Self::PointerEnter(event) => event.base_mut(),
            Self::PointerLeave(event) => event.base_mut(),
            Self::PointerUp(event) => event.base_mut(),
            Self::PointerDown(event) => event.base_mut(),
            Self::Click(event) => event.base_mut(),
            Self::ContextRequested(event) => event.base_mut(),
            Self::Toggle(event) => event.base_mut(),
            Self::Focus(event) => event.base_mut(),
            Self::KeyDown(event) => event.base_mut(),
            Self::KeyUp(event) => event.base_mut(),
            Self::PointerMoved(event) => event.base_mut(),
            Self::PointerScroll(event) => event.base_mut(),
            Self::Scroll(event) => event.base_mut(),
            Self::Ime(event) => event.base_mut(),
            Self::TextInputChanged(event) => event.base_mut(),
            Self::TextInputSubmitted(event) => event.base_mut(),
            Self::LinkClicked(event) => event.base_mut(),
            Self::DropdownToggled(event) => event.base_mut(),
            Self::DropdownItemSelected(event) => event.base_mut(),
            Self::SwitchToggled(event) => event.base_mut(),
            Self::SliderValueChanged(event) => event.base_mut(),
            Self::Custom(event) => event.base_mut(),
            Self::RadioValueChanged(event) => event.base_mut(),
            Self::Unfocus(event) => event.base_mut(),
            Self::CalendarDateSelected(event) => event.base_mut(),
            Self::CheckboxToggled(event) => event.base_mut(),
        }
    }
}