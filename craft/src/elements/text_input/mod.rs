use std::cell::RefCell;
use std::ops::Deref;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use craft_primitives::geometry::{Rectangle, TrblRectangle};
use craft_primitives::{Color, NonNegativeF32};

use craft_renderer::RenderList;
use craft_renderer::text_renderer_data::TextScroll;

use craft_resource_manager::ResourceManager;

use issho::{AccessEvent, IsshoError};
use smallvec::SmallVec;

use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{Ime, MouseButton as PointerButton};
use winit::keyboard::{Key, NamedKey};
use winit::window::{ImeCapabilities, ImeEnableRequest, ImeHint, ImePurpose, ImeRequest, ImeRequestData};

use crate::app::{ELEMENTS, queue_event, request_apply_layout};
use crate::elements::element_data::ElementData;
use crate::elements::text_editor_state::TextEditorState;
use crate::elements::text_menu::{TextAction, show_text_menu, starts_selection};
use crate::elements::traits::clone_element;
use crate::elements::{internal_helpers, scrollable, AsElement, DynElement, Element, ElementInternals};
use crate::events::{Event, EventKind, TextInputSubmittedEvent};
use crate::layout::GummyTree;
use crate::layout::layout_context::{GummyTextInputContext, LayoutContext, TextHashKey};
use crate::style::{Display, Style, TextStyle, Unit};
use crate::text::RangedStyles;
use crate::text::text_context::TextContext;
use crate::theme::{ColorRole, ShapeRole};

const LINE_BREAKS: [char; 4] = ['\r', '\n', '\u{2028}', '\u{2029}'];

/// Editable text area.
#[derive(Clone)]
pub struct TextInput {
    pub(crate) inner: Rc<RefCell<TextInputInner>>,
}

/// Holds a non-owning reference to a [`TextInput`] element.
#[derive(Clone, Debug)]
pub struct WeakTextInput {
    inner: Weak<RefCell<TextInputInner>>,
}

impl WeakTextInput {
    /// Attempts to upgrade to a [`TextInput`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<TextInput> {
        self.inner.upgrade().map(|inner| TextInput { inner })
    }
}

// A stateful element that shows text.
#[derive(Clone)]
pub struct TextInputInner {
    pub(crate) element_data: ElementData,
    text_style: TextStyle,
    pub(crate) ranged_styles: Option<RangedStyles>,
    pub(crate) disabled: bool,
    pub(crate) state: TextEditorState,
    scroll_x: f32,
    pub(crate) me: Weak<RefCell<Self>>,
}

impl TextInput {
    /// Creates a new [`WeakTextInput`] reference to this element.
    pub fn downgrade(&self) -> WeakTextInput {
        WeakTextInput {
            inner: Rc::downgrade(&self.inner),
        }
    }

    /// Creates a single line editable text input.
    pub fn new(text: &str) -> Self {
        Self {
            inner: TextInputInner::new(text),
        }
    }

    /// Disables the text input.
    pub fn set_disabled(&self, disabled: bool) {
        self.inner.borrow_mut().disabled(disabled);
    }

    /// Returns whether the element is disabled.
    pub fn get_disabled(&self) -> bool {
        self.inner.borrow().disabled
    }

    /// Returns the text in the text input.
    ///
    /// This does not include the ime preedit text.
    pub fn get_text(&self) -> String {
        self.inner.borrow().state.editor().text().chars().collect()
    }

    /// Set the text.
    ///
    /// Updates the text content immediately. Mark layout and render caches as dirty. Layout and
    /// render caches will be computed in the next layout/render pass.
    pub fn set_text(&self, text: &str) {
        self.inner.borrow_mut().set_text(text);
    }

    /// Styles the text along ranges.
    pub fn set_ranged_styles(&self, ranged_styles: RangedStyles) {
        self.inner.borrow_mut().set_ranged_styles(ranged_styles);
    }

    /// Returns the ranged styles.
    pub fn get_ranged_styles(&self) -> Option<RangedStyles> {
        self.inner.borrow().ranged_styles.clone()
    }
}

impl Element for TextInput {}

impl Drop for TextInputInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl AsElement for TextInput {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for TextInputInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for TextInputInner {
    fn clear_focus(&mut self) -> bool {
        if !internal_helpers::clear_focus(self) {
            return false;
        }
        self.stop_cursor_blink();
        self.state.cancel_preedit(&mut self.element_data);
        self.set_ime_enabled(false);
        true
    }

    fn text_style(&self) -> Option<&TextStyle> {
        Some(&self.text_style)
    }

    fn text_style_mut(&mut self) -> Option<&mut TextStyle> {
        Some(&mut self.text_style)
    }

    fn deep_clone(&self) -> DynElement {
        DynElement::new(clone_element::<Self, _>(self, |element, gummy_tree| {
            let me = Rc::downgrade(element);
            let mut element = element.borrow_mut();
            element.me = me;
            let gummy_id = element.element_data.layout.gummy_node_id();
            element.state.gummy_id = Some(gummy_id);
            element.state.editor.gummy_id = Some(gummy_id);
            let context = LayoutContext::TextInput(GummyTextInputContext {
                element: element.me.clone(),
            });
            gummy_tree.set_node_context(gummy_id, Some(context));
            Some(gummy_id)
        }))
    }

    fn apply_layout(
        &mut self,
        gummy_tree: &mut GummyTree,
        z_index: &mut u32,
        text_context: &mut TextContext,
        scale_factor: f64,
    ) {
        let node = self.element_data.layout.gummy_node_id.unwrap();
        let has_new_layout = gummy_tree.has_new_layout(node);

        self.element_data.layout.has_new_layout = has_new_layout;

        let result = gummy_tree.get_layout(node);
        let render_available_space = gummy::Size {
            width: gummy::AvailableSpace::Definite((result.content_box_width() - result.scrollbar_size.width).max(0.0)),
            height: gummy::AvailableSpace::Definite(
                (result.content_box_height() - result.scrollbar_size.height).max(0.0),
            ),
        };
        let render_key = TextHashKey::new(gummy::Size::NONE, render_available_space);
        let scroll_to_cursor_after_layout = self.is_focused() && !self.state.is_rendered_for(render_key);
        let needs_text_layout = self.state.needs_final_layout(render_key);
        if has_new_layout {
            self.resolve_box(result, z_index);
            self.apply_borders(scale_factor);
            self.element_data.apply_scroll(result);
            self.element_data.layout.scroll_state.mark_old();
        }

        // For manual scroll updates.
        if !has_new_layout && self.element_data.layout.scroll_state.is_new() {
            self.element_data.apply_scroll(result);
            self.element_data.layout.scroll_state.mark_old();
        }

        if has_new_layout {
            gummy_tree.mark_seen(node);
        }

        if needs_text_layout {
            self.state.finalize_layout(render_available_space, text_context);

            if scroll_to_cursor_after_layout {
                self.state.maybe_scroll_to_cursor(&mut self.element_data);
            }
        }

        self.update_horizontal_scroll();
        self.state.render_text(&self.text_style);
    }

    fn draw(
        &mut self,
        render_list: &mut RenderList,
        _resource_manager: Arc<ResourceManager>,
        scale_factor: f64,
        _text_context: &mut TextContext,
    ) {
        if !self.is_visible() {
            return;
        }

        self.update_text_origin();
        self.maybe_start_overlay(render_list);
        self.add_hit_testable(render_list, true, scale_factor);
        let viewport = self.text_viewport();
        self.draw_borders(render_list, scale_factor);
        let is_scrollable = self.element_data.is_scrollable();
        let mut clip = self.element_data.layout.local_box().padding_rectangle();
        clip.set_x(viewport.x());
        clip.set_width(NonNegativeF32::new(viewport.width()).unwrap());
        render_list.push_layer(clip.scale(scale_factor));

        let text_scroll = if is_scrollable {
            Some(physical_text_scroll(
                self.element_data.scroll().scroll_y(),
                self.element_data.layout.computed_scroll_track.height(),
                scale_factor,
            ))
        } else {
            None
        };

        if let Some(text_render) = &self.state.text_render {
            let viewport = viewport.scale(scale_factor);
            let mut origin = viewport.position();
            origin.x -= self.scroll_x as f64 * scale_factor;
            render_list.draw_text_at(
                text_render,
                viewport,
                origin,
                text_scroll,
                self.is_focused() && self.state.editor().raw_selection().is_collapsed() && self.state.cursor_visible(),
                true,
            );
        }

        render_list.pop_layer();
        self.draw_scrollbar(render_list, scale_factor);
        self.maybe_end_overlay(render_list);
    }

    fn on_access_event(&mut self, event: AccessEvent) -> Result<(), IsshoError> {
        if matches!(event, AccessEvent::ShowContextMenu) && !self.menu_actions().is_empty() {
            return self.element_data.request_context_menu();
        }
        self.element_data.on_access_event(event)
    }

    fn on_event(&mut self, event: &mut EventKind, text_context: &mut TextContext) {
        self.state.is_active = true;
        let focused = self.is_focused();
        let ime_owns_keyboard_event = focused
            && matches!(
                &*event,
                EventKind::KeyDown(keyboard_event) | EventKind::KeyUp(keyboard_event)
                    if keyboard_event.is_composing || self.state.editor().is_composing()
            );

        let editor_owns_scroll_key = ime_owns_keyboard_event
            || matches!(
                &*event,
                EventKind::KeyDown(keyboard_event) | EventKind::KeyUp(keyboard_event)
                    if matches!(
                        &keyboard_event.key,
                        Key::Named(
                            NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::Home | NamedKey::End
                        )
                    )
            );
        if !editor_owns_scroll_key {
            scrollable::handle_scroll_logic(self, event);
        }

        if event.is_default_prevented() {
            return;
        }

        let editor_generation = self.state.editor().generation();
        let scroll_y = self.element_data.scroll().scroll_y() as f64;

        match event {
            EventKind::ContextRequested(request) => {
                let actions = self.menu_actions();
                if show_text_menu(self, request, &actions)
                    && self.state.editor().selected_text().is_none()
                    && let Some(position) = request.position
                {
                    self.state.place_caret(text_context, position, scroll_y);
                }
            }
            EventKind::Custom(event) if !self.disabled && !self.state.editor().is_composing() => {
                if let Some(action) = event.data::<TextAction>() {
                    self.apply_text_action(*action, text_context);
                }
            }
            EventKind::Focus(_) if focused => {
                self.start_cursor_blink();
                self.update_horizontal_scroll();
                if !self.disabled {
                    self.set_ime_enabled(true);
                }
            }
            EventKind::Unfocus(_) => {
                self.stop_cursor_blink();
                self.state.disable_ime(text_context);
                self.set_ime_enabled(false);
            }
            EventKind::KeyDown(keyboard_event) | EventKind::KeyUp(keyboard_event) if ime_owns_keyboard_event => {
                // Candidate-list navigation belongs to the IME. Keep those keys
                // from reaching scrollable ancestors while composition is active.
                keyboard_event.stop_propagation();
            }
            EventKind::KeyDown(keyboard_event) | EventKind::KeyUp(keyboard_event)
                if !self.state.editor().is_composing() =>
            {
                if self.disabled || !keyboard_event.state.is_pressed() || !focused {
                    return;
                }
                let action = if cfg!(target_os = "macos") {
                    keyboard_event.modifiers.meta_key()
                } else {
                    keyboard_event.modifiers.control_key()
                };
                match &keyboard_event.key {
                    Key::Named(NamedKey::Enter) => {
                        if !keyboard_event.repeat {
                            let target = self.element_data.me.upgrade().unwrap();
                            queue_event(EventKind::TextInputSubmitted(TextInputSubmittedEvent::new(
                                DynElement::new(target),
                                self.get_text().to_owned(),
                            )));
                        }
                    }
                    Key::Character(c) if action && c.eq_ignore_ascii_case("v") => self.request_paste(),
                    Key::Character(c) if c.contains(LINE_BREAKS) => self.insert_text(text_context, c),
                    _ => self.state.key_press(text_context, keyboard_event, &mut self.element_data),
                }
                keyboard_event.stop_propagation();
            }
            EventKind::PointerDown(pointer_button) if starts_selection(pointer_button, &self.element_data) => {
                self.focus();
                self.set_pointer_capture(pointer_button.pointer_id);
                self.state.pointer_down(text_context, pointer_button, scroll_y);
            }
            EventKind::PointerUp(pointer_button) if pointer_button.button == Some(PointerButton::Left) => {
                self.state.pointer_up();
            }
            EventKind::LostPointerCapture(_) if self.state.is_pointer_down() => self.state.pointer_up(),
            EventKind::PointerMoved(pointer_moved) => {
                self.state
                    .move_pointer(text_context, pointer_moved.current.logical_point(), scroll_y);
            }
            EventKind::Ime(ime_event) => match &ime_event.ime {
                Ime::Disabled => {
                    self.state.ime_state.is_ime_active = false;
                    self.state.disable_ime(text_context);
                }
                Ime::Commit(text) => self.insert_text(text_context, text),
                Ime::Preedit(text, cursor) if text.contains(LINE_BREAKS) => {
                    let filtered_offset = |byte_offset| {
                        text[..text.floor_char_boundary(byte_offset)].split(LINE_BREAKS).map(str::len).sum()
                    };
                    let cursor = cursor.map(|(start, end)| (filtered_offset(start), filtered_offset(end)));
                    self.state.ime_pre_edit(text_context, &text.replace(LINE_BREAKS, ""), &cursor);
                }
                Ime::Preedit(text, cursor) => self.state.ime_pre_edit(text_context, text, cursor),
                Ime::DeleteSurrounding {
                    before_bytes,
                    after_bytes,
                } => {
                    if self
                        .state
                        .ime_delete_surrounding(text_context, *before_bytes, *after_bytes)
                    {
                        self.state.generate_text_changed_event(&self.element_data);
                    }
                }
                Ime::Enabled => self.state.ime_state.is_ime_active = true,
            },
            _ => {}
        }

        if self.state.editor().generation() != editor_generation {
            self.update_horizontal_scroll();
        }
        if self.state.is_layout_dirty {
            self.mark_dirty();
        } else if self.state.editor().generation() != editor_generation {
            request_apply_layout(self.element_data.layout.gummy_node_id());
            self.request_window_redraw();
        }
        {
            let value = self.state.editor().raw_text().to_owned();
            self.element_data.set_accessibility_value(value);
        }
        if self.state.ime_state.is_ime_active {
            self.update_ime();
        }
    }

    fn get_default_style() -> Style
    where
        Self: Sized,
    {
        let mut style = Style::new();

        style.set_display(Display::Block);

        const BORDER_COLOR: Color = Color::from_rgb8(199, 199, 206);
        style.set_border_color(TrblRectangle::new_all(BORDER_COLOR));
        style.set_border_width(TrblRectangle::new_all(Unit::Px(1.0)));
        style.set_border_radius([(5.0, 5.0); 4]);
        style.border_role = Some(ColorRole::Outline);
        style.shape_role = Some(ShapeRole::ExtraSmall);

        let padding = Unit::Px(4.0);
        style.set_padding(TrblRectangle::new_all(padding));

        style
    }

    fn set_scale_factor(&mut self, scale_factor: f64) {
        self.element_data.applied_scale_factor = scale_factor;
        self.apply_borders(scale_factor);
        self.state.set_scale_factor(scale_factor);
        self.mark_dirty();
    }

    fn on_text_style_changed(&mut self) {
        self.state.set_style(&self.text_style);
        self.disable_line_wrap();
    }

    fn animation_tick(&mut self, delta: Duration) {
        let mut animations = std::mem::take(&mut self.element_data.animations);
        for animation in &mut animations {
            animation.tick(delta);
            if animation.key_frames.is_empty() {
                self.state.update_cursor_blink(self.is_focused(), animation);
            } else if animation.key_frames.len() >= 2 {
                animation.apply_styles(&mut |style| self.set_style_variant(style));
            }
        }
        self.element_data.animations = animations;

        scrollable::update_scroll(self, self.state.cursor_blink_active());
    }
}

impl TextInputInner {
    fn menu_actions(&self) -> SmallVec<[TextAction; 7]> {
        let editor = self.state.editor();
        if self.disabled || editor.is_composing() {
            return SmallVec::new();
        }
        let selected = editor.selected_text().is_some();
        [
            (TextAction::Undo, editor.can_undo()),
            (TextAction::Redo, editor.can_redo()),
            (TextAction::Cut, selected && crate::clipboard::CAN_COPY),
            (TextAction::Copy, selected && crate::clipboard::CAN_COPY),
            (TextAction::Paste, cfg!(feature = "clipboard")),
            (TextAction::Delete, selected),
            (TextAction::SelectAll, !editor.raw_text().is_empty()),
        ]
        .into_iter()
        .filter_map(|(action, available)| available.then_some(action))
        .collect()
    }

    fn apply_text_action(&mut self, action: TextAction, context: &mut TextContext) {
        let generation = self.state.editor().generation();
        match action {
            TextAction::Copy => return self.state.copy(context),
            TextAction::Paste => return self.request_paste(),
            TextAction::SelectAll => return self.state.driver(context).select_all(),
            TextAction::Undo => self.state.driver(context).undo(),
            TextAction::Redo => self.state.driver(context).redo(),
            TextAction::Cut => self.state.cut(context),
            TextAction::Delete => {
                if self.state.editor().selected_text().is_none() {
                    return;
                }
                self.state.driver(context).delete_selection(true);
            }
        }
        if self.state.editor().generation() != generation {
            if !self.state.is_layout_dirty {
                self.state.clear_cache();
            }
            self.state.generate_text_changed_event(&self.element_data);
        }
    }

    fn text_viewport(&self) -> Rectangle {
        let layout = &self.element_data.layout;
        let local_box = layout.local_box();
        let origin = local_box.content_rectangle_position();
        let size = local_box.content_rectangle_size();
        Rectangle::new(
            origin.x as f32,
            origin.y as f32,
            NonNegativeF32::new((size.width - layout.scrollbar_size.width).max(0.0)).unwrap(),
            NonNegativeF32::new(size.height.abs()).unwrap(),
        )
    }

    fn update_text_origin(&mut self) {
        let mut origin = self.get_computed_box_transformed().content_rectangle_position();
        origin.x -= self.scroll_x as f64;
        self.state.set_origin(&origin);
    }

    fn update_horizontal_scroll(&mut self) {
        let editor = self.state.editor();
        let Some(layout) = editor.try_layout() else { return };
        let Some(line) = layout.get(0) else { return };
        let scale = self.element_data.applied_scale_factor as f32;
        let width = self.text_viewport().width();
        let metrics = line.metrics();
        
        let min_scroll = (metrics.offset / scale).min(0.0);
        let max_scroll = ((metrics.offset + metrics.advance + 1.0) / scale - width).max(0.0);
        let mut scroll = self.scroll_x.clamp(min_scroll, max_scroll);

        if self.is_focused() && width > 0.0 {
            let caret = editor.raw_selection().focus().geometry(layout, 1.0);
            let left = caret.x0 as f32 / scale;
            let right = caret.x1 as f32 / scale;
            if left < scroll {
                scroll = left;
            } else if right > scroll + width {
                scroll = right - width;
            }
        }
        self.scroll_x = scroll;
        self.update_text_origin();
    }

    fn disable_line_wrap(&mut self) {
        self.state.editor.edit_styles()
            .insert(parley::StyleProperty::TextWrapMode(parley::TextWrapMode::NoWrap));
    }

    fn insert_text(&mut self, context: &mut TextContext, text: &str) {
        let filtered = text.replace(LINE_BREAKS, "");
        if !text.is_empty() && filtered.is_empty() {
            return;
        }
        self.state.insert_or_replace_selection(context, &filtered);
        self.state.generate_text_changed_event(&self.element_data);
    }

    fn request_paste(&self) {
        let target = self.me.clone();
        let generation = self.state.editor().generation();
        crate::clipboard::paste(Box::new(move |text, context| {
            let Some(target) = target.upgrade() else { return };
            let mut inner = target.borrow_mut();
            if inner.disabled || inner.state.editor().is_composing()
                || inner.state.editor().generation() != generation { return; }
            inner.insert_text(context, &text);
            inner.update_horizontal_scroll();
            inner.mark_dirty();
            inner.request_window_redraw();
            let value = inner.state.editor().raw_text().to_owned();
            inner.element_data.set_accessibility_value(value);
        }));
    }

    fn set_ime_enabled(&mut self, enabled: bool) {
        let Some(window) = self.state.ime_state.set_enabled(&self.element_data, enabled) else {
            return;
        };

        let request = if enabled {
            let capabilities = ImeCapabilities::new()
                .with_hint_and_purpose()
                .with_cursor_area()
                .with_surrounding_text();
            let cursor_area = self.ime_cursor_area();
            let request_data = self.ime_request_data(cursor_area);
            let enable_request = ImeEnableRequest::new(capabilities, request_data)
                .expect("IME capabilities and initial state must match");
            ImeRequest::Enable(enable_request)
        } else {
            ImeRequest::Disable
        };

        let _ = window.request_ime_update(request);
    }

    fn update_ime(&mut self) {
        let Some(window) = self
            .element_data
            .window
            .as_ref()
            .and_then(Weak::upgrade)
            .and_then(|window| window.borrow().winit_window())
        else {
            return;
        };
        let cursor_area = self.ime_cursor_area();
        let request_data = self.ime_request_data(cursor_area);
        let _ = window.request_ime_update(ImeRequest::Update(request_data));
    }

    fn ime_cursor_area(&self) -> Rectangle {
        let fallback = self.get_computed_box_transformed().content_rectangle();
        self.state
            .ime_cursor_area(fallback, self.element_data.scroll().scroll_y())
    }

    fn ime_request_data(&self, cursor_area: Rectangle) -> ImeRequestData {
        ImeRequestData::default()
            .with_hint_and_purpose(ImeHint::NONE, ImePurpose::Normal)
            .with_cursor_area(
                LogicalPosition::new(cursor_area.x(), cursor_area.y()).into(),
                LogicalSize::new(cursor_area.width(), cursor_area.height()).into(),
            )
            .with_surrounding_text(
                self.state
                    .ime_surrounding_text()
                    .expect("text input must produce valid IME surrounding text"),
            )
    }

    /// Starts the cursor blink animation.
    fn start_cursor_blink(&mut self) {
        self.request_window_redraw();
        let Some(animation) = self.state.start_cursor_blink(crate::platform::cursor_blink_interval()) else {
            return;
        };

        if self
            .element_data
            .animations
            .iter()
            .any(|animation| animation.key_frames.is_empty())
        {
            return;
        }

        let should_schedule = self.element_data.animations.is_empty();
        self.element_data.animations.push(animation);
        if should_schedule {
            self.schedule_element_animations();
        }
    }

    /// Stops the cursor blink animation.
    fn stop_cursor_blink(&mut self) {
        self.state.stop_cursor_blink();
        if self.element_data.layout.scroll_state.is_moving() {
            self.request_window_redraw();
            return;
        }

        let had_animations = !self.element_data.animations.is_empty();
        self.element_data
            .animations
            .retain(|animation| !animation.key_frames.is_empty());
        if had_animations && self.element_data.animations.is_empty() {
            self.cancel_element_animations();
        }
        self.request_window_redraw();
    }

    pub fn new(text: &str) -> Rc<RefCell<Self>> {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<TextInputInner>>| {
            let text_style = TextStyle::default();
            RefCell::new(TextInputInner {
                element_data: ElementData::new(me.clone(), true),
                ranged_styles: Some(RangedStyles::new(vec![])),
                disabled: false,
                state: TextEditorState::new(&text_style),
                text_style,
                scroll_x: 0.0,
                me: me.clone(),
            })
        });
        let mut inner_mut = inner.borrow_mut();
        inner_mut.element_data.style = Self::get_default_style();
        inner_mut.disable_line_wrap();

        {
            inner_mut.element_data.set_accessibility_role(issho::Role::TextInput);
            inner_mut.element_data.set_accessibility_enabled(true);
        }
        inner_mut.set_text(text);

        let context = Some(LayoutContext::TextInput(GummyTextInputContext {
            element: inner_mut.me.clone(),
        }));
        inner_mut.element_data.create_layout_node(context);

        let gummy_id = inner_mut.element_data.layout.gummy_node_id;
        inner_mut.state.gummy_id = gummy_id;
        inner_mut.state.editor.gummy_id = gummy_id;

        ELEMENTS.with_borrow_mut(|elements| {
            elements.insert(inner_mut.deref());
        });
        crate::theme::scope::refresh_widget(&mut *inner_mut);
        drop(inner_mut);
        inner
    }

    pub fn disabled(&mut self, disabled: bool) -> &mut Self {
        self.disabled = disabled;
        self.element_data.set_accessibility_enabled(!disabled);
        self
    }

    pub fn get_text(&self) -> &str {
        self.state.editor().raw_text()
    }

    /// Set the text.
    ///
    /// Updates the text content immediately. Mark layout and render caches as dirty. Layout and
    /// render caches will be computed in the next layout/render pass.
    pub fn set_text(&mut self, text: &str) -> &mut Self {
        let text = text.replace(LINE_BREAKS, "");
        self.state.set_text(&text);
        self.mark_dirty();
        self.element_data.set_accessibility_value(text);
        self
    }

    pub fn set_ranged_styles(&mut self, ranged_styles: RangedStyles) -> &mut Self {
        self.state.set_ranged_styles(ranged_styles);
        self.mark_dirty();
        self
    }
}

fn physical_text_scroll(scroll_y: f32, scroll_height: f32, scale_factor: f64) -> TextScroll {
    TextScroll::new(scroll_y * scale_factor as f32, scroll_height * scale_factor as f32)
}
