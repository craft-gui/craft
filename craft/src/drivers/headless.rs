use craft_primitives::geometry::{Point, Size};

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ButtonSource, ElementState, Ime, KeyEvent, MouseButton, PointerSource, WindowEvent};

use crate::app::{App, WINDOW_MANAGER};
use crate::drivers::Driver;
use crate::elements::{Element, Window};

const MAX_SETTLE_PASSES: usize = 64;

pub struct HeadlessEvent {
    window: Window,
    winit_event: WindowEvent,
}

/// A driver without an OS backed window.
pub struct HeadlessDriver {
    event_receiver: std::sync::mpsc::Receiver<HeadlessEvent>,
    event_sender: std::sync::mpsc::Sender<HeadlessEvent>,
    app: App,
}

impl HeadlessDriver {
    pub fn new(app: App) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            event_receiver: rx,
            event_sender: tx,
            app,
        }
    }

    pub(crate) fn send_event(&self, window: Window, winit_event: WindowEvent) {
        self.event_sender
            .send(HeadlessEvent {
                window,
                winit_event,
            })
            .expect("test event receiver unexpectedly disconnected");
    }

    fn tick(&mut self) -> usize {
        let mut events_processed = 0;
        while let Ok(event) = self.event_receiver.try_recv() {
            events_processed += 1;
            self.dispatch_event(event);
        }

        self.app.on_about_to_wait(None);
        let windows = WINDOW_MANAGER.with_borrow(|manager| manager.clone_windows());
        for window in windows {
            window.wait_for_render();
        }
        events_processed
    }

    pub fn dispatch_event(&mut self, event: HeadlessEvent) {
        self.app.on_window_event(event.window, event.winit_event);
    }
}

impl Driver for HeadlessDriver {
    fn new(app: App) -> Self {
        Self::new(app)
    }

    fn run(mut self) {
        self.app.on_resume(None);
        self.tick();
    }
}

pub struct HeadlessApp {
    driver: HeadlessDriver,
    windows: Vec<Window>,
}

pub fn run<F>(name: &str, test: F)
where
    F: FnOnce(&mut HeadlessApp),
{
    let app = App::new(crate::CraftOptions::basic(name));
    HeadlessApp::run_with_app(app, test);
}

impl HeadlessApp {

    pub fn clipboard_text(&self) -> &str { self.driver.app.clipboard.headless_text() }

    pub fn set_clipboard_text(&mut self, text: &str) {
        crate::clipboard::copy(text.to_owned());
        self.drive();
    }

    pub(crate) fn new(app: App) -> Self {
        let mut driver = HeadlessDriver::new(app);
        driver.app.on_resume(None);
        Self {
            driver,
            windows: Vec::new(),
        }
    }

    fn run_with_app<F>(app: App, test: F)
    where
        F: FnOnce(&mut Self),
    {
        let mut headless_app = Self::new(app);
        test(&mut headless_app);
        headless_app.drive();
    }

    pub fn open(&mut self, window: &Window, size: Size<f32>) {
        if !self
            .windows
            .iter()
            .any(|registered| std::rc::Rc::ptr_eq(&registered.inner, &window.inner))
        {
            self.windows.push(window.clone());
        }

        self.driver.app.on_resize(window.clone(), size);
        self.drive();
    }

    pub fn resize(&mut self, window: &Window, width: u32, height: u32) {
        self.driver.send_event(
            window.clone(),
            WindowEvent::SurfaceResized(PhysicalSize::new(width, height)),
        );
        self.drive();
    }

    pub fn click<E: Element>(&mut self, element: &E) {
        let bounds = element.with(|element| element.get_computed_box_transformed().padding_rectangle());
        let point = Point::new(
            (bounds.x() + bounds.width() / 2.0) as f64,
            (bounds.y() + bounds.height() / 2.0) as f64,
        );
        let window = Self::element_window(element);

        self.enqueue_pointer_move(&window, point);
        self.drive();
        self.enqueue_pointer_button(&window, ElementState::Pressed);
        self.enqueue_pointer_button(&window, ElementState::Released);
        self.drive();
    }

    pub fn pointer_move(&mut self, window: &Window, point: Point) {
        self.enqueue_pointer_move(window, point);
        self.drive();
    }

    pub fn pointer_down(&mut self, window: &Window) {
        self.enqueue_pointer_button(window, ElementState::Pressed);
        self.drive();
    }

    pub fn pointer_up(&mut self, window: &Window) {
        self.enqueue_pointer_button(window, ElementState::Released);
        self.drive();
    }

    pub fn type_text(&mut self, window: &Window, text: impl Into<String>) {
        self.driver
            .send_event(window.clone(), WindowEvent::Ime(Ime::Commit(text.into())));
        self.drive();
    }

    pub fn ime(&mut self, window: &Window, event: Ime) {
        self.driver.send_event(window.clone(), WindowEvent::Ime(event));
        self.drive();
    }

    pub fn keyboard_input(&mut self, window: &Window, event: KeyEvent) {
        self.driver.app.on_keyboard_input(window.clone(), event);
        self.drive();
    }

    pub fn modifiers_changed(&mut self, window: &Window, modifiers: winit::keyboard::ModifiersState) {
        self.driver.send_event(window.clone(), WindowEvent::ModifiersChanged(modifiers.into()));
        self.drive();
    }

    pub fn frame(&mut self, window: &Window) {
        self.driver.send_event(window.clone(), WindowEvent::RedrawRequested);
        self.driver.tick();
    }

    pub fn drive(&mut self) {
        let mut idle_passes = 0;
        for _ in 0..MAX_SETTLE_PASSES {
            let events_processed = self.driver.tick();
            let dirty_windows: Vec<Window> = self
                .windows
                .iter()
                .filter(|window| window.redraw_requested())
                .cloned()
                .collect();

            if dirty_windows.is_empty() && events_processed == 0 {
                idle_passes += 1;
                if idle_passes == 2 {
                    return;
                }
            } else {
                idle_passes = 0;
            }

            for window in dirty_windows {
                self.driver.send_event(window, WindowEvent::RedrawRequested);
            }
        }

        panic!("Craft test application did not settle after {MAX_SETTLE_PASSES} passes");
    }

    pub fn screenshot(&self, window: &Window) -> craft_renderer::renderer::Screenshot {
        window.screenshot()
    }

    fn enqueue_pointer_move(&self, window: &Window, point: Point) {
        let scale_factor = window.effective_scale_factor();
        self.driver.send_event(
            window.clone(),
            WindowEvent::PointerMoved {
                device_id: None,
                event_time: None,
                history: Vec::new(),
                position: PhysicalPosition::new(point.x * scale_factor, point.y * scale_factor),
                primary: true,
                source: PointerSource::Mouse,
            },
        );
    }

    fn enqueue_pointer_button(&self, window: &Window, state: ElementState) {
        self.driver.send_event(
            window.clone(),
            WindowEvent::PointerButton {
                device_id: None,
                event_time: None,
                state,
                position: PhysicalPosition::new(
                    window.mouse_position().unwrap_or_default().x * window.effective_scale_factor(),
                    window.mouse_position().unwrap_or_default().y * window.effective_scale_factor(),
                ),
                primary: true,
                button: ButtonSource::Mouse(MouseButton::Left),
                is_macos_activation_click: false,
            },
        );
    }

    fn element_window<E: Element>(element: &E) -> Window {
        let window = element.with(|element| {
            element
                .element_data()
                .window
                .as_ref()
                .and_then(std::rc::Weak::upgrade)
                .expect("element must be attached to a window before interaction")
        });
        Window { inner: window }
    }
}

impl Drop for HeadlessApp {
    fn drop(&mut self) {
        WINDOW_MANAGER.with_borrow_mut(|window_manager| window_manager.clear());
    }
}
