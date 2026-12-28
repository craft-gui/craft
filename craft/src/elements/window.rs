//! Stores one or more elements.

use std::cell::{Cell, Ref, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::thread;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use gummy::AvailableSpace;

use issho::AccessEvent;

use craft_logging::info;

use craft_primitives::NonNegativeF32;
use craft_primitives::geometry::{Point, Rectangle, Size};

use craft_renderer::renderer::{Renderer, Screenshot};
use craft_renderer::{GpuError, RenderList, RendererProxy, RendererType};

use craft_resource_manager::ResourceManager;

#[cfg(not(target_arch = "wasm32"))]
use craft_runtime::runtime::LocalRuntime;
#[cfg(not(target_arch = "wasm32"))]
use craft_runtime::sync::mpsc::{UnboundedSender, error::SendError};
use craft_runtime::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use smallvec::SmallVec;

#[cfg(target_arch = "wasm32")]
use web_time::{Duration, Instant};

use winit::event::MouseScrollDelta;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Theme as WindowTheme, Window as WinitWindow, WindowAttributes};

#[cfg(target_arch = "wasm32")]
use {wasm_bindgen::JsCast, winit::platform::web::WindowAttributesWeb};

use crate::{Color, pct};
use crate::accessibility::CraftAccessTree;
use crate::app::{App, GUMMY_TREE, WINDOW_MANAGER};
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_container_layout, draw_generic_container, push_child_to_element};
use crate::elements::{menu_bar, scrollable, AsElement, DynElement, Element, ElementInternals, WeakDynElement};
use crate::events::pointer_capture::PointerCapture;
use crate::events::{EventDispatcher, EventKind, Ime, KeyboardEvent, PointerKind, PointerScrollEvent};
use crate::layout::GummyTree;
use crate::perf_stats::{FrameStats, LayoutStats, PerfStats, RenderStats};
use crate::render_message::{RenderBuffers, RenderCompletion};
#[cfg(not(target_arch = "wasm32"))]
use crate::render_message::RenderMessage;
use crate::style::{Display, StyleVariant};
use crate::text::text_context::TextContext;
use crate::theme::{ColorRole, global};

mod popup;

pub(super) use popup::PopupAnchor;
use popup::{PopupContent, PopupState};

pub type WindowConstructor = Box<dyn FnMut(&dyn ActiveEventLoop) -> Box<dyn WinitWindow>>;

type AnimationTarget = (Weak<RefCell<WindowInternal>>, Weak<RefCell<dyn ElementInternals>>);

thread_local! {
    static ANIMATIONS: RefCell<(Vec<AnimationTarget>, usize)> = const { RefCell::new((Vec::new(), 0)) };
}

/// A window fills its viewport and lays out its children vertically using
/// [block layout](Display::Block) by default. Use [flex layout](Display::Flex)
/// for flex direction, alignment, and gaps.
#[derive(Clone)]
pub struct Window {
    pub(crate) inner: Rc<RefCell<WindowInternal>>,
}

/// Holds a non-owning reference to a [`Window`] element.
#[derive(Clone, Debug)]
pub struct WeakWindow {
    inner: Weak<RefCell<WindowInternal>>,
}

/// The type of window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowType {
    /// A normal window.
    Normal,
    /// A fixed-size popup that stays open until it or its owner closes.
    Popup,
    /// A content-sized popup that closes when its popup chain loses focus.
    Flyout,
}

impl WeakWindow {
    /// Attempts to upgrade to a [`Window`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<Window> {
        self.inner.upgrade().map(|inner| Window { inner })
    }
}

/// Zoom increment/decrement amount.
const ZOOM_DELTA: f64 = 0.01;

#[cfg(not(target_arch = "wasm32"))]
type AnimationTimer = craft_runtime::sync::oneshot::Sender<()>;

#[cfg(target_arch = "wasm32")]
struct AnimationTimer {
    id: i32,
    _callback: wasm_bindgen::closure::Closure<dyn FnMut()>,
}

#[cfg(target_arch = "wasm32")]
impl Drop for AnimationTimer {
    fn drop(&mut self) {
        if let Some(window) = web_sys::window() {
            window.clear_timeout_with_handle(self.id);
        }
    }
}

#[cfg(feature = "video")]
struct FullscreenContent {
    element: Weak<RefCell<dyn ElementInternals>>,
    previous: Option<winit::monitor::Fullscreen>,
    confirmed: bool,
    on_exit: Box<dyn FnOnce()>,
}

pub struct WindowInternal {
    /// The physical window size from winit.
    pub(crate) window_size: Size<f32>,
    #[cfg(target_arch = "wasm32")]
    renderer: Option<Arc<craft_runtime::sync::Mutex<Box<dyn Renderer + Send>>>>,
    pub(crate) renderer_proxy: RendererProxy,
    /// A pool of `RenderList` that will be used to render frames.
    ///
    /// A layout/render pass while the previous frame is being prepared and presented so we need at least 2 render lists.
    render_buffers: Arc<RenderBuffers>,
    /// The underlying winit window. This will be empty when paused or when headless.
    pub(crate) winit_window: Option<Arc<dyn WinitWindow>>,
    /// True if the window has no underlying winit window.
    pub(crate) headless: bool,
    /// Whether the window has been requested to be redrawn.
    redraw_requested: Cell<bool>,
    /// Whether a redraw event is queued or being handled.
    redraw_scheduled: Cell<bool>,
    pub(crate) access_tree: CraftAccessTree,
    /// Per-device pointer capture status.
    pub(crate) pointer_capture: Rc<RefCell<PointerCapture>>,
    advanced_window_fn: Option<WindowConstructor>,
    /// Present for both fixed-size popups and flyouts.
    popup: Option<PopupState>,
    /// All the child popup windows.
    popups: SmallVec<[WeakWindow; 1]>,
    active_popup: Option<WeakWindow>,
    pub(super) menu_bars: Vec<WeakDynElement>,
    pub(crate) close_requested: bool,
    /// The window title.
    title: Option<String>,
    /// The type of renderer to use.
    ///
    /// The renderer is chosen based on the features enabled at compile time.
    /// See [`RendererType`] for details.
    renderer_type: RendererType,
    /// The window's scale factor from winit.
    scale_factor: f64,
    /// Zoom scale factor.
    zoom_scale_factor: f64,
    /// Performance data used for the f3 overlay.
    perf_stats: PerfStats,
    mouse_positon: Option<Point>,
    element_data: ElementData,
    /// Active keyboard modifiers. This is not scoped to a single device.
    pub(crate) modifiers: ModifiersState,
    pub(crate) ime_composing: Rc<Cell<bool>>,
    /// The last time a frame was drawn.
    last_frame_time: Instant,
    /// Dropping the timer cancels the pending redraw.
    animation_timer: Option<AnimationTimer>,
    /// Sends messages to the renderer thread.
    #[cfg(not(target_arch = "wasm32"))]
    sender: UnboundedSender<RenderMessage>,
    /// An async runtime for the render thread.
    #[cfg(not(target_arch = "wasm32"))]
    render_runtime: Option<craft_runtime::CraftRuntimeHandle>,
    completed_frames: Option<UnboundedReceiver<RenderCompletion>>,
    /// Dispatches events to the window.
    pub(crate) event_dispatcher: EventDispatcher,
    #[cfg(feature = "video")]
    fullscreen_content: Option<FullscreenContent>,
}

impl Clone for WindowInternal {
    fn clone(&self) -> Self {
        todo!()
    }
}

impl Default for Window {
    fn default() -> Self {
        Self::new("Craft")
    }
}

impl Element for Window {}

impl Drop for WindowInternal {
    fn drop(&mut self) {
        self.renderer_proxy.disconnect();
        ElementInternals::drop(self)
    }
}

impl AsElement for Window {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for WindowInternal {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for WindowInternal {
    fn deep_clone(&self) -> DynElement {
        todo!()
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
        #[cfg(feature = "video")]
        if let Some(content) = self.fullscreen_element() {
            content.borrow_mut().draw_transformed(render_list, resource_manager, scale_factor, text_context);
            return;
        }
        draw_generic_container(self, render_list, resource_manager, text_context, scale_factor);
    }

    fn on_event(&mut self, event: &mut EventKind, _text_context: &mut TextContext) {
        scrollable::handle_scroll_logic(self, event);
    }

    fn push(&mut self, child: DynElement) {
        push_child_to_element(self, child.inner.clone());
        menu_bar::update_menu_bars(&mut self.menu_bars, &child, true);
    }

    fn on_child_removed(&mut self, child: &DynElement) {
        menu_bar::update_menu_bars(&mut self.menu_bars, child, false);
    }

    fn pointer_capture(&self) -> Option<Rc<RefCell<PointerCapture>>> {
        Some(self.pointer_capture.clone())
    }

    fn request_window_redraw(&self) {
        self.request_redraw();
    }

    // The window ticks its own animations directly.
    fn schedule_element_animations(&mut self) {}

    fn cancel_element_animations(&mut self) {}
    fn is_window(&self) -> bool {
        true
    }
}

impl Window {
    /// Creates a new [`WeakWindow`] reference to this element.
    pub fn downgrade(&self) -> WeakWindow {
        WeakWindow {
            inner: Rc::downgrade(&self.inner),
        }
    }

    /// Create a window with a custom winit window and renderer.
    pub fn new_advanced<F>(window_fn: F, renderer_type: RendererType) -> Self
    where
        F: FnMut(&dyn ActiveEventLoop) -> Box<dyn WinitWindow> + 'static,
    {
        let inner = WindowInternal::new(Some(window_fn), None, renderer_type);
        Window { inner }
    }

    /// Create a window with a title.
    pub fn new(title: &str) -> Self {
        let inner = WindowInternal::new(
            None::<fn(&dyn ActiveEventLoop) -> Box<dyn WinitWindow>>,
            Some(title),
            RendererType::default(),
        );
        Window { inner }
    }

    pub fn new_with_renderer(title: &str, renderer_type: RendererType) -> Self {
        let inner = WindowInternal::new(
            None::<fn(&dyn ActiveEventLoop) -> Box<dyn WinitWindow>>,
            Some(title),
            renderer_type,
        );

        Window { inner }
    }

    /// Creates a native popup with its own element tree and the owner's renderer type.
    /// Position is relative to the owner's content area. Both position and size use logical pixels.
    /// The popup closes with its owner or when [`Window::close`] is called.
    ///
    /// Native popups are available on Windows, macOS and Wayland. On unsupported
    /// backends the popup is discarded when the event loop tries to open it.
    pub fn new_popup(owner: &Window, position: Point, size: Size<f32>) -> Self {
        popup::open(
            &mut owner.inner.borrow_mut(),
            PopupAnchor::Point(position),
            PopupContent::Popup(size),
        )
    }

    pub(super) fn show_popup<E: Element + 'static>(
        &self,
        anchor: PopupAnchor,
        element: E,
        activate_on_open: bool,
        on_activate: impl Fn(&E) + 'static,
    ) {
        self.dismiss_popup();
        self.inner
            .borrow_mut()
            .show_popup(anchor, element, activate_on_open, on_activate);
    }

    pub(crate) fn popups(&self) -> Ref<'_, [WeakWindow]> {
        Ref::map(self.inner.borrow(), WindowInternal::popups)
    }

    pub fn screenshot(&self) -> Screenshot {
        #[cfg(target_arch = "wasm32")]
        {
            self.inner.borrow_mut().screenshot()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.wait_for_render();
            let (runtime, sender) = {
                let inner = self.inner.borrow();
                (inner.render_runtime.clone(), inner.sender.clone())
            };
            let runtime = runtime.expect("window must be created before taking a screenshot");
            runtime.block_on_local(async move {
                let (reply, result) = craft_runtime::sync::oneshot::channel();
                sender.send(RenderMessage::Screenshot(reply)).expect("render worker stopped");
                result.await.expect("render worker did not return a screenshot")
            })
        }
    }

    /// Requests that the window and its native popups close on the next event loop pass.
    pub fn close(&self) {
        self.inner.borrow_mut().request_close();
    }

    pub(crate) fn should_close(&self) -> bool {
        self.inner.borrow().should_close()
    }

    pub(super) fn dismiss_popup(&self) -> bool {
        let active = self.inner.borrow_mut().active_popup.take();
        popup::dismiss(active.and_then(|popup| popup.upgrade()))
    }

    /// Takes keyboard focus.
    pub(super) fn activate_popup(&self) {
        let Some(activate) = self.inner.borrow_mut().activate_popup() else {
            return;
        };
        if let Some(native) = self.winit_window() {
            native.focus_window();
        }
        activate();
    }

    pub(super) fn parent_flyout(&self) -> Option<Self> {
        self.inner.borrow().popup.as_ref()?.parent_flyout()
    }

    pub(super) fn popup_root(&self) -> Self {
        let mut root = self.clone();
        while let Some(parent) = root.parent_flyout() {
            root = parent;
        }
        root
    }

    pub(super) fn close_popup_chain(&self) {
        self.popup_root().close();
    }

    pub(crate) fn restore_popup_owner_focus(&self) {
        let owner = self.inner.borrow().popup_owner_to_focus();
        if let Some(owner) = owner {
            owner.focus_window();
        }
    }

    pub(crate) fn wait_for_render(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (runtime, buffers, mut frames) = {
                let mut inner = self.inner.borrow_mut();
                let Some(runtime) = inner.render_runtime.clone() else {
                    return;
                };
                (runtime, inner.render_buffers.clone(), inner.completed_frames.take().unwrap())
            };
            let frames = runtime.block_on_local(async {
                while !buffers.is_idle() {
                    let frame = frames.recv().await.expect("render worker stopped before completing the frame");
                    self.inner.borrow_mut().on_render_completed(frame);
                }
                frames
            });
            self.inner.borrow_mut().completed_frames = Some(frames);
        }
    }

    /// Returns the winit window or None if the app is either paused or headless.
    pub fn winit_window(&self) -> Option<Arc<dyn winit::window::Window>> {
        self.inner.borrow().winit_window()
    }

    pub fn window_type(&self) -> WindowType {
        self.inner.borrow().window_type()
    }

    /// Set the windows scale factor and recursively sets all children's scale factor.
    pub fn set_scale_factor(&self, scale_factor: f64) {
        self.inner.borrow_mut().set_scale_factor(scale_factor);
    }

    /// Get the effective scale factor factoring window scale factor and zoom.
    pub fn effective_scale_factor(&self) -> f64 {
        self.inner.borrow().effective_scale_factor()
    }

    /// Get the logical size of the window.
    pub fn window_size(&self) -> Size<f32> {
        self.inner.borrow().window_size()
    }

    /// Get the zoom factor of the window.
    pub fn zoom_scale_factor(&self) -> f64 {
        self.inner.borrow().zoom_scale_factor()
    }

    /// Called when the window should be redrawn.
    pub fn on_redraw_requested(&self, app: &mut App) {
        WindowInternal::on_redraw_requested(&self.inner, app);
    }

    pub(crate) fn poll_completed_frames(&self) {
        self.inner.borrow_mut().poll_completed_frames();
    }

    pub(crate) fn on_about_to_wait(&self) {
        self.poll_completed_frames();
        self.inner.borrow().schedule_redraw();
    }

    /// Request the window to be redrawn.
    pub fn request_redraw(&self) {
        self.inner.borrow().request_redraw();
    }

    /// Return if the window is currently queued for a redraw.
    pub(crate) fn redraw_requested(&self) -> bool {
        self.inner.borrow().redraw_requested()
    }

    /// Set the zoom level. Must be positive.
    pub fn set_zoom(&self, zoom: f64) {
        self.inner.borrow_mut().set_zoom(zoom)
    }

    /// Return the last known position of the mouse.
    pub(crate) fn mouse_position(&self) -> Option<Point> {
        self.inner.borrow().mouse_position()
    }

    pub(crate) fn on_resize(&self, new_size: Size<f32>) {
        self.inner.borrow_mut().on_resize(new_size)
    }

    fn set_mouse_position(&self, point: Option<Point>) {
        self.inner.borrow_mut().set_mouse_position(point)
    }

    /// Creates the underlying winit window and renderer.
    pub(crate) fn create(&self, craft_app: &mut App, event_loop: Option<&dyn ActiveEventLoop>) {
        self.inner.borrow_mut().create(craft_app, event_loop);
        popup::on_created(self);
    }

    /// Called when the window scale factor changes.
    pub(crate) fn on_scale_factor_changed(&self, scale_factor: f64) {
        self.inner.borrow_mut().on_scale_factor_changed(scale_factor);
    }

    /// Called when the window gains/loses focus.
    pub(crate) fn on_focused(&self, focused: bool) {
        if !focused {
            self.inner.borrow_mut().event_dispatcher.on_focus_lost();
        }
        if self.window_type() == WindowType::Flyout
            && let Some(popup) = &mut self.popup_root().inner.borrow_mut().popup
        {
            // Windows sends focus loss before the submenu gains focus on mouse-down.
            // Resolve the whole menu's focus at the end of the event loop pass.
            popup.content.set_focus_lost(!focused);
        }
        self.inner.borrow().on_focused(focused);
    }

    /// Dispatch an event to this window and return whether it was consumed or prevented.
    pub fn dispatch_event(&self, mut event: EventKind, text_context: &mut TextContext) -> bool {
        let mut navigation_target = None;
        match &event {
            EventKind::PointerDown(button) => {
                self.set_mouse_position(Some(button.position));
                if popup::handle_pointer_down(self, button) {
                    return true;
                }
            }
            EventKind::PointerUp(button) => self.set_mouse_position(Some(button.position)),
            EventKind::PointerMoved(moved) => self.set_mouse_position(Some(moved.current.logical_point())),
            EventKind::PointerScroll(scroll) if self.inner.borrow_mut().maybe_zoom(scroll) => return true,
            EventKind::KeyDown(key) | EventKind::KeyUp(key) => {
                let handled_shortcut = {
                    let mut window = self.inner.borrow_mut();
                    #[cfg(feature = "video")]
                    if key.state.is_pressed()
                        && key.key == Key::Named(NamedKey::Escape)
                        && window.fullscreen_content.is_some()
                    {
                        window.exit_fullscreen_content();
                        return true;
                    }
                    window.maybe_toggle_perf_stats(key) || window.maybe_zoom_keyboard(key)
                };
                if handled_shortcut {
                    return true;
                }
                navigation_target = self.inner.borrow().tab_navigation_target(key);
            }
            EventKind::Ime(event) => {
                if let Some(is_composing) = match &event.ime {
                    Ime::Preedit(text, _) => Some(!text.is_empty()),
                    Ime::Enabled | Ime::Commit(_) | Ime::Disabled => Some(false),
                    _ => None,
                } {
                    let mut window = self.inner.borrow_mut();
                    if window.ime_composing.replace(is_composing) != is_composing {
                        window.event_dispatcher.reset_click_sequence();
                    }
                }
            }
            _ => {}
        }

        let mouse_position = self.mouse_position();
        let mut event_dispatcher = std::mem::replace(&mut self.inner.borrow_mut().event_dispatcher, EventDispatcher::new());
        let prevent_defaults = event_dispatcher.dispatch_event(&mut event, mouse_position, self.inner.clone(), text_context);
        self.inner.borrow_mut().event_dispatcher = event_dispatcher;
        if let EventKind::KeyDown(key) = &event && super::menu_bar::handle_shortcut(self, key, text_context) {
            return true;
        }
        if !prevent_defaults && let Some(target) = navigation_target {
            target.borrow_mut().focus();
            #[cfg(feature = "video")]
            let should_scroll = self.inner.borrow().fullscreen_content.is_none();
            #[cfg(not(feature = "video"))]
            let should_scroll = true;
            if should_scroll {
                scrollable::handle_accessibility_scroll_event(&mut *target.borrow_mut(), &AccessEvent::ScrollIntoView);
            }
            self.request_redraw();
        }
        prevent_defaults
    }

    /// Dispatch queued window events.
    pub fn dispatch_queued_events(&self, text_context: &mut TextContext) -> bool {
        let mut event_dispatcher = std::mem::replace(&mut self.inner.borrow_mut().event_dispatcher, EventDispatcher::new());
        let result =event_dispatcher.dispatch_queued_events(self, text_context);
        self.inner.borrow_mut().event_dispatcher = event_dispatcher;
        result
    }
}

impl WindowInternal {

    /// Called when the window should be redrawn.
    fn on_redraw_requested(window: &RefCell<Self>, app: &mut App) {
        global::flush();
        let delta = {
            let mut window = window.borrow_mut();
            window.redraw_scheduled.set(true);
            if !window.can_draw() {
                window.redraw_scheduled.set(false);
                window.request_redraw();
                return;
            }
            window.animation_delta()
        };

        let next_refresh = Self::animation_tick(window, delta);
        let next_frame = next_refresh
            .filter(|delay| !delay.is_zero())
            .and_then(|delay| Instant::now().checked_add(delay));
        app.update_resources();

        let mut window = window.borrow_mut();
        window.render_frame(app);
        if window.winit_window.is_some() {
            window.animation_timer = next_frame.and_then(|deadline| window.wake_at(deadline));
            if next_refresh == Some(Duration::ZERO) {
                window.request_redraw();
            }
        }
        window.redraw_scheduled.set(false);
        window.schedule_redraw();
    }

    fn wake_at(&self, deadline: Instant) -> Option<AnimationTimer> {
        let window = self.element_data.window.clone()?;
        let redraw = move || {
            if let Some(window) = window.upgrade() {
                window.borrow().request_redraw();
            }
        };

        cfg_select! {
            target_arch = "wasm32" => {
                let callback = wasm_bindgen::closure::Closure::new(redraw);
                let delay = deadline.saturating_duration_since(Instant::now());
                let milliseconds = delay.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
                let id = web_sys::window()?
                    .set_timeout_with_callback_and_timeout_and_arguments_0(callback.as_ref().unchecked_ref(), milliseconds)
                    .ok()?;
                Some(AnimationTimer { id, _callback: callback })
            }
            _ => {
                let (cancel, cancelled) = craft_runtime::sync::oneshot::channel();
                craft_runtime::CraftRuntime::spawn_local(async move {
                    // Only the timeout redraws. Dropping the sender completes the receiver first.
                    if craft_runtime::time::timeout_at(deadline.into(), cancelled).await.is_err() {
                        redraw();
                    }
                });
                Some(cancel)
            }
        }
    }

    /// Advance this window's animations and find the earliest requested refresh.
    fn animation_tick(window: &RefCell<Self>, delta: Duration) -> Option<Duration> {
        let mut next_refresh = None;
        {
            let mut window = window.borrow_mut();
            let sample_root = !window.element_data.animations.is_empty() && should_sample_animations(&*window);
            tick_element_animations(&mut *window, delta, sample_root, &mut next_refresh);
        }

        let window = std::ptr::from_ref(window);
        let count = ANIMATIONS.with_borrow_mut(|(elements, ticks)| {
            *ticks += 1;
            elements.len()
        });
        for index in 0..count {
            let animating = ANIMATIONS.with_borrow(|(elements, _)| {
                let (owner, element) = &elements[index];
                if owner.as_ptr() == window { element.upgrade() } else { None }
            });
            let Some(animating) = animating else {
                continue;
            };

            let mut animating = animating.borrow_mut();
            let belongs_to_window = animating
                .element_data()
                .window
                .as_ref()
                .is_some_and(|owner| owner.as_ptr() == window);
            if belongs_to_window {
                let sample = should_sample_animations(&*animating);
                tick_element_animations(&mut *animating, delta, sample, &mut next_refresh);
            }
        }

        ANIMATIONS.with_borrow_mut(|(elements, ticks)| {
            if elements[count..].iter().any(|(owner, element)| {
                owner.as_ptr() == window && element.strong_count() > 0
            }) {
                next_refresh = Some(Duration::ZERO);
            }
            *ticks -= 1;
            if *ticks == 0 {
                elements.retain(|(owner, element)| owner.strong_count() > 0 && element.strong_count() > 0);
            }
        });
        next_refresh
    }

    /// Creates a window.
    pub fn new<F>(f: Option<F>, title: Option<&str>, renderer_type: RendererType) -> Rc<RefCell<Self>>
    where
        F: FnMut(&dyn ActiveEventLoop) -> Box<dyn WinitWindow> + 'static,
    {
        #[cfg(not(target_arch = "wasm32"))]
        let (sender, receiver) = unbounded_channel::<RenderMessage>();
        let (completed_sender, completed_frames) = unbounded_channel();

        let access_tree = crate::accessibility::access_tree();
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<Self>>| {
            RefCell::new(Self {
                event_dispatcher: EventDispatcher::new(),
                #[cfg(feature = "video")]
                fullscreen_content: None,
                element_data: ElementData::new(me.clone(), true),
                window_size: Default::default(),
                scale_factor: 1.0,
                zoom_scale_factor: 1.0,
                perf_stats: PerfStats::new(),
                mouse_positon: None,
                #[cfg(target_arch = "wasm32")]
                renderer: None,
                renderer_proxy: RendererProxy::default(),
                winit_window: None,
                headless: false,
                redraw_requested: Cell::new(false),
                redraw_scheduled: Cell::new(false),
                render_buffers: Arc::new(RenderBuffers::new()),
                access_tree: access_tree.clone(),
                advanced_window_fn: f.map(|f| Box::new(f) as WindowConstructor),
                popup: None,
                popups: SmallVec::new(),
                active_popup: None,
                menu_bars: Vec::new(),
                close_requested: false,
                title: title.map(|title| title.to_string()),
                renderer_type,
                pointer_capture: Default::default(),
                modifiers: Default::default(),
                ime_composing: Rc::default(),
                last_frame_time: Instant::now(),
                animation_timer: None,
                #[cfg(not(target_arch = "wasm32"))]
                sender,
                #[cfg(not(target_arch = "wasm32"))]
                render_runtime: None,
                completed_frames: Some(completed_frames),
            })
        });

        {
            let mut inner_mut = inner.borrow_mut();
            inner_mut.element_data.style.background_role = Some(ColorRole::Surface);
            inner_mut.element_data.create_layout_node(None);
            inner_mut.set_display(Display::Block);
            inner_mut.set_width(pct(100));
            inner_mut.set_height(pct(100));
            inner_mut.element_data.window = Some(Rc::downgrade(&inner));
            inner_mut.element_data.set_accessibility_role(issho::Role::Window);
            if let Some(title) = inner_mut.title.clone() {
                inner_mut.element_data.set_accessibility_label(title);
            }
        }

        WINDOW_MANAGER.with_borrow_mut(|window_manager| {
            window_manager.add_window(Window {
                inner: inner.clone(),
            });
        });

        #[cfg(not(target_arch = "wasm32"))]
        inner.borrow_mut().start_render_thread(receiver, completed_sender);
        #[cfg(target_arch = "wasm32")]
        let _ = completed_sender;

        inner
    }

    /// Request the window to be redrawn.
    pub fn request_redraw(&self) {
        if self.close_requested {
            return;
        }
        self.redraw_requested.set(true);
        self.schedule_redraw();
    }

    fn schedule_redraw(&self) {
        if self.redraw_requested.get()
            && !self.redraw_scheduled.get()
            && let Some(winit_window) = &self.winit_window
            && self.can_draw()
        {
            self.redraw_scheduled.set(true);
            winit_window.request_redraw();
        }
    }

    /// Returns true if the renderer is available and we have a free render list.
    fn can_draw(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        if self.renderer.is_none() {
            return false;
        }
        self.render_buffers.has_available()
            && self.winit_window.as_ref().and_then(|window| window.is_minimized()) != Some(true)
    }

    /// Return if the window is currently queued for a redraw.
    pub(crate) fn redraw_requested(&self) -> bool {
        self.redraw_requested.get()
    }

    /// Called when the window gains/loses focus.
    pub(crate) fn on_focused(&self, focused: bool) {
        let root = self
            .element_data
            .access_root
            .expect("window accessibility root is not attached");
        if focused {
            let focus = crate::app::FOCUS.with(|focus| {
                focus.borrow().as_ref().and_then(Weak::upgrade).and_then(|element| {
                    let element = element.borrow();
                    let data = element.element_data();
                    let belongs_to_window =
                        data.access_tree.ptr_eq(&self.access_tree) && data.access_root == Some(root);
                    belongs_to_window.then_some(data.access_key).flatten()
                })
            });
            self.access_tree.set_focus(root, Some(focus.unwrap_or(root)));
        } else {
            self.ime_composing.set(false);
            self.access_tree.set_focus(root, None);
        }
    }

    /// Returns the winit window or None if the app is either paused or headless.
    pub fn winit_window(&self) -> Option<Arc<dyn winit::window::Window>> {
        self.winit_window.clone()
    }

    /// Get the effective scale factor factoring window scale factor and zoom.
    pub fn effective_scale_factor(&self) -> f64 {
        self.scale_factor * self.zoom_scale_factor
    }

    /// Get the logical size of the window.
    pub fn window_size(&self) -> Size<f32> {
        Size::new(
            self.window_size.width / self.effective_scale_factor() as f32,
            self.window_size.height / self.effective_scale_factor() as f32,
        )
    }

    /// Zoom in.
    pub(crate) fn zoom_in(&mut self) {
        self.set_zoom(self.zoom_scale_factor + ZOOM_DELTA);
    }

    /// Set the zoom level. Must be positive.
    pub(crate) fn set_zoom(&mut self, zoom: f64) {
        if zoom <= 0.0 {
            panic!("Zoom must be positive.");
        }
        if self.zoom_scale_factor == zoom {
            return;
        }
        self.zoom_scale_factor = zoom;
        let scale_factor = self.effective_scale_factor();
        self.set_scale_factor(scale_factor);
    }

    /// Zoom out. This will max out at a zoom factor of 1.
    pub(crate) fn zoom_out(&mut self) {
        let zoom_scale_factor = (self.zoom_scale_factor - ZOOM_DELTA).max(1.0);
        self.set_zoom(zoom_scale_factor);
    }

    fn maybe_zoom(&mut self, pointer_scroll_update: &PointerScrollEvent) -> bool {
        if self.modifiers.control_key() && pointer_scroll_update.pointer_id.pointer_kind == PointerKind::Mouse {
            let y: f32 = match pointer_scroll_update.delta {
                MouseScrollDelta::LineDelta(_, y) => y,
                MouseScrollDelta::PixelDelta(physical) => physical.y as f32,
                _ => 0.0,
            };
            if y < 0.0 {
                self.zoom_out();
            } else {
                self.zoom_in();
            }
            true
        } else {
            false
        }
    }

    /// Zooms in/out on ctl + =/-.
    fn maybe_zoom_keyboard(&mut self, keyboard_input: &KeyboardEvent) -> bool {
        if keyboard_input.modifiers.control_key() {
            if keyboard_input.key == "=" {
                self.zoom_in();
                return true;
            } else if keyboard_input.key == "-" {
                self.zoom_out();
                return true;
            }
        }
        false
    }

    fn tab_navigation_target(
        &self,
        keyboard_input: &KeyboardEvent,
    ) -> Option<Rc<RefCell<dyn ElementInternals>>> {
        if !keyboard_input.state.is_pressed()
            || keyboard_input.key != Key::Named(NamedKey::Tab)
            || keyboard_input.modifiers.control_key()
            || keyboard_input.modifiers.alt_key()
            || keyboard_input.modifiers.meta_key()
        {
            return None;
        }

        let mut navigation_elements = Vec::new();
        #[cfg(feature = "video")]
        let fullscreen_root = self.fullscreen_element().map(DynElement::new);
        #[cfg(feature = "video")]
        let roots = fullscreen_root.as_ref().map_or(self.element_data.children.as_slice(), std::slice::from_ref);
        #[cfg(not(feature = "video"))]
        let roots = &self.element_data.children;
        collect_tab_navigation_elements(roots, &mut navigation_elements);
        if navigation_elements.is_empty() {
            return None;
        }

        let current_focus = crate::app::FOCUS.with(|focus| focus.borrow().as_ref().and_then(Weak::upgrade));
        let current_index = current_focus.as_ref().and_then(|current| {
            navigation_elements
                .iter()
                .position(|(element, _)| Rc::ptr_eq(element, current))
        });
        let len = navigation_elements.len();
        let next_index = if let Some(current_index) = current_index {
            (1..=len)
                .map(|offset| {
                    if keyboard_input.modifiers.shift_key() {
                        (current_index + len - offset) % len
                    } else {
                        (current_index + offset) % len
                    }
                })
                .find(|index| navigation_elements[*index].1)
        } else if keyboard_input.modifiers.shift_key() {
            navigation_elements.iter().rposition(|(_, focusable)| *focusable)
        } else {
            navigation_elements.iter().position(|(_, focusable)| *focusable)
        };
        next_index.map(|index| navigation_elements[index].0.clone())
    }


    /// Enables/disables the performance overlay on F3.
    fn maybe_toggle_perf_stats(&mut self, keyboard_input: &KeyboardEvent) -> bool {
        if keyboard_input.repeat || !keyboard_input.state.is_pressed() {
            return false;
        }

        if keyboard_input.key != Key::Named(NamedKey::F3) {
            return false;
        }

        self.perf_stats.toggle();
        let enabled = !self.perf_stats.is_enabled();
        #[cfg(target_arch = "wasm32")]
        if let Some(renderer) = &mut self.renderer {
            renderer.try_lock().unwrap().set_vsync(enabled);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.sender.send(RenderMessage::SetVsync(enabled)).ok();
        self.request_redraw();
        true
    }

    pub(crate) fn update_modifiers(&mut self, modifiers: ModifiersState) {
        self.modifiers = modifiers;
    }

    /// Get the zoom factor of the window.
    pub(crate) fn zoom_scale_factor(&self) -> f64 {
        self.zoom_scale_factor
    }

    /// Return the last known logical position of the mouse.
    pub(crate) fn mouse_position(&self) -> Option<Point> {
        self.mouse_positon
    }

    pub(crate) fn on_resize(&mut self, new_size: Size<f32>) {
        if self.window_size.width == new_size.width && self.window_size.height == new_size.height {
            return;
        }
        GUMMY_TREE.with_borrow_mut(|gummy_tree| {
            gummy_tree.mark_dirty(self.element_data.layout.gummy_node_id.unwrap());
        });

        self.window_size = new_size;
        self.resize_renderer_surface();
        self.request_redraw();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn install_renderer(&mut self, renderer: Box<dyn Renderer + Send>) {
        self.renderer_proxy.disconnect();
        let limit = renderer.max_texture_dimension_2d();
        self.sender
            .send(RenderMessage::SetRenderer(renderer))
            .expect("render worker stopped");
        let sender = self.sender.downgrade();
        self.renderer_proxy = RendererProxy::new(limit, move |command| {
            sender
                .upgrade()
                .ok_or(GpuError::RendererUnavailable)?
                .send(RenderMessage::Gpu(command))
                .map_err(|_| GpuError::RendererUnavailable)
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn install_renderer(&mut self, mut renderer: Box<dyn Renderer + Send>) {
        self.renderer_proxy.disconnect();
        let limit = renderer.max_texture_dimension_2d();
        renderer.surface_set_clear_color(Color::WHITE);
        // Web rendering is synchronous. We need to keep the uploads on the same thread.
        let renderer = Arc::new(craft_runtime::sync::Mutex::new(renderer));
        let weak = Arc::downgrade(&renderer);
        self.renderer_proxy = RendererProxy::new(limit, move |command| {
            let renderer = weak.upgrade().ok_or(GpuError::RendererUnavailable)?;
            renderer.try_lock().map_err(|_| GpuError::RendererUnavailable)?.gpu_command(command);
            Ok(())
        });
        self.renderer = Some(renderer);
    }

    #[cfg(target_arch = "wasm32")]
    fn on_renderer_created(&mut self, renderer: Box<dyn Renderer + Send>, new_size: Size<f32>) {
        self.install_renderer(renderer);
        if self.window_size.width != new_size.width || self.window_size.height != new_size.height {
            GUMMY_TREE.with_borrow_mut(|gummy_tree| {
                gummy_tree.mark_dirty(self.element_data.layout.gummy_node_id.unwrap());
            });
            self.window_size = new_size;
        }
        self.resize_renderer_surface();
        self.request_redraw();
    }

    fn resize_renderer_surface(&mut self) {
        #[cfg(target_arch = "wasm32")]
        if let Some(renderer) = &mut self.renderer {
            renderer
                .try_lock()
                .unwrap()
                .resize_surface(self.window_size.width.max(1.0), self.window_size.height.max(1.0));
        }
    }

    pub(crate) fn set_mouse_position(&mut self, point: Option<Point>) {
        self.mouse_positon = point;
    }

    fn poll_completed_frames(&mut self) {
        while let Some(frame) = self.completed_frames.as_mut().and_then(|frames| frames.try_recv().ok()) {
            self.on_render_completed(frame);
        }
    }

    fn on_render_completed(&mut self, completion: RenderCompletion) {
        match completion {
            #[cfg(not(target_arch = "wasm32"))]
            RenderCompletion::Frame(frame) => self.perf_stats.update_stats(frame.total, frame.layout, frame.render),
            #[cfg(not(target_arch = "wasm32"))]
            RenderCompletion::Present { present, finished } => {
                present();
                finished.send(()).ok();
            }
        }
    }

    fn render_frame(&mut self, app: &App) {
        self.poll_completed_frames();
        #[cfg(target_arch = "wasm32")]
        if self.renderer.is_none() {
            self.redraw_requested.set(true);
            return;
        }

        let Some(buffer) = self.render_buffers.acquire(&self.renderer_proxy) else {
            self.redraw_requested.set(true);
            return;
        };
        self.redraw_requested.set(false);
        let frame_start = Instant::now();
        let mut context = app.text_context.borrow_mut();
        let text_context = context.as_mut().unwrap();
        let layout_stats = self.layout_window(text_context, app.resource_manager.clone());
        self.draw_window(text_context, app.resource_manager.clone(), frame_start, layout_stats, buffer);
    }

    /// Called when the window scale factor changes.
    fn on_scale_factor_changed(&mut self, scale_factor: f64) {
        if self.scale_factor == scale_factor {
            return;
        }
        self.scale_factor = scale_factor;
        self.set_scale_factor(self.effective_scale_factor());
    }

    /// Creates the underlying winit window and renderer.
    fn create(&mut self, craft_app: &mut App, event_loop: Option<&dyn ActiveEventLoop>) {
        popup::prepare(self, craft_app);
        if self.close_requested {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.render_runtime = Some(craft_app.runtime.handle());
        }
        let window = self.element_data.window.clone().unwrap();
        let window_ptr = window.as_ptr();
        if let Some(event_loop) = event_loop {
            self.headless = false;

            let winit_window: Arc<dyn WinitWindow> = Arc::from(if let Some(window_fn) = &mut self.advanced_window_fn {
                (*window_fn)(event_loop)
            } else {
                let window_attributes = WindowAttributes::default()
                    .with_title(self.title.as_ref().unwrap())
                    .with_visible(false);

                if let Some(popup) = &self.popup {
                    let Some(window) = popup.create(event_loop, window_attributes, self.window_size) else {
                        self.close_requested = true;
                        return;
                    };
                    let size = window.surface_size();
                    self.window_size = Size::new(size.width as f32, size.height as f32);
                    window
                } else {
                    #[cfg(target_arch = "wasm32")]
                    let window_attributes = {
                        let canvas = web_sys::window()
                            .unwrap()
                            .document()
                            .unwrap()
                            .get_element_by_id("canvas")
                            .unwrap()
                            .dyn_into::<web_sys::HtmlCanvasElement>()
                            .unwrap();

                        window_attributes
                            .with_platform_attributes(Box::new(WindowAttributesWeb::default().with_canvas(Some(canvas))))
                    };

                    event_loop
                        .create_window(window_attributes)
                        .expect("Failed to create window")
                }
            });
            self.redraw_scheduled.set(false);
            self.winit_window = Some(winit_window.clone());
            global::system_changed(winit_window.theme().unwrap_or(WindowTheme::Light));
            self.on_scale_factor_changed(winit_window.scale_factor());

            let renderer_type = self.renderer_type;
            cfg_select! {
                not(target_arch = "wasm32") => {
                    self.sender
                        .send(RenderMessage::SetEventLoopProxy(event_loop.create_proxy()))
                        .expect("Failed to send event loop proxy to renderer thread.");
                    let renderer = craft_app
                        .runtime
                        .borrow_tokio_runtime()
                        .block_on(renderer_type.create(winit_window.clone()));
                    self.install_renderer(renderer);
                }
                _ => {
                    let window_copy_2 = winit_window.clone();
                    craft_app.runtime.runtime_spawn(async move {
                        let renderer = renderer_type.create(window_copy_2.clone()).await;
                        if let Some(window) = window.upgrade() {
                            let size = Size::new(
                                window_copy_2.surface_size().width as f32,
                                window_copy_2.surface_size().height as f32,
                            );
                            let mut window = window.borrow_mut();
                            if window
                                .winit_window
                                .as_ref()
                                .is_some_and(|current| Arc::ptr_eq(current, &window_copy_2))
                            {
                                window.on_renderer_created(renderer, size);
                            }
                        }
                        info!("Created renderer")
                    });
                }
            }

            {
                if self.can_draw() {
                    self.render_frame(craft_app);
                } else {
                    self.redraw_requested.set(true);
                }
                let root = self
                    .element_data
                    .access_root
                    .expect("window accessibility root is not attached");
                self.access_tree.set_root_window(root, winit_window.clone());
                self.access_tree.set_focus(root, Some(root));
                self.access_tree.register_window(winit_window.clone());
            }

            winit_window.set_visible(true);
            // Windows UI Automation already announces MenuOpened for the native
            // popup. Raising it here too announces the same menu twice.
            #[cfg(not(target_os = "windows"))]
            if let Some(content) = self.flyout_content() {
                crate::accessibility::popup_visibility_changed(content, true);
            }
        } else if !self.headless {
            self.headless = true;
            let renderer =
                self.renderer_type
                    .create_headless(self.window_size.width, self.window_size.height);
            self.install_renderer(renderer);
            self.resize_renderer_surface();
            self.render_frame(craft_app);
        }

        self.last_frame_time = Instant::now();
        let has_animations = !self.element_data.animations.is_empty()
            || ANIMATIONS.with_borrow(|(elements, _)| {
                elements.iter().any(|(owner, element)| owner.as_ptr() == window_ptr && element.strong_count() > 0)
            });
        if has_animations {
            self.request_redraw();
        }
    }

    #[cfg(feature = "video")]
    pub(super) fn toggle_fullscreen_content(
        &mut self,
        element: Rc<RefCell<dyn ElementInternals>>,
        on_exit: impl FnOnce() + 'static,
    ) -> bool {
        if let Some(content) = self.take_fullscreen_content() {
            if !content.element.ptr_eq(&Rc::downgrade(&element)) {
                (content.on_exit)();
            }
            return false;
        }
        let previous = self.winit_window.as_ref().and_then(|window| window.fullscreen());
        if let Some(window) = &self.winit_window
            && previous.is_none()
        {
            window.set_fullscreen(Some(winit::monitor::Fullscreen::Borderless(None)));
        }
        self.fullscreen_content = Some(FullscreenContent {
            element: Rc::downgrade(&element),
            confirmed: previous.is_some(),
            previous,
            on_exit: Box::new(on_exit),
        });
        self.request_redraw();
        true
    }

    #[cfg(feature = "video")]
    fn exit_fullscreen_content(&mut self) {
        if let Some(content) = self.take_fullscreen_content() {
            (content.on_exit)();
        }
    }

    #[cfg(feature = "video")]
    fn take_fullscreen_content(&mut self) -> Option<FullscreenContent> {
        let content = self.fullscreen_content.take()?;
        if let Some(window) = &self.winit_window {
            window.set_fullscreen(content.previous.clone());
        }
        self.request_redraw();
        Some(content)
    }

    #[cfg(feature = "video")]
    fn fullscreen_element(&self) -> Option<Rc<RefCell<dyn ElementInternals>>> {
        let element = self.fullscreen_content.as_ref()?.element.upgrade()?;
        let valid = {
            let content = element.borrow();
            content.is_visible()
                && content
                    .element_data()
                    .window
                    .as_ref()
                    .zip(self.element_data.window.as_ref())
                    .is_some_and(|(owner, window)| Weak::ptr_eq(owner, window))
        };
        valid.then_some(element)
    }

    #[cfg(feature = "video")]
    fn fullscreen_layout_element(&mut self) -> Option<Rc<RefCell<dyn ElementInternals>>> {
        let element = self.fullscreen_element();
        if self.fullscreen_content.is_some() && element.is_none() {
            self.exit_fullscreen_content();
        }
        let content = self.fullscreen_content.as_mut()?;
        if let Some(window) = &self.winit_window {
            if window.fullscreen().is_some() {
                content.confirmed = true;
            } else if content.confirmed {
                // The OS or browser has already exited fullscreen.
                let content = self.fullscreen_content.take().unwrap();
                (content.on_exit)();
                return None;
            }
        }
        element
    }

    fn layout_window(&mut self, text_context: &mut TextContext, resource_manager: Arc<ResourceManager>) -> LayoutStats {
        let total_start = Instant::now();
        let mut compute = Duration::from_secs(0);
        let mut apply = Duration::from_secs(0);

        let root_node = self
            .element_data
            .layout
            .gummy_node_id
            .expect("A root element must have a layout node.");

        let window_size = self.window_size();
        let available_space: gummy::Size<AvailableSpace> = gummy::Size {
            width: AvailableSpace::Definite(window_size.width),
            height: AvailableSpace::Definite(window_size.height),
        };

        #[cfg(feature = "video")]
        if let Some(content) = self.fullscreen_layout_element() {
            let compute_start = Instant::now();
            GUMMY_TREE.with_borrow_mut(|tree| {
                let (node, original) = {
                    let element = content.borrow();
                    (element.element_data().layout.gummy_node_id(), element.style().to_gummy_style())
                };
                let mut style = original.clone();
                let dimensions = gummy::Size {
                    width: gummy::Dimension::length(window_size.width),
                    height: gummy::Dimension::length(window_size.height),
                };
                style.position = gummy::Position::Relative;
                style.margin = gummy::Rect::zero();
                style.inset = gummy::Rect::auto();
                style.size = dimensions;
                style.min_size = dimensions;
                style.max_size = dimensions;
                tree.set_style(node, style);
                tree.compute_layout(node, available_space, text_context, resource_manager);
                compute = compute_start.elapsed();

                let apply_start = Instant::now();
                let scale_factor = self.effective_scale_factor();
                for (_, owner, mut order) in tree.take_layout_owners(node, true) {
                    owner.borrow_mut().apply_layout(tree, &mut order, text_context, scale_factor);
                }
                tree.apply_layout(node);
                // Keep the normal tree dirty so it is laid out again when fullscreen ends.
                tree.set_style(node, original);
                apply = apply_start.elapsed();
            });
            return LayoutStats::new(total_start.elapsed(), compute, apply);
        }

        GUMMY_TREE.with_borrow_mut(|gummy_tree| {
            let root_dirty = gummy_tree.is_layout_dirty(root_node);

            if root_dirty {
                let compute_start = Instant::now();
                gummy_tree.compute_layout(root_node, available_space, text_context, resource_manager.clone());
                compute = compute_start.elapsed();
            }

            if root_dirty || gummy_tree.is_apply_layout_dirty(&root_node) {
                let apply_start = Instant::now();
                let sf = self.effective_scale_factor();
                let owners = gummy_tree.take_layout_owners(root_node, root_dirty);
                for (owner_id, owner, layout_order) in owners {
                    let mut layout_order = layout_order;
                    if owner_id == self.element_data.internal_id {
                        self.apply_layout(gummy_tree, &mut layout_order, text_context, sf);
                    } else {
                        owner
                            .borrow_mut()
                            .apply_layout(gummy_tree, &mut layout_order, text_context, sf);
                    }
                }
                gummy_tree.apply_layout(root_node);
                apply = apply_start.elapsed();
            }
            //}
        });

        LayoutStats::new(total_start.elapsed(), compute, apply)
    }

    fn draw_window(
        &mut self,
        text_context: &mut TextContext,
        resource_manager: Arc<ResourceManager>,
        frame_start: Instant,
        layout_stats: LayoutStats,
        (buffer_index, mut render_list): (usize, RenderList),
    ) {
        let total_start = Instant::now();

        render_list.set_cull(Some(Rectangle::new(
            0.0,
            0.0,
            NonNegativeF32::new(self.window_size.width).expect("window width must be non-negative"),
            NonNegativeF32::new(self.window_size.height).expect("window height must be non-negative"),
        )));
        let scale_factor = self.effective_scale_factor();

        self.draw_transformed(&mut render_list, resource_manager, scale_factor, text_context);
        let build_list = total_start.elapsed();
        let debug_overlay_start = Instant::now();
        self.perf_stats.draw(&mut render_list, text_context, scale_factor);
        let debug_overlay = debug_overlay_start.elapsed();

        self.event_dispatcher.take_renderer_hit_test_targets(&mut render_list.targets);
        let redraw_requested = render_list.redraw_requested();
        let frame = FrameStats {
            start: frame_start,
            total: Duration::ZERO,
            layout: layout_stats,
            render: RenderStats::new(
                total_start.elapsed(),
                build_list,
                debug_overlay,
                Duration::ZERO,
                Duration::ZERO,
            ),
        };
        #[cfg(target_arch = "wasm32")]
        {
            let mut frame = frame;
            let mut renderer = self
                .renderer
                .as_ref()
                .expect("renderer is not initialized")
                .try_lock()
                .unwrap();
            let window = surface_rect(renderer.as_ref());
            let start = Instant::now();
            renderer.prepare(&render_list, window);
            let prepare = start.elapsed();
            let start = Instant::now();
            renderer.submit();
            drop(renderer);
            self.renderer_proxy.frame_submitted();
            frame.finish_render(prepare, start.elapsed());
            self.perf_stats.update_stats(frame.total, frame.layout, frame.render);
            self.render_buffers.recycle(buffer_index, render_list);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let size = self.window_size;
            let frame = crate::render_message::FrameRequest {
                stats: frame,
                synchronize_with_window: crate::platform::synchronize_presentation(self.winit_window.as_deref()),
            };
            if let Err(SendError(RenderMessage::DoRender(index, list, ..))) =
                self.sender.send(RenderMessage::DoRender(buffer_index, render_list, frame, size))
            {
                self.render_buffers.recycle(index, list);
            } else {
                self.renderer_proxy.frame_submitted();
            }
        }

        if redraw_requested || self.perf_stats.is_enabled() {
            self.request_redraw();
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn screenshot(&mut self) -> Screenshot {
        self.renderer
            .as_ref()
            .expect("window must be created before taking a screenshot")
            .try_lock()
            .unwrap()
            .screenshot()
    }

    pub fn animation_delta(&mut self) -> Duration {
        let now = Instant::now();
        let delta = now - self.last_frame_time;
        self.last_frame_time = now;
        delta
    }

    fn show_popup<E: Element + 'static>(
        &mut self,
        anchor: PopupAnchor,
        element: E,
        activate_on_open: bool,
        on_activate: impl Fn(&E) + 'static,
    ) {
        if element.get_parent().is_ok() {
            return;
        }
        let child = element.as_dyn_element();
        let content = PopupContent::Flyout {
            activate_on_open,
            focus_lost: false,
            on_activate: Rc::new(move || on_activate(&element)),
        };
        let popup = popup::open(self, anchor, content);
        popup.inner.borrow_mut().push(child);
        self.active_popup = Some(popup.downgrade());
    }

    fn activate_popup(&mut self) -> Option<Rc<dyn Fn()>> {
        let created = self.winit_window.is_some() || self.headless;
        self.popup.as_mut()?.content.activate(created)
    }

    // Moving native focus can synchronously re-enter winit. Wait until the
    // accessibility action and its queued click have finished dispatching.
    fn popup_owner_to_focus(&self) -> Option<Arc<dyn WinitWindow>> {
        let popup = self.popup.as_ref()?;
        if self.window_type() != WindowType::Flyout || popup.content.focus_lost() || !self.has_popup_focus() {
            return None;
        }
        popup.owner.upgrade()?.winit_window()
    }

    fn has_popup_focus(&self) -> bool {
        self.winit_window.as_ref().is_some_and(|window| window.has_focus())
            || self
                .active_popup
                .as_ref()
                .and_then(WeakWindow::upgrade)
                .is_some_and(|popup| popup.inner.borrow().has_popup_focus())
    }

    fn popups(&self) -> &[WeakWindow] {
        &self.popups
    }

    fn flyout_content(&self) -> Option<&DynElement> {
        if self.window_type() != WindowType::Flyout {
            return None;
        }
        self.element_data.children.first()
    }

    fn window_type(&self) -> WindowType {
        match self.popup.as_ref().map(|popup| &popup.content) {
            None => WindowType::Normal,
            Some(PopupContent::Popup(_)) => WindowType::Popup,
            Some(PopupContent::Flyout { .. }) => WindowType::Flyout,
        }
    }

    pub(super) fn popup_trigger(&self) -> Option<DynElement> {
        let key = self.popup.as_ref()?.anchor.trigger()?;
        self.access_tree
            .get_node(key)?
            .context()?
            .upgrade()
            .map(DynElement::new)
    }

    pub(super) fn active_popup_trigger(&self) -> Option<DynElement> {
        let popup = self.active_popup.as_ref()?.upgrade()?;
        popup.inner.borrow().popup_trigger()
    }

    fn request_close(&mut self) {
        self.close_requested = true;
        if let Some(window) = &self.winit_window {
            window.request_redraw();
        }
    }

    fn should_close(&self) -> bool {
        self.close_requested || self.popup.as_ref().is_some_and(|popup| popup.content.focus_lost())
    }

    pub fn close_internal(&mut self) {
        self.close_requested = true;
        popup::close(self);
        self.redraw_requested.set(false);
        self.animation_timer = None;
        if self.winit_window.is_some()
            && let Some(root) = self.element_data.access_root
        {
            // Release the accessibility tree's native window even if a Window clone survives.
            self.access_tree.detach_node(root);
        }
        self.renderer_proxy.disconnect();
        // Unblock a render worker waiting for presentation after we stop polling this window.
        self.completed_frames = None;
        cfg_select! {
            not(target_arch = "wasm32") => {
                self.render_runtime = None;
                self.sender.send(RenderMessage::Close).ok();
            }
            _ => self.renderer = None,
        }
        self.winit_window = None;
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_render_thread(
        &self,
        mut receiver: UnboundedReceiver<RenderMessage>,
        completed_sender: UnboundedSender<RenderCompletion>,
    ) {
        let buffers = Arc::clone(&self.render_buffers);
        thread::spawn(|| {
            let rt = LocalRuntime::new().unwrap();
            rt.block_on(async move {
                let mut event_loop_proxy: Option<winit::event_loop::EventLoopProxy> = None;
                let mut renderer: Option<Box<dyn Renderer>> = None;
                while let Some(message) = receiver.recv().await {
                    match message {
                        RenderMessage::SetEventLoopProxy(proxy) => {
                            event_loop_proxy = Some(proxy);
                        }
                        RenderMessage::SetRenderer(mut new_renderer) => {
                            new_renderer.surface_set_clear_color(Color::WHITE);
                            renderer = Some(new_renderer);
                        }
                        RenderMessage::Gpu(command) => {
                            if let Some(renderer) = &mut renderer {
                                renderer.gpu_command(command);
                            }
                        }
                        RenderMessage::SetVsync(enabled) => {
                            if let Some(renderer) = &mut renderer {
                                renderer.set_vsync(enabled);
                            }
                        }
                        RenderMessage::Screenshot(reply) => {
                            reply.send(renderer.as_ref().expect("renderer is not initialized").screenshot()).ok();
                        }
                        RenderMessage::DoRender(buffer_index, render_list, request, size) => {
                            let mut frame = request.stats;
                            if let Some(renderer) = &mut renderer {
                                let width = size.width.max(1.0);
                                let height = size.height.max(1.0);
                                if renderer.surface_width() != width || renderer.surface_height() != height {
                                    renderer.resize_surface(width, height);
                                }
                                let window = surface_rect(renderer.as_ref());
                                let start = Instant::now();
                                renderer.prepare(&render_list, window);
                                let prepare = start.elapsed();
                                let start = Instant::now();
                                if let Some(present) = renderer.submit_frame(request.synchronize_with_window) {
                                    let (finished, result) = craft_runtime::sync::oneshot::channel();
                                    if completed_sender.send(RenderCompletion::Present { present, finished }).is_ok() {
                                        if let Some(proxy) = &event_loop_proxy {
                                            proxy.wake_up();
                                        }
                                        result.await.ok();
                                    }
                                }
                                let submit = start.elapsed();
                                buffers.recycle(buffer_index, render_list);
                                frame.finish_render(prepare, submit);
                                completed_sender.send(RenderCompletion::Frame(frame)).ok();
                            } else {
                                buffers.recycle(buffer_index, render_list);
                            }
                            if let Some(proxy) = &event_loop_proxy {
                                proxy.wake_up();
                            }
                        }
                        RenderMessage::Close => {
                            info!("Closing");
                            break;
                        }
                    }
                }
            });
        });
    }

    /// Schedules an element for animation updates.
    pub fn schedule_element_animations(owner: &Weak<RefCell<Self>>, element: Weak<RefCell<dyn ElementInternals>>) {
        ANIMATIONS.with_borrow_mut(|(elements, _)| elements.push((owner.clone(), element)));
    }

    /// Cancel an element for animation updates.
    pub fn cancel_element_animations(element: &Weak<RefCell<dyn ElementInternals>>) {
        let _ = ANIMATIONS.try_with(|animations| {
            let (elements, ticks) = &mut *animations.borrow_mut();
            elements.retain_mut(|(_, registered)| {
                if !Weak::ptr_eq(registered, element) {
                    return true;
                }
                *registered = Weak::<RefCell<Self>>::new();
                *ticks > 0
            });
        });
    }
}

fn surface_rect(renderer: &dyn Renderer) -> Rectangle {
    Rectangle::new(
        0.0,
        0.0,
        NonNegativeF32::new(renderer.surface_width()).expect("surface width must be non-negative"),
        NonNegativeF32::new(renderer.surface_height()).expect("surface height must be non-negative"),
    )
}

fn collect_tab_navigation_elements(
    children: &[DynElement],
    navigation_elements: &mut Vec<(Rc<RefCell<dyn ElementInternals>>, bool)>,
) {
    for child in children {
        let (is_visible, is_keyboard_focusable, grandchildren) = {
            let child = child.borrow();
            (
                child.is_visible() && !child.element_data().accessibility_hidden,
                child.is_keyboard_focusable(),
                child.element_data().children.clone(),
            )
        };

        if !is_visible {
            continue;
        }
        navigation_elements.push((child.inner.clone(), is_keyboard_focusable));
        collect_tab_navigation_elements(&grandchildren, navigation_elements);
    }
}

fn tick_element_animations(
    element: &mut dyn ElementInternals,
    delta: Duration,
    sample: bool,
    next_refresh: &mut Option<Duration>,
) {
    if sample {
        element.animation_tick(delta);
        for animation in &element.element_data().animations {
            if let Some(delay) = animation.next_refresh() {
                *next_refresh = Some(next_refresh.map_or(delay, |previous| previous.min(delay)));
            }
        }
    } else {
        for animation in &mut element.element_data_mut().animations {
            animation.tick(delta);
        }
    }
}

fn should_sample_animations(element: &dyn ElementInternals) -> bool {
    let mut parent = element.parent();
    while let Some(ancestor) = parent {
        let ancestor = ancestor.borrow();
        if !ancestor.is_visible() {
            return false;
        }
        parent = ancestor.parent();
    }

    element.is_visible()
        || element
        .element_data()
        .animations
        .iter()
        .flat_map(|animation| &animation.key_frames)
        .flat_map(|frame| frame.styles())
        .any(|style| matches!(style, StyleVariant::Display(_) | StyleVariant::Visible(_)))
}
