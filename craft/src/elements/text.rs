use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gummy::{AvailableSpace, Size};
use issho::{AccessEvent, IsshoError};

use parley::{AlignmentOptions, ContentWidths, Selection};

use craft_primitives::brush::Brush;
use craft_primitives::geometry::{Affine, Point};

use craft_renderer::RenderList;

use craft_resource_manager::ResourceManager;

use rustc_hash::FxHashMap;

use smol_str::{SmolStr, ToSmolStr};

use crate::Role;
use crate::elements::element_data::ElementData;
use crate::elements::text_editor_state::parley_box_to_rect;
use crate::elements::text_menu::{TextAction, show_text_menu, starts_selection};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals};
use crate::events::{Event, EventKind, KeyboardEvent, PointerButton, PointerButtonEvent, PointerMovedEvent};
use crate::layout::GummyTree;
use crate::layout::layout_context::{GummyTextContext, LayoutContext, TextHashKey};
use crate::style::{FontWeight, TextAlign, TextStyle};
use crate::text::text_context::TextContext;
use crate::theme::TypographyRole;
use crate::text::text_render_data;
use crate::text::text_render_data::TextRender;
use winit::dpi;

const MAX_CACHE_SIZE: usize = 16;

pub(super) fn heading_font(level: u8) -> (f32, FontWeight) {
    let sizes = [32.0, 24.0, 20.0, 18.0, 16.0, 14.0];
    (sizes[usize::from(level) - 1], FontWeight::BOLD)
}

/// Displays plain selectable text.
#[derive(Clone)]
pub struct Text {
    pub(crate) inner: Rc<RefCell<TextInner>>,
}

/// Holds a non-owning reference to a [`Text`] element.
#[derive(Clone, Debug)]
pub struct WeakText {
    inner: Weak<RefCell<TextInner>>,
}

impl WeakText {
    /// Attempts to upgrade to a [`Text`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<Text> {
        self.inner.upgrade().map(|inner| Text { inner })
    }
}

#[derive(Clone)]
pub(crate) struct TextInner {
    element_data: ElementData,
    pub(crate) text_style: TextStyle,
    /// Whether the text can be selected.
    selectable: bool,
    /// Underlying text data.
    pub(crate) state: TextState,
    /// A weak reference to this element used for the gummy layout tree.
    me: Weak<RefCell<Self>>,
}

/// Text layout, render data, and state for the element's text.
#[derive(Clone)]
pub struct TextState {
    /// The laid out glyphs, lines, and cursors needed to draw the text.
    /// This includes all text data and is not culled.
    pub(crate) text_render: Option<Arc<TextRender>>,
    /// True if the pointer is pressed on the element.
    pub(crate) pointer_down: bool,
    /// The underlying string for this text element.
    text: SmolStr,
    /// The scale factor including zoom and display scaling.
    scale_factor: f64,
    /// Alignment of the text.
    text_align: TextAlign,
    /// The selected text range. Multiple selections are not yet supported.
    selection: Selection,
    layout: Option<parley::Layout<Brush>>,
    /// Cache used to store the computed size of text.
    measure_cache: FxHashMap<TextHashKey, Size<f32>>,
    /// The last measure key. If we have a new key, we need to re-layout the text.
    current_layout_key: Option<TextHashKey>,
    /// The last measure key requested during layout.
    /// Multiple measures may happen during layout, but only the final one needs rendered.
    last_requested_measure_key: Option<TextHashKey>,
    /// The last render key. If we have a new key, we need to re-render the layout out text.
    current_render_key: Option<TextHashKey>,
    content_widths: Option<ContentWidths>,
    /// True if the rendered text should use glyph caching.
    /// Can cause performance issues for animated text.
    use_glyph_cache: bool,
    /// The last known cursor position.
    ///
    /// The cursor is assumed to start at (0.0, 0.0). The cursor_pos may return points
    /// outside the text input.
    cursor_pos: Point,
    /// True if the layout needs to be recomputed for any reason.
    is_layout_dirty: bool,
}

impl Element for Text {}

impl Drop for TextInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl AsElement for Text {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for TextInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl Default for TextState {
    fn default() -> Self {
        Self {
            text: SmolStr::new(""),
            scale_factor: 1.0,
            text_align: Default::default(),
            selection: Selection::default(),
            text_render: None,
            layout: None,
            measure_cache: Default::default(),
            current_layout_key: None,
            last_requested_measure_key: None,
            current_render_key: None,
            content_widths: None,
            use_glyph_cache: true,
            pointer_down: false,
            cursor_pos: Point::new(0.0, 0.0),
            is_layout_dirty: false,
        }
    }
}

impl ElementInternals for TextInner {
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
            let node = element.element_data.layout.gummy_node_id();
            let context = LayoutContext::Text(GummyTextContext {
                element: element.me.clone(),
            });
            gummy_tree.set_node_context(node, Some(context));
            Some(node)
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
        let result = gummy_tree.get_layout(node);
        let has_new_layout = gummy_tree.has_new_layout(node);

        self.element_data.layout.has_new_layout = has_new_layout;
        if has_new_layout {
            self.resolve_box(result, z_index);
            self.apply_borders(scale_factor);
        }

        if has_new_layout {
            gummy_tree.mark_seen(node);
        }

        // It is slower to cache animating glyphs.
        let use_glyph_cache = !self
            .element_data
            .animations
            .iter()
            .any(|animation| !animation.is_finished() && animation.animates_font_size());

        let state: &mut TextState = &mut self.state;
        if state.current_layout_key != state.last_requested_measure_key {
            state.layout(
                state.last_requested_measure_key.unwrap().known_dimensions(),
                state.last_requested_measure_key.unwrap().available_space(),
            );
        }

        state.try_update_text_render(
            text_context,
            &self.text_style.selection_brush,
            &self.text_style.text_brush,
            use_glyph_cache,
        );
    }

    fn draw(
        &mut self,
        render_list: &mut RenderList,
        _resource_manager: Arc<ResourceManager>,
        _scale_factor: f64,
        _text_context: &mut TextContext,
    ) {
        if !self.is_visible() || self.element_data.layout.box_is_offscreen(render_list, _scale_factor) {
            return;
        }
        self.maybe_start_overlay(render_list);
        self.add_hit_testable(render_list, true, _scale_factor);
        let local_box = self.element_data.layout.local_box();
        self.draw_borders(render_list, _scale_factor);
        render_list.draw_text_at(
            self.state.text_render.as_ref().unwrap(),
            local_box.content_rectangle().scale(_scale_factor),
            Affine::scale(_scale_factor) * local_box.content_rectangle_position(),
            None,
            false,
            self.state.use_glyph_cache,
        );
        self.maybe_end_overlay(render_list);
    }

    fn on_access_event(&mut self, event: AccessEvent) -> Result<(), IsshoError> {
        if matches!(event, AccessEvent::ShowContextMenu) && self.selectable && !self.state.text.is_empty() {
            return self.element_data.request_context_menu();
        }
        self.element_data.on_access_event(event)
    }

    fn on_event(&mut self, event: &mut EventKind, _text_context: &mut TextContext) {
        if !self.selectable {
            return;
        }
        match event {
            EventKind::ContextRequested(request) if !self.state.text.is_empty() => {
                let actions: &[TextAction] = if crate::clipboard::CAN_COPY {
                    &[TextAction::Copy, TextAction::SelectAll]
                } else {
                    &[TextAction::SelectAll]
                };
                show_text_menu(self, request, actions);
            }
            EventKind::Custom(event) => match event.data::<TextAction>() {
                Some(TextAction::Copy) => {
                    self.copy_text();
                }
                Some(TextAction::SelectAll) => self.select_all(),
                _ => {}
            },
            EventKind::PointerDown(event) if starts_selection(event, &self.element_data) => {
                self.handle_pointer_down(event);
            }
            EventKind::PointerUp(event) if event.button == Some(PointerButton::Left) => {
                self.handle_pointer_up(event);
            }
            EventKind::LostPointerCapture(_) => self.state.pointer_down = false,
            EventKind::PointerMoved(event) => {
                self.handle_pointer_move(event);
            }
            EventKind::KeyDown(event) => {
                self.handle_key_down(event);
            }
            _ => {}
        }
    }

    fn set_scale_factor(&mut self, scale_factor: f64) {
        self.element_data.applied_scale_factor = scale_factor;
        self.apply_borders(scale_factor);
        self.state.is_layout_dirty = true;
        self.mark_dirty();
        self.state.scale_factor = scale_factor;
    }

    fn set_text_brush(&mut self, brush: Brush) {
        self.element_data.theme.overrides.color = true;
        if let Some(text_render) = &mut self.state.text_render {
            let text_render = Arc::make_mut(text_render);
            text_render.override_brush = Some(brush.clone());
        }
        self.text_style.text_brush = brush;
        self.request_window_redraw();
    }

    fn on_text_style_changed(&mut self) {
        self.state.is_layout_dirty = true;
    }

    fn set_selection_brush(&mut self, selection_brush: Brush) {
        self.element_data.theme.overrides.selection = true;
        self.state.update_text_selection(&selection_brush);
        self.text_style.selection_brush = selection_brush;
        self.request_window_redraw();
    }
}

impl Text {
    /// Creates a new [`WeakText`] reference to this element.
    pub fn downgrade(&self) -> WeakText {
        WeakText {
            inner: Rc::downgrade(&self.inner),
        }
    }

    /// Create a selectable text element with a given string.
    pub fn new(text: &str) -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<TextInner>>| {
            RefCell::new(TextInner {
                element_data: ElementData::new(me.clone(), false),
                text_style: TextStyle::default(),
                selectable: true,
                state: TextState::default(),
                me: me.clone(),
            })
        });
        let mut inner_mut = inner.borrow_mut();

        inner_mut.element_data.set_accessibility_role(Role::Label);
        let selectable = inner_mut.selectable;
        inner_mut.set_selectable(selectable);

        let text_context = Some(LayoutContext::Text(GummyTextContext {
            element: inner_mut.me.clone(),
        }));
        inner_mut.element_data.create_layout_node(text_context);
        inner_mut.set_text(text);
        crate::theme::scope::refresh_widget(&mut *inner_mut);

        drop(inner_mut);
        Text { inner }
    }

    pub fn h1(text: &str) -> Self {
        Self::heading(text, 1)
    }

    pub fn h2(text: &str) -> Self {
        Self::heading(text, 2)
    }

    pub fn h3(text: &str) -> Self {
        Self::heading(text, 3)
    }

    pub fn h4(text: &str) -> Self {
        Self::heading(text, 4)
    }

    pub fn h5(text: &str) -> Self {
        Self::heading(text, 5)
    }

    pub fn h6(text: &str) -> Self {
        Self::heading(text, 6)
    }

    fn heading(text: &str, level: u8) -> Self {
        let heading = Self::new(text);
        heading.set_accessibility_role(Role::Heading);
        heading.set_heading_level(level);
        let (size, weight) = heading_font(level);
        let roles = [
            TypographyRole::HeadlineLarge, TypographyRole::HeadlineMedium, TypographyRole::HeadlineSmall,
            TypographyRole::TitleLarge, TypographyRole::TitleMedium, TypographyRole::TitleSmall,
        ];
        let mut inner = heading.inner.borrow_mut();
        inner.text_style.font_size = size;
        inner.text_style.font_weight = weight;
        inner.element_data.theme.typography = Some(roles[usize::from(level) - 1]);
        crate::theme::scope::refresh_widget(&mut *inner);
        drop(inner);
        heading
    }

    pub fn set_accessibility_role(&self, role: Role) {
        Element::set_accessibility_role(self, role);
    }

    pub fn set_heading_level(&self, level: u8) {
        let text = self.inner.borrow();
        let data = &text.element_data;
        if let Some(key) = data.access_key
            && let Some(mut node) = data.access_tree.get_node_mut(key)
        {
            node.set_heading_level(level);
        }
    }

    pub fn get_heading_level(&self) -> u8 {
        let text = self.inner.borrow();
        let data = &text.element_data;
        data.access_key
            .and_then(|key| data.access_tree.get_node(key))
            .map(|node| node.heading_level())
            .unwrap_or_default()
    }

    /// Set whether the text is selectable.
    pub fn set_selectable(&self, selectable: bool) {
        self.inner.borrow_mut().set_selectable(selectable);
    }

    /// Return whether the text is selectable.
    pub fn selectable(&self) -> bool {
        self.inner.borrow().selectable()
    }

    /// Get the underlying text content regardless of selection.
    pub fn text(&self) -> String {
        self.inner.borrow().text().to_owned()
    }

    /// Set the content of the text. Layout and render will happen during the next frame.
    pub fn set_text(&self, text: &str) {
        self.inner.borrow_mut().set_text(text);
    }

    /// Set the content of the text. Layout and render will happen during the next frame.
    pub fn set_text_smol_str(&self, text: SmolStr) {
        self.inner.borrow_mut().set_text_smol_str(text);
    }
}

impl TextInner {
    /// Return whether the text is selectable.
    pub fn selectable(&self) -> bool {
        self.selectable
    }

    /// Set whether the text is selectable.
    pub fn set_selectable(&mut self, selectable: bool) -> &mut Self {
        self.selectable = selectable;
        self.element_data.set_selectable(self.selectable);
        self
    }

    /// Get the underlying text content regardless of selection.
    pub fn text(&self) -> &str {
        &self.state.text
    }

    /// Set the text.
    ///
    /// Updates the text content immediately. Mark layout and render caches as dirty. Layout and
    /// render caches will be computed in the next layout/render pass.
    pub fn set_text(&mut self, text: &str) -> &mut Self {
        self.set_text_smol_str(text.to_smolstr());
        self
    }

    /// Set the text.
    ///
    /// Updates the text content immediately. Mark layout and render caches as dirty. Layout and
    /// render caches will be computed in the next layout/render pass.
    pub fn set_text_smol_str(&mut self, text: SmolStr) {
        self.state.text = text;
        self.state.is_layout_dirty = true;
        self.mark_dirty();
        self.element_data.set_accessibility_text_content(self.state.text.clone());
    }

    /// Measure the size of the text given the current styles and layout constraints.
    pub(crate) fn measure(
        &mut self,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
        text_context: &mut TextContext,
    ) -> Size<f32> {
        self.state.measure(
            &self.text_style,
            known_dimensions,
            available_space,
            text_context,
        )
    }

    /// Handles pointer down. This involves text selection.
    fn handle_pointer_down(&mut self, event: &mut PointerButtonEvent) {
        self.focus();

        let origin = self.get_computed_box_transformed().content_rectangle_position();
        let state: &mut TextState = &mut self.state;
        state.cursor_pos = event.position - origin.to_vec2();
        let previous_selection = (state.selection.anchor(), state.selection.focus());
        state.pointer_down = true;
        let click_count = event.click_count();
        let cursor_pos = state.cursor_pos;
        match click_count {
            2 => state.select_word_at_point(cursor_pos),
            3 => state.select_line_at_point(cursor_pos),
            _ => state.move_to_point(cursor_pos),
        }
        let selection_changed = previous_selection != (state.selection.anchor(), state.selection.focus());
        if selection_changed {
            state.update_text_selection(&self.text_style.selection_brush);
        }
        if !matches!(click_count, 2 | 3) {
            self.set_pointer_capture(event.pointer_id);
        }
        if selection_changed {
            self.request_window_redraw();
        }
        event.prevent_default();
    }

    /// Handles pointer up. This involves text selection.
    fn handle_pointer_up(&mut self, event: &mut PointerButtonEvent) {
        self.state.pointer_down = false;
        self.release_pointer_capture(event.pointer_id);
        event.prevent_default();
    }

    /// Handles pointer move. This involves text selection.
    fn handle_pointer_move(&mut self, event: &mut PointerMovedEvent) {
        let text_position = self.get_computed_box_transformed().content_rectangle_position();
        let prev_pos = self.state.cursor_pos;
        // NOTE: Cursor position should be relative to the top left of the text box.
        self.state.cursor_pos = event.current.logical_point() - text_position.to_vec2();
        // macOS seems to generate a spurious move after selecting word?
        if self.state.pointer_down && prev_pos != self.state.cursor_pos {
            let previous_selection = (self.state.selection.anchor(), self.state.selection.focus());
            let cursor_pos = self.state.cursor_pos;
            self.state.extend_selection_to_point(cursor_pos);
            if previous_selection != (self.state.selection.anchor(), self.state.selection.focus()) {
                self.state
                    .update_text_selection(&self.text_style.selection_brush);
                self.request_window_redraw();
            }
        }
        event.prevent_default();
    }

    fn select_all(&mut self) {
        let Some(layout) = &self.state.layout else { return };
        self.state.selection = Selection::from_byte_index(layout, 0, Default::default())
            .move_lines(layout, isize::MAX, true);
        self.state.update_text_selection(&self.text_style.selection_brush);
        self.request_window_redraw();
    }

    fn copy_text(&self) -> bool {
        let range = self.state.selection.text_range();
        let range = if range.is_empty() { 0..self.text().len() } else { range };
        self.text().get(range).is_some_and(|text| crate::clipboard::copy(text.to_owned()))
    }

    #[cfg(all(
        any(target_os = "windows", target_os = "macos", target_os = "linux"),
        feature = "clipboard"
    ))]
    fn handle_ctrl_c(&mut self, event: &mut KeyboardEvent) {
        let copy_modifier = if cfg!(target_os = "macos") {
            event.modifiers.meta_key()
        } else {
            event.modifiers.control_key()
        };
        let is_c_key = matches!(&event.key, winit::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("c"));
        let is_copy_key_combo = self.is_focused() && !event.is_composing && copy_modifier && is_c_key;
        if is_copy_key_combo && !self.state.selection.is_collapsed() && self.copy_text() {
            event.prevent_default();
            event.stop_propagation();
        }
    }

    /// Handles keyboard selection.
    fn handle_keyboard_selection(&mut self, event: &mut KeyboardEvent) {
        if !self.is_focused() || event.is_composing {
            return;
        }
        let Some(layout) = self.state.layout.as_ref() else {
            return;
        };

        let extend = event.modifiers.shift_key();
        let is_mac = cfg!(target_os = "macos");
        let action_modifier = if is_mac {
            event.modifiers.meta_key()
        } else {
            event.modifiers.control_key()
        };
        let word_modifier = if is_mac {
            event.modifiers.alt_key()
        } else {
            event.modifiers.control_key()
        };
        let previous_selection = (self.state.selection.anchor(), self.state.selection.focus());
        let selection = &self.state.selection;
        self.state.selection = match &event.key {
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowLeft) => {
                if is_mac && action_modifier {
                    selection.line_start(layout, extend)
                } else if word_modifier {
                    selection.previous_visual_word(layout, extend)
                } else {
                    selection.previous_visual(layout, extend)
                }
            }
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowRight) => {
                if is_mac && action_modifier {
                    selection.line_end(layout, extend)
                } else if word_modifier {
                    selection.next_visual_word(layout, extend)
                } else {
                    selection.next_visual(layout, extend)
                }
            }
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowUp) => {
                if is_mac && action_modifier {
                    selection.move_lines(layout, isize::MIN, extend)
                } else if word_modifier {
                    selection
                        .previous_visual(layout, extend)
                        .hard_line_start(layout, extend)
                } else {
                    selection.previous_line(layout, extend)
                }
            }
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowDown) => {
                if is_mac && action_modifier {
                    selection.move_lines(layout, isize::MAX, extend)
                } else if word_modifier {
                    selection.hard_line_end(layout, extend).next_visual(layout, extend)
                } else {
                    selection.next_line(layout, extend)
                }
            }
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::Home) => {
                if action_modifier {
                    selection.move_lines(layout, isize::MIN, extend)
                } else {
                    selection.line_start(layout, extend)
                }
            }
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::End) => {
                if action_modifier {
                    selection.move_lines(layout, isize::MAX, extend)
                } else {
                    selection.line_end(layout, extend)
                }
            }
            _ => return,
        };

        if previous_selection != (self.state.selection.anchor(), self.state.selection.focus()) {
            self.state
                .update_text_selection(&self.text_style.selection_brush);
            self.request_window_redraw();
        }
        event.prevent_default();
        event.stop_propagation();
    }

    /// Handles key down, which is typically ctrl + c and keyboard based text selection.
    fn handle_key_down(&mut self, event: &mut KeyboardEvent) {
        #[cfg(all(
            any(target_os = "windows", target_os = "macos", target_os = "linux"),
            feature = "clipboard"
        ))]
        self.handle_ctrl_c(event);
        if event.is_propagation_stopped() {
            return;
        }
        self.handle_keyboard_selection(event);
    }
}

impl TextState {
    /// Measure the size of the text given the current styles and layout constraints.
    pub fn measure(
        &mut self,
        style: &TextStyle,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
        text_context: &mut TextContext,
    ) -> Size<f32> {
        if self.is_layout_dirty {
            self.clear_cache();
        }

        if self.layout.is_none() {
            let mut builder = text_context.tree_builder(self.scale_factor as f32, &style.to_text_style());
            let text = &self.text;
            builder.push_text(text);
            let (layout, _) = builder.build();
            self.content_widths = Some(layout.calculate_content_widths());
            self.layout = Some(layout);
        }

        self.text_align = style.text_align;

        let max_height = self
            .compute_constraints(known_dimensions, available_space)
            .height
            .map(|height| dpi::PhysicalUnit::new(height).to_logical::<f32>(self.scale_factor).0)
            .unwrap_or(f32::MAX);
        let known_dimensions = Size { height: None, ..known_dimensions };
        let available_space = Size {
            width: available_space.width.maybe_set(known_dimensions.width),
            height: AvailableSpace::MaxContent,
        };
        let key = TextHashKey::new(known_dimensions, available_space);
        self.last_requested_measure_key = Some(key);
        let natural = match self.measure_cache.get(&key) {
            Some(&size) => size,
            None => self.layout(known_dimensions, available_space),
        };
        Size { height: natural.height.min(max_height), ..natural }
    }

    /// Calculates the constraints from known dimensions and available space.
    fn compute_constraints(
        &mut self,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
    ) -> Size<Option<f32>> {
        let known_dimensions = known_dimensions.map(|dimension| {
            dimension.map(|value| dpi::PhysicalUnit::from_logical::<f32, f32>(value, self.scale_factor).0)
        });
        let content_widths = self.content_widths.as_ref().unwrap();
        let width_constraint = known_dimensions.width.or(match available_space.width {
            AvailableSpace::MinContent => Some(content_widths.min),
            AvailableSpace::MaxContent => Some(content_widths.max),
            AvailableSpace::Definite(width) => {
                let scaled_width: f32 = dpi::PhysicalUnit::from_logical::<f32, f32>(width, self.scale_factor).0;
                Some(scaled_width.max(content_widths.min))
            }
        });
        let height_constraint = known_dimensions.height.or(match available_space.height {
            AvailableSpace::MinContent => None,
            AvailableSpace::MaxContent => None,
            AvailableSpace::Definite(height) => {
                let scaled_height = dpi::PhysicalUnit::from_logical::<f32, f32>(height, self.scale_factor).0;
                Some(scaled_height)
            }
        });
        Size {
            width: width_constraint,
            height: height_constraint,
        }
    }

    /// Lays out the text with the given size constraints.
    fn layout_text(&mut self, key: TextHashKey, constraints: Size<Option<f32>>) -> Size<f32> {
        let alignment = self.text_align.to_parley_alignment();
        let layout = self.layout.as_mut().unwrap();
        layout.set_alignment(
            alignment,
            AlignmentOptions {
                align_when_overflowing: true,
                ..Default::default()
            },
        );
        layout.break_all_lines(constraints.width);
        self.selection = self.selection.refresh(layout);
        let height = layout.height().min(constraints.height.unwrap_or(f32::MAX));
        let size = dpi::PhysicalSize::new(layout.width(), height).to_logical::<f32>(self.scale_factor);
        self.current_layout_key = Some(key);
        Size {
            width: size.width,
            height: size.height,
        }
    }

    /// Caches the laid out text dimensions for a given key.
    fn cache_layout(&mut self, key: TextHashKey, size: Size<f32>) {
        if self.measure_cache.len() >= MAX_CACHE_SIZE && !self.measure_cache.contains_key(&key) {
            // TODO: Use LRU?
            let evicted_key = *self.measure_cache.keys().next().unwrap();
            self.measure_cache.remove(&evicted_key);
        }
        self.measure_cache.insert(key, size);
    }

    /// Lays out the text under the given constraints.
    pub fn layout(&mut self, known_dimensions: Size<Option<f32>>, available_space: Size<AvailableSpace>) -> Size<f32> {
        let constraints = self.compute_constraints(known_dimensions, available_space);
        let key = TextHashKey::new(known_dimensions, available_space);
        let size = self.layout_text(key, constraints);
        self.cache_layout(key, size);
        size
    }

    /// Use the text layout to update the rendered text data.
    pub fn try_update_text_render(
        &mut self,
        _text_context: &mut TextContext,
        selection_brush: &Brush,
        text_brush: &Brush,
        use_glyph_cache: bool,
    ) {
        self.use_glyph_cache = use_glyph_cache;

        if self.current_render_key == self.current_layout_key {
            return;
        }

        let layout = self.layout.as_ref().unwrap();
        let mut text_render = text_render_data::from_editor(layout);
        text_render.override_brush = Some(text_brush.clone());
        self.text_render = Some(Arc::new(text_render));
        self.current_render_key = self.current_layout_key;

        self.update_text_selection(selection_brush);
    }

    /// Extend the text selection to the point.
    pub fn extend_selection_to_point(&mut self, point: Point) {
        let scale_factor = self.layout.as_ref().unwrap().scale() as f64;
        let point = Point::new(point.x * scale_factor, point.y * scale_factor);
        self.selection = self
            .selection
            .extend_to_point(self.layout.as_ref().unwrap(), point.x as f32, point.y as f32);
    }

    /// Selects a word at the given point.
    pub fn select_word_at_point(&mut self, point: Point) {
        let scale_factor = self.layout.as_ref().unwrap().scale() as f64;
        let point = Point::new(point.x * scale_factor, point.y * scale_factor);
        self.selection = Selection::word_from_point(self.layout.as_ref().unwrap(), point.x as f32, point.y as f32);
    }

    /// Selects the line the given point.
    pub fn select_line_at_point(&mut self, point: Point) {
        let scale_factor = self.layout.as_ref().unwrap().scale() as f64;
        let point = Point::new(point.x * scale_factor, point.y * scale_factor);
        self.selection = Selection::line_from_point(self.layout.as_ref().unwrap(), point.x as f32, point.y as f32);
    }

    /// Moves the cursor to a single point.
    pub fn move_to_point(&mut self, point: Point) {
        let scale_factor = self.layout.as_ref().unwrap().scale() as f64;
        let point = Point::new(point.x * scale_factor, point.y * scale_factor);
        self.selection = Selection::from_point(self.layout.as_ref().unwrap(), point.x as f32, point.y as f32);
    }

    /// Clear all the text caches and rendered text data.
    pub fn clear_cache(&mut self) {
        self.layout = None;
        self.measure_cache.clear();
        self.current_layout_key = None;
        self.last_requested_measure_key = None;
        self.current_render_key = None;
        self.text_render = None;
        self.content_widths = None;
        self.is_layout_dirty = false;
    }

    /// Update the rendered text data with the highlighted text region.
    ///
    /// This is typically called after the text selection changes.
    fn update_text_selection(&mut self, selection_brush: &Brush) {
        if let Some(layout) = self.layout.as_ref() {
            let text_renderer = self.text_render.as_mut().unwrap();
            let text_renderer = Arc::make_mut(text_renderer);
            for line in text_renderer.lines.iter_mut() {
                line.selections.clear();
            }
            self.selection.geometry_with(layout, |rect, line| {
                text_renderer.lines[line]
                    .selections
                    .push((parley_box_to_rect(rect), selection_brush.clone()));
            });
        }
    }
}
