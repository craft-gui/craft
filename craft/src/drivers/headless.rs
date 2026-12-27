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

#[cfg(test)]
mod harness_tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use craft_primitives::geometry::Size;

    use crate::elements::{Container, Element, Window};
    use crate::{RendererType, px};

    use super::run;

    #[test]
    fn block_layout_preserves_intrinsic_image_dimensions() {
        use craft_resource_manager::image::ImageResource;
        use craft_resource_manager::resource::Resource;
        use craft_resource_manager::resource_type::ResourceType;

        use crate::ResourceId;
        use crate::elements::Image;

        run("Image layout", |test| {
            let resource = Resource {
                resource_type: ResourceType::Image,
                data: Box::new(ImageResource {
                    image: image::RgbaImage::new(32, 16),
                }),
                expiration_time: None,
            };
            test.driver.app.resource_manager.insert(ResourceId::DUMMY, resource.into());
            let window = Window::new_with_renderer("Image", RendererType::Blank);
            let image = Image::dummy();
            window.push_child(&image);
            test.open(&window, Size::new(200.0, 100.0));

            let size = image.get_computed_box_transformed().size();
            assert_eq!((size.width, size.height), (32.0, 16.0));

            image.set_width(px(64));
            image.set_height(px(40));
            test.drive();
            let size = image.get_computed_box_transformed().size();
            assert_eq!((size.width, size.height), (64.0, 40.0));

            image.set_width(crate::auto());
            image.set_height(crate::auto());
            test.drive();
            let size = image.get_computed_box_transformed().size();
            assert_eq!((size.width, size.height), (32.0, 16.0));
        });
    }

    #[test]
    fn headless_click_dispatches_to_the_target_window() {
        run("headless click", |test| {
            let clicked = Rc::new(Cell::new(false));
            let clicked_copy = clicked.clone();
            let button = Container::new();
            button.set_width(px(100));
            button.set_height(px(50));
            button.add_pointer_button_up_listener(move |_| clicked_copy.set(true));
            let window = Window::new_with_renderer("Headless", RendererType::Blank);
            window.set_width(px(200));
            window.set_height(px(100));
            window.push_child(&button);

            test.open(&window, Size::new(200.0, 100.0));
            test.click(&button);

            assert!(clicked.get());
        });
    }

    #[test]
    fn submenu_focus_transfer_preserves_the_click_until_release() {
        use crate::elements::{ContextMenu, ContextMenuItem};
        use super::{HeadlessApp, Point, WindowEvent};

        run("Submenu focus", |test| {
            let owner = Window::new_with_renderer("Owner", RendererType::Blank);
            test.open(&owner, Size::new(400.0, 300.0));
            let menu = ContextMenu::column();
            let submenu = ContextMenu::column();
            let item = ContextMenuItem::row();
            let selected = Rc::new(Cell::new(false));
            let clicked = selected.clone();
            item.add_click_listener(move |_| clicked.set(true));
            submenu.push_child(item);
            let more = ContextMenuItem::row();
            more.set_context_menu(&submenu);
            menu.push_child(&more);
            menu.show(&owner, None);
            test.drive();
            let parent = HeadlessApp::element_window(&menu);
            test.pointer_move(&parent, Point::new(12.0, 12.0));
            assert!(more.is_focused());
            let child = HeadlessApp::element_window(&submenu);
            test.pointer_move(&child, Point::new(12.0, 12.0));
            test.driver.send_event(parent, WindowEvent::Focused(false));
            test.driver.send_event(child.clone(), WindowEvent::Focused(true));
            test.pointer_down(&child);
            assert!(submenu.get_parent().is_ok());
            test.pointer_up(&child);
            assert!(selected.get());
            assert!(submenu.get_parent().is_err());
            assert!(menu.get_parent().is_err());
        });
    }

    #[test]
    fn keyboard_navigation_restores_menu_and_host_focus() {
        use winit::keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey};

        use crate::elements::{ContextMenu, ContextMenuItem, Text};
        use super::{ElementState, HeadlessApp, KeyEvent};

        let press = |key, code| KeyEvent {
            physical_key: PhysicalKey::Code(code),
            logical_key: Key::Named(key),
            text: None,
            location: KeyLocation::Standard,
            state: ElementState::Pressed,
            repeat: false,
            text_with_all_modifiers: None,
            key_without_modifiers: Key::Named(key),
        };

        run("Menu keyboard navigation", |test| {
            let owner = Window::new_with_renderer("Owner", RendererType::Blank);
            let host = Text::new("Primary");
            host.set_selectable(false);
            let menu = ContextMenu::column();
            let first = ContextMenuItem::row();
            let more = ContextMenuItem::row();
            let submenu = ContextMenu::column();
            let leaf = ContextMenuItem::row();
            let selected = Rc::new(Cell::new(false));
            let clicked = selected.clone();
            leaf.add_click_listener(move |_| clicked.set(true));
            submenu.push_child(&leaf);
            more.set_context_menu(&submenu);
            menu.push_child(&first);
            menu.push_child(&more);
            host.set_context_menu(&menu);
            owner.push_child(&host);
            test.open(&owner, Size::new(400.0, 300.0));
            test.keyboard_input(&owner, press(NamedKey::Tab, KeyCode::Tab));
            assert!(host.is_focused());
            menu.show(&host, None);
            test.drive();
            assert!(first.is_focused());

            // The parent popup receives native keys while its submenu is non-activating.
            let parent = HeadlessApp::element_window(&menu);
            test.keyboard_input(&parent, press(NamedKey::ArrowDown, KeyCode::ArrowDown));
            assert!(more.is_focused());
            for (key, code) in [(NamedKey::ArrowLeft, KeyCode::ArrowLeft), (NamedKey::Escape, KeyCode::Escape)] {
                test.keyboard_input(&parent, press(NamedKey::ArrowRight, KeyCode::ArrowRight));
                assert!(leaf.is_focused());
                test.keyboard_input(&parent, press(key, code));
                assert!(submenu.get_parent().is_err());
                assert!(more.is_focused());
            }

            test.keyboard_input(&parent, press(NamedKey::ArrowRight, KeyCode::ArrowRight));
            test.keyboard_input(&parent, press(NamedKey::Enter, KeyCode::Enter));
            assert!(selected.get());
            assert!(submenu.get_parent().is_err());
            assert!(menu.get_parent().is_err());
            assert!(host.is_focused());

            menu.show(&host, None);
            test.drive();
            assert!(first.is_focused());
            test.keyboard_input(&HeadlessApp::element_window(&menu), press(NamedKey::Escape, KeyCode::Escape));
            assert!(host.is_focused());
        });
    }

    #[test]
    fn pointer_capture_keeps_overlay_target_until_release() {
        use craft_primitives::geometry::Point;

        use crate::elements::AsElement;
        use crate::events::Event;
        use crate::style::Position;

        run("overlay pointer capture", |test| {
            let overlay = Container::new();
            overlay.set_width(px(40));
            overlay.set_height(px(40));
            overlay.set_overlay(true);
            overlay.set_position(Position::Absolute);
            overlay.add_pointer_button_down_listener(|event| {
                event.target().with_mut(|element| element.set_pointer_capture(event.pointer_id));
            });
            let content = Container::new();
            content.set_width(px(100));
            content.set_height(px(40));
            let window = Window::new_with_renderer("Capture", RendererType::Blank);
            window.set_width(px(100));
            window.set_height(px(40));
            window.push_child(&overlay);
            window.push_child(&content);
            let last_target = Rc::new(Cell::new(None));
            let observed = last_target.clone();
            window.add_pointer_moved_listener(move |event| {
                observed.set(Some(event.target().with(|element| element.id())));
            });

            test.open(&window, Size::new(100.0, 40.0));
            let overlay_id = overlay.with(|element| element.id());
            test.pointer_move(&window, Point::new(10.0, 10.0));
            assert_eq!(last_target.get(), Some(overlay_id));
            test.pointer_down(&window);
            last_target.set(None);
            test.pointer_move(&window, Point::new(75.0, 10.0));
            assert_eq!(last_target.get(), Some(overlay_id));
            test.pointer_up(&window);
            test.pointer_move(&window, Point::new(76.0, 10.0));
            assert_eq!(last_target.get(), Some(content.with(|element| element.id())));
        });
    }

    #[test]
    fn headless_click_is_routed_to_the_associated_window() {
        run("headless multi-window click", |test| {
            let first_clicked = Rc::new(Cell::new(false));
            let first_clicked_copy = first_clicked.clone();
            let first_button = Container::new();
            first_button.set_width(px(100));
            first_button.set_height(px(50));
            first_button.add_pointer_button_up_listener(move |_| first_clicked_copy.set(true));
            let first_window = Window::new_with_renderer("First", RendererType::Blank);
            first_window.set_width(px(200));
            first_window.set_height(px(100));
            first_window.push_child(first_button);

            let second_clicked = Rc::new(Cell::new(false));
            let second_clicked_copy = second_clicked.clone();
            let second_button = Container::new();
            second_button.set_width(px(100));
            second_button.set_height(px(50));
            second_button.add_pointer_button_up_listener(move |_| second_clicked_copy.set(true));
            let second_window = Window::new_with_renderer("Second", RendererType::Blank);
            second_window.set_width(px(200));
            second_window.set_height(px(100));
            second_window.push_child(&second_button);

            test.open(&first_window, Size::new(200.0, 100.0));
            test.open(&second_window, Size::new(200.0, 100.0));
            test.click(&second_button);

            assert!(!first_clicked.get());
            assert!(second_clicked.get());
        });
    }

    #[test]
    fn drawing_clears_the_window_redraw_flag() {
        run("headless redraw flag", |test| {
            let window = Window::new_with_renderer("Redraw", RendererType::Blank);
            window.set_width(px(200));
            window.set_height(px(100));

            test.open(&window, Size::new(200.0, 100.0));
            assert!(!window.redraw_requested());

            window.request_redraw();
            assert!(window.redraw_requested());

            test.drive();
            assert!(!window.redraw_requested());
        });
    }

    #[cfg(feature = "vello_cpu_renderer")]
    #[test]
    fn headless_cpu_renderer_produces_a_screenshot() {
        run("headless screenshot", |test| {
            let content = Container::new();
            content.set_width(px(80));
            content.set_height(px(40));
            content.set_background_color(crate::Color::from_rgb8(255, 0, 0));
            let window = Window::new_with_renderer("Screenshot", RendererType::VelloCPU);
            window.set_width(px(80));
            window.set_height(px(40));
            window.push_child(&content);

            test.open(&window, Size::new(80.0, 40.0));
            let screenshot = test.screenshot(&window);

            assert_eq!(screenshot.width, 80);
            assert_eq!(screenshot.height, 40);
            assert_eq!(screenshot.pixels.len(), 80 * 40 * 4);
            let center = (20 * 80 + 40) * 4;
            assert_eq!(&screenshot.pixels[center..center + 4], &[255, 0, 0, 255]);

            content.set_background_color(crate::Color::from_rgb8(0, 255, 0));
            test.drive();
            let updated = test.screenshot(&window);
            assert_eq!(&updated.pixels[center..center + 4], &[0, 255, 0, 255]);

            for (width, height) in [(192, 96), (48, 24)] {
                test.resize(&window, width, height);
                let resized = test.screenshot(&window);
                assert_eq!((resized.width, resized.height), (width as u16, height as u16));
                assert_eq!(resized.pixels.len(), (width * height * 4) as usize);
                assert_eq!(&resized.pixels[..4], &[0, 255, 0, 255]);
                assert_eq!(resized.pixels.last(), Some(&255));
            }
        });
    }
}
