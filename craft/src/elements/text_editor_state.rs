use std::cell::Cell;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use gummy::{AvailableSpace, NodeId};

use parley::{Affinity, BoundingBox, ContentWidths, Cursor, Selection};

use craft_primitives::NonNegativeF32;
use craft_primitives::brush::Brush;
use craft_primitives::geometry::{Point, Rectangle};

use craft_renderer::text_renderer_data::TextRender;

#[cfg(target_arch = "wasm32")]
use web_time::{Duration, Instant};

use winit::dpi;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{ImeSurroundingText, Window};

use crate::app::{GUMMY_TREE, queue_event, request_apply_layout};
use crate::elements::element_data::ElementData;
use crate::elements::DynElement;
use crate::events::{EventKind, KeyboardEvent, PointerButtonEvent, TextInputChangedEvent};
use crate::layout::layout_context::TextHashKey;
use crate::style::{Animation, Repeat, TextStyle, TextStyleProperty, TimingFunction};
use crate::text::parley_editor::{PlainEditor, PlainEditorDriver, PreparedLayout};
use crate::text::text_context::TextContext;
use crate::text::{RangedStyles, text_render_data};

pub(crate) struct TextEditorState {
    pub(crate) gummy_id: Option<NodeId>,
    origin: Point,

    pub is_active: bool,
    pub(crate) ime_state: ImeState,
    pub(crate) editor: PlainEditor,

    size_cache: HashMap<TextHashKey, gummy::Size<f32>>,

    // The key used by the interactive editor's presented layout.
    presented_layout_key: Option<TextHashKey>,

    current_render_key: Option<TextHashKey>,
    content_widths: Option<ContentWidths>,
    prepared_layout: Option<PreparedLayout>,

    pub(crate) text_render: Option<Arc<TextRender>>,
    scale_factor: f64,

    pointer_down: bool,
    cursor_pos: Point,
    cursor_visible: bool,
    modifiers: Option<ModifiersState>,
    blink_start: Option<Instant>,
    blink_interval: Option<Duration>,

    /// True if the node needs laid-out.
    pub is_layout_dirty: bool,
}

impl Clone for TextEditorState {
    fn clone(&self) -> Self {
        Self {
            gummy_id: self.gummy_id,
            origin: self.origin,
            is_active: self.is_active,
            ime_state: ImeState::default(),
            editor: self.editor.clone(),
            size_cache: self.size_cache.clone(),
            presented_layout_key: self.presented_layout_key,
            current_render_key: self.current_render_key,
            content_widths: self.content_widths,
            prepared_layout: None,
            text_render: self.text_render.clone(),
            scale_factor: self.scale_factor,
            pointer_down: self.pointer_down,
            cursor_pos: self.cursor_pos,
            cursor_visible: self.cursor_visible,
            modifiers: self.modifiers,
            blink_start: self.blink_start,
            blink_interval: self.blink_interval,
            is_layout_dirty: self.is_layout_dirty,
        }
    }
}

impl TextEditorState {
    pub(crate) fn new(default_style: &TextStyle) -> Self {
        let mut editor = PlainEditor::new(default_style.font_size, None);
        editor.set_scale(1.0);
        let style_set = editor.edit_styles();
        default_style.add_styles_to_style_set(style_set);
        Self {
            gummy_id: None,
            origin: Default::default(),
            ime_state: ImeState::default(),
            is_active: false,
            editor,
            size_cache: Default::default(),
            presented_layout_key: None,
            current_render_key: None,
            content_widths: None,
            prepared_layout: None,
            text_render: None,
            scale_factor: 1.0,
            pointer_down: false,
            cursor_pos: Point::default(),
            cursor_visible: false,
            modifiers: None,
            blink_start: None,
            blink_interval: None,
            is_layout_dirty: true,
        }
    }
}

#[derive(Default)]
pub(crate) struct ImeState {
    pub is_ime_active: bool,
    composing: Weak<Cell<bool>>,
    window: Option<std::sync::Weak<dyn Window>>,
}

impl ImeState {
    pub(super) fn set_enabled(&mut self, data: &ElementData, enabled: bool) -> Option<Arc<dyn Window>> {
        self.is_ime_active = enabled;
        if !enabled {
            let window = self.window.take();
            let composing = std::mem::take(&mut self.composing).upgrade()?;
            composing.set(false);
            return window?.upgrade();
        }

        let owner = data.window.as_ref()?.upgrade()?;
        let mut owner = owner.borrow_mut();
        owner.ime_composing = Rc::default();
        self.composing = Rc::downgrade(&owner.ime_composing);
        let window = owner.winit_window();
        self.window = window.as_ref().map(Arc::downgrade);
        window
    }
}

impl TextEditorState {
    /// Returns the last known pointer position in editor-layout coordinates.
    ///
    /// Editor-layout coordinates are element-local and include the editor scale
    /// and text scroll offset. The point may be outside the text input.
    pub fn cursor_pos(&self) -> Point {
        self.cursor_pos
    }

    pub(crate) fn is_rendered_for(&self, key: TextHashKey) -> bool {
        self.text_render.is_some() && self.current_render_key == Some(key)
    }

    pub(crate) fn needs_final_layout(&self, key: TextHashKey) -> bool {
        self.is_layout_dirty || !self.is_rendered_for(key) || self.presented_layout_key != Some(key)
    }

    /// Sets the pointer position from a pointer-move event.
    ///
    /// The point should be relative to the top left of the window.
    pub fn move_pointer(&mut self, text_context: &mut TextContext, pointer_position: Point, scroll_y: f64) {
        let prev_pos = self.cursor_pos();
        self.set_pointer_position(pointer_position, scroll_y);
        // macOS seems to generate a spurious move after selecting word?
        if self.is_pointer_down() && prev_pos != self.cursor_pos() && !self.editor.is_composing() {
            self.reset_blink();
            let cursor_pos = self.cursor_pos();
            self.driver(text_context)
                .extend_selection_to_point(cursor_pos.x as f32, cursor_pos.y as f32);
            if let Some(gummy_id) = self.gummy_id {
                request_apply_layout(gummy_id);
            }
        }
    }

    /// Returns a suggested scroll offset (y) to ensure the cursor is visible
    /// within a viewport of the given height.
    pub fn calculate_scroll_to_cursor(&self, viewport_height: f32, current_scroll_y: f32) -> f32 {
        // TODO: Rewrite this function. It is likely incorrect.
        let cursor_rect = if let Some(r) = self.editor.cursor_geometry(1.0) {
            parley_box_to_rect(r)
        } else {
            return current_scroll_y;
        };

        logical_scroll_to_cursor(cursor_rect, self.scale_factor, viewport_height, current_scroll_y)
    }

    /// Sets the text input's content origin in window-logical coordinates.
    ///
    /// The point should be relative to the top left of the window.
    pub fn set_origin(&mut self, origin: &Point) {
        self.origin = *origin;
    }

    fn set_pointer_position(&mut self, pointer: Point, scroll_y: f64) {
        self.cursor_pos = pointer_to_editor_position(pointer, self.origin, scroll_y, self.scale_factor);
    }

    /// Measures an alternate layout constraint without changing the interactive
    /// editor's presented layout, selection, or render data.
    pub fn measure(
        &mut self,
        known_dimensions: gummy::Size<Option<f32>>,
        available_space: gummy::Size<AvailableSpace>,
        text_context: &mut TextContext,
    ) -> gummy::Size<f32> {
        let key = TextHashKey::new(known_dimensions, available_space);
        if let Some(size) = self.size_cache.get(&key) {
            return *size;
        }

        self.ensure_prepared_layout(text_context);
        let content_widths = self.content_widths.unwrap();
        let width_constraint = physical_width_constraint(
            known_dimensions.width,
            available_space.width,
            content_widths,
            self.scale_factor,
        );
        let (width, height) = self
            .editor
            .measure_layout(self.prepared_layout.as_mut().unwrap(), width_constraint);

        let size = physical_size_to_logical(width, height, self.scale_factor);
        self.size_cache.insert(key, size);
        size
    }

    fn ensure_prepared_layout(&mut self, text_context: &mut TextContext) {
        if self.prepared_layout.is_none() {
            let prepared = self
                .editor
                .prepare_layout(&mut text_context.font_context, &mut text_context.layout_context);
            self.content_widths = Some(prepared.content_widths());
            self.prepared_layout = Some(prepared);
        }
    }

    pub fn clear_cache(&mut self) {
        self.is_layout_dirty = true;
        self.size_cache.clear();
        self.presented_layout_key = None;
        self.current_render_key = None;
        self.text_render = None;
        self.content_widths = None;
        self.prepared_layout = None;

        if let Some(id) = self.gummy_id {
            GUMMY_TREE.with_borrow_mut(|gummy_tree| {
                gummy_tree.mark_dirty(id);
            })
        }
    }

    pub fn finalize_layout(
        &mut self,
        available_space: gummy::Size<AvailableSpace>,
        text_context: &mut TextContext,
    ) -> gummy::Size<f32> {
        let key = TextHashKey::new(gummy::Size::NONE, available_space);

        if !self.is_layout_dirty
            && self.presented_layout_key == Some(key)
            && let Some(layout) = self.editor.try_layout()
        {
            let size = physical_size_to_logical(layout.width(), layout.height(), self.scale_factor);
            self.size_cache.insert(key, size);
            if !self.is_rendered_for(key) {
                self.current_render_key = Some(key);
                self.text_render = Some(Arc::new(text_render_data::from_editor(layout)));
            }
            return size;
        }

        let width_constraint = match available_space.width {
            AvailableSpace::Definite(width) => {
                Some(dpi::PhysicalUnit::from_logical::<f32, f32>(width, self.scale_factor).0)
            }
            AvailableSpace::MinContent | AvailableSpace::MaxContent => {
                self.ensure_prepared_layout(text_context);
                let content_widths = self.content_widths.unwrap();
                physical_width_constraint(None, available_space.width, content_widths, self.scale_factor)
            }
        };

        let (width, height) = if let Some(prepared) = self.prepared_layout.take() {
            self.editor.adopt_prepared_layout(prepared, width_constraint)
        } else {
            self.editor.set_width(width_constraint);
            self.editor
                .refresh_layout(&mut text_context.font_context, &mut text_context.layout_context);
            let layout = self.editor.try_layout().unwrap();
            (layout.width(), layout.height())
        };
        let size = physical_size_to_logical(width, height, self.scale_factor);

        self.size_cache.insert(key, size);
        self.presented_layout_key = Some(key);
        self.current_render_key = Some(key);
        let layout = self.editor.try_layout().unwrap();
        self.text_render = Some(Arc::new(text_render_data::from_editor(layout)));
        self.is_layout_dirty = false;
        size
    }

    #[allow(dead_code)]
    pub fn get_cursor_link(&self, cursor_pos: Point, ranged_styles: Option<&RangedStyles>) -> Option<String> {
        if let Some(ranged_styles) = ranged_styles {
            let layout = self.editor.try_layout().unwrap();
            for (range, style) in ranged_styles.styles.iter() {
                if let TextStyleProperty::Link(link) = style {
                    let anchor = Cursor::from_byte_index(layout, range.start, Affinity::Downstream);
                    let focus = Cursor::from_byte_index(layout, range.end, Affinity::Downstream);
                    let selection = Selection::new(anchor, focus);
                    let link_rects = selection.geometry(layout);
                    for link_rect in link_rects {
                        if parley_box_to_rect(link_rect.0).contains(&cursor_pos) {
                            return Some(link.clone());
                        }
                    }
                }
            }
        }
        None
    }

    pub(super) fn start_cursor_blink(&mut self, interval: Option<Duration>) -> Option<Animation> {
        self.blink_interval = interval.filter(|duration| !duration.is_zero());
        self.reset_blink();
        self.blink_interval
            .map(|interval| Animation::new(interval, Repeat::Forever, TimingFunction::Linear).refresh_interval(interval))
    }

    fn reset_blink(&mut self) {
        self.blink_start = self.blink_interval.map(|_| Instant::now());
        self.cursor_visible = true;
    }

    pub fn cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    pub(super) fn stop_cursor_blink(&mut self) {
        self.blink_start = None;
        self.blink_interval = None;
    }

    pub(super) fn cursor_blink_active(&self) -> bool {
        self.blink_interval.is_some()
    }

    pub(super) fn update_cursor_blink(&mut self, focused: bool, timer: &mut Animation) {
        self.update_cursor_blink_at(focused, timer, Instant::now());
    }

    fn update_cursor_blink_at(&mut self, focused: bool, timer: &mut Animation, now: Instant) {
        if !focused || !self.editor.raw_selection().is_collapsed() {
            self.blink_start = None;
            timer.refresh_interval = None;
        } else if let Some(interval) = self.blink_interval {
            let elapsed = now.duration_since(*self.blink_start.get_or_insert(now));
            self.cursor_visible = (elapsed.as_nanos() / interval.as_nanos()).is_multiple_of(2);
            timer.duration = interval;
            timer.current_duration = Duration::from_nanos_u128(elapsed.as_nanos() % interval.as_nanos());
            timer.refresh_interval = Some(interval);
        }
    }

    pub(crate) fn driver<'a>(&'a mut self, text_context: &'a mut TextContext) -> PlainEditorDriver<'a> {
        self.editor
            .driver(&mut text_context.font_context, &mut text_context.layout_context)
    }

    /// Set's the scale factor.
    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        self.scale_factor = scale_factor;
        self.editor.set_scale(scale_factor);
        self.clear_cache();
    }

    pub fn set_style(&mut self, style: &TextStyle) {
        let style_set = self.editor.edit_styles();
        style_set.clear();
        style.add_styles_to_style_set(style_set);
        self.editor.set_alignment(style.text_align.to_parley_alignment());
        self.clear_cache();
    }

    pub(super) fn place_caret(&mut self, text_context: &mut TextContext, position: Point, scroll_y: f64) {
        let point = pointer_to_editor_position(position, self.origin, scroll_y, self.scale_factor);
        self.driver(text_context).move_to_point(point.x as f32, point.y as f32);
    }

    pub fn pointer_down(&mut self, text_context: &mut TextContext, event: &PointerButtonEvent, scroll_y: f64) {
        self.set_pointer_position(event.position, scroll_y);
        self.pointer_down = true;
        self.reset_blink();
        if !self.editor.is_composing() {
            let cursor_pos = self.cursor_pos;
            let cursor_x = cursor_pos.x as f32;
            let cursor_y = cursor_pos.y as f32;

            /*if event.click_count() == 1 {
                if let Some(_link) = self.get_cursor_link(cursor_pos, element) {
                    // TODO generate event
                    return;
                }
            }*/

            let mut drv = self.driver(text_context);

            match event.click_count() {
                2 => drv.select_word_at_point(cursor_x, cursor_y),
                3 => drv.select_line_at_point(cursor_x, cursor_y),
                _ => drv.move_to_point(cursor_x, cursor_y),
            }
        }
    }

    pub fn pointer_up(&mut self) {
        self.pointer_down = false;
        self.reset_blink();
    }

    pub fn maybe_scroll_to_cursor(&mut self, element_data: &mut ElementData) {
        let height = element_data.layout.computed_box.padding_rectangle_size().height;
        let x = self.calculate_scroll_to_cursor(height, element_data.layout.scroll_state.scroll_y());
        if x < 0.0 {
            return;
        }
        if crate::elements::scrollable::set_scroll_y(&mut element_data.layout, x) {
            element_data.apply_accessibility_scroll_data();
        }
    }

    /// Insert at cursor, or replace selection.
    ///
    /// This requires a relayout.
    pub fn insert_or_replace_selection(&mut self, text_context: &mut TextContext, text: &str) {
        self.driver(text_context).insert_or_replace_selection(text, true);
        self.clear_cache();
    }

    pub fn is_pointer_down(&self) -> bool {
        self.pointer_down
    }

    pub(super) fn generate_text_changed_event(&self, element_data: &ElementData) {
        let target = element_data.me.upgrade().unwrap();
        queue_event(EventKind::TextInputChanged(TextInputChangedEvent::new(
            DynElement::new(target),
            self.editor.raw_text().to_string(),
        )));
    }

    pub fn key_press(
        &mut self,
        text_context: &mut TextContext,
        keyboard_event: &KeyboardEvent,
        element_data: &mut ElementData,
    ) {
        self.reset_blink();

        self.modifiers = Some(keyboard_event.modifiers);

        const IS_MAC: bool = cfg!(target_os = "macos");

        let (shift, action_mod, word_mod) = self
            .modifiers
            .map(|mods| {
                if IS_MAC {
                    // mac: cmd for actions, alt for words
                    (mods.shift_key(), mods.meta_key(), mods.alt_key())
                } else {
                    // windows/linux: Ctrl for both
                    (mods.shift_key(), mods.control_key(), mods.control_key())
                }
            })
            .unwrap_or_default();

        let mut driver = self.driver(text_context);

        match &keyboard_event.key {
            #[cfg(target_os = "windows")]
            Key::Character(c) if action_mod && c.to_lowercase() == "y" => {
                driver.redo();
                self.clear_cache();
                self.generate_text_changed_event(element_data);
            }
            Key::Character(c) if action_mod && c.to_lowercase() == "z" => {
                if shift {
                    driver.redo();
                } else {
                    driver.undo();
                }
                self.clear_cache();
                self.generate_text_changed_event(element_data);
            }
            Key::Character(c) if action_mod && matches!(c.to_lowercase().as_str(), "c" | "x") => {
                match c.to_lowercase().as_str() {
                    "c" => copy(&mut driver),
                    "x" => {
                        cut(&mut driver);
                        self.clear_cache();
                        self.generate_text_changed_event(element_data);
                    }
                    _ => (),
                }
            }
            Key::Character(c) if action_mod && matches!(c.to_lowercase().as_str(), "a") => {
                if shift {
                    driver.collapse_selection();
                } else {
                    driver.select_all();
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if IS_MAC && action_mod {
                    // mac: Cmd + Left = Line Start
                    if shift {
                        driver.select_to_line_start();
                    } else {
                        driver.move_to_line_start();
                    }
                } else if word_mod {
                    // windows: ctrl + left | mac: alt + left = word left
                    if shift {
                        driver.select_word_left();
                    } else {
                        driver.move_word_left();
                    }
                } else if shift {
                    driver.select_left();
                } else {
                    driver.move_left();
                }
                self.maybe_scroll_to_cursor(element_data);
            }
            Key::Named(NamedKey::ArrowRight) => {
                if IS_MAC && action_mod {
                    // mac: cmd + right = end of line
                    if shift {
                        driver.select_to_line_end();
                    } else {
                        driver.move_to_line_end();
                    }
                } else if word_mod {
                    // windows/linux: ctrl + right | mac: alt + right = word right
                    if shift {
                        driver.select_word_right();
                    } else {
                        driver.move_word_right();
                    }
                } else if shift {
                    driver.select_right();
                } else {
                    driver.move_right();
                }
                self.maybe_scroll_to_cursor(element_data);
            }
            Key::Named(NamedKey::ArrowUp) => {
                if IS_MAC && action_mod {
                    // mac: cmd + up = document start
                    if shift {
                        driver.select_to_text_start();
                    } else {
                        driver.move_to_text_start();
                    }
                } else if word_mod {
                    if shift {
                        driver.select_left();
                        driver.select_to_hard_line_start();
                    } else {
                        driver.move_left();
                        driver.move_to_hard_line_start();
                    }
                } else if shift {
                    driver.select_up();
                } else {
                    driver.move_up();
                }
                self.maybe_scroll_to_cursor(element_data);
            }
            Key::Named(NamedKey::ArrowDown) => {
                if IS_MAC && action_mod {
                    // mac: cmd + down = end of document
                    if shift {
                        driver.select_to_text_end();
                    } else {
                        driver.move_to_text_end();
                    }
                } else if word_mod {
                    if shift {
                        driver.select_to_hard_line_end();
                        driver.select_right();
                    } else {
                        driver.move_to_hard_line_end();
                        driver.move_right();
                    }
                } else if shift {
                    driver.select_down();
                } else {
                    driver.move_down();
                }
                self.maybe_scroll_to_cursor(element_data);
            }
            Key::Named(NamedKey::Home) => {
                if action_mod {
                    if shift {
                        driver.select_to_text_start();
                    } else {
                        driver.move_to_text_start();
                    }
                } else if shift {
                    driver.select_to_line_start();
                } else {
                    driver.move_to_line_start();
                }
                self.maybe_scroll_to_cursor(element_data);
            }
            Key::Named(NamedKey::End) => {
                let mut drv = self.driver(text_context);

                if action_mod {
                    if shift {
                        drv.select_to_text_end();
                    } else {
                        drv.move_to_text_end();
                    }
                } else if shift {
                    drv.select_to_line_end();
                } else {
                    drv.move_to_line_end();
                }
                self.maybe_scroll_to_cursor(element_data);
            }
            Key::Named(NamedKey::Delete) => {
                if word_mod {
                    driver.delete_word(true);
                } else {
                    driver.delete(true);
                }
                self.clear_cache();
                self.generate_text_changed_event(element_data);
            }
            Key::Named(NamedKey::Backspace) => {
                if IS_MAC && action_mod {
                    driver.move_anchor_to_line_start();
                    driver.insert_or_replace_selection("", true);
                } else if word_mod {
                    if IS_MAC {
                        driver.move_anchor_word_left();
                        self.insert_or_replace_selection(text_context, "");
                    } else {
                        driver.backdelete_word(true);
                    }
                } else {
                    driver.backdelete(true);
                }

                self.clear_cache();
                self.generate_text_changed_event(element_data);
            }
            Key::Named(NamedKey::Enter) => {
                driver.insert_or_replace_selection("\n", true);
                self.clear_cache();
                self.generate_text_changed_event(element_data);
            }
            Key::Character(character) => {
                driver.insert_or_replace_selection(character, true);
                self.clear_cache();
                self.generate_text_changed_event(element_data);
            }
            _ => (),
        }
    }

    pub fn copy(&mut self, text_context: &mut TextContext) {
        copy(&mut self.driver(text_context));
    }

    pub fn cut(&mut self, text_context: &mut TextContext) {
        cut(&mut self.driver(text_context));
        self.clear_cache();
    }

    pub fn ime_pre_edit(&mut self, text_context: &mut TextContext, text: &str, cursor: &Option<(usize, usize)>) {
        if text.is_empty() {
            self.driver(text_context).clear_compose();
        } else {
            self.driver(text_context).set_compose(text, *cursor);
        }
        self.clear_cache();
    }

    pub fn ime_delete_surrounding(
        &mut self,
        text_context: &mut TextContext,
        before_bytes: usize,
        after_bytes: usize,
    ) -> bool {
        let compose = self.editor.raw_compose().as_ref().and_then(|range| {
            let text = self.editor.raw_text().get(range.clone())?.to_owned();
            let selection = self.editor.raw_selection();
            let anchor = selection.anchor().index().checked_sub(range.start)?;
            let focus = selection.focus().index().checked_sub(range.start)?;
            (anchor <= text.len() && focus <= text.len()).then_some((text, (anchor, focus)))
        });

        let selection_range = if let Some(compose) = self.editor.raw_compose() {
            compose.start..compose.start
        } else {
            self.editor.raw_selection().text_range()
        };
        let committed_len = self.editor.raw_text().len() - self.editor.raw_compose().as_ref().map_or(0, Range::len);
        let delete_start = selection_range.start.saturating_sub(before_bytes);
        let delete_end = selection_range.end.saturating_add(after_bytes).min(committed_len);
        let committed_text_is_boundary = |index: usize| {
            if let Some(compose) = self.editor.raw_compose() {
                let raw_index = if index < compose.start {
                    index
                } else {
                    index.saturating_add(compose.len())
                };
                self.editor.raw_text().is_char_boundary(raw_index)
            } else {
                self.editor.raw_text().is_char_boundary(index)
            }
        };
        if !committed_text_is_boundary(delete_start) || !committed_text_is_boundary(delete_end) {
            return false;
        }
        if delete_start == selection_range.start && delete_end == selection_range.end {
            return false;
        }

        let mut driver = self.driver(text_context);
        if compose.is_some() {
            driver.clear_compose();
        }
        if let Some(after_bytes) = NonZeroUsize::new(after_bytes) {
            driver.delete_bytes_after_selection(after_bytes);
        }
        if let Some(before_bytes) = NonZeroUsize::new(before_bytes) {
            driver.delete_bytes_before_selection(before_bytes);
        }
        if let Some((text, cursor)) = compose {
            driver.set_compose(&text, Some(cursor));
        }
        self.clear_cache();
        true
    }

    pub(super) fn ime_surrounding_text(&self) -> Option<ImeSurroundingText> {
        let mut text = self.editor.raw_text().to_owned();
        let selection = self.editor.raw_selection();
        let (cursor, mut anchor) = if let Some(compose) = self.editor.raw_compose() {
            let insertion = compose.start;
            text.replace_range(compose.clone(), "");
            (insertion, insertion)
        } else {
            (selection.focus().index(), selection.anchor().index())
        };

        // Keep the caret centered within winit's surrounding-text byte limit.
        // A selection larger than the limit cannot be represented, so expose it
        // as a collapsed selection at the caret.
        let max_bytes = ImeSurroundingText::MAX_TEXT_BYTES.saturating_sub(1);
        let selection_start = cursor.min(anchor);
        let selection_end = cursor.max(anchor);
        if selection_end - selection_start > max_bytes {
            anchor = cursor;
        }

        let represented_start = cursor.min(anchor);
        let represented_end = cursor.max(anchor);
        let spare = max_bytes.saturating_sub(represented_end - represented_start);
        let mut start = represented_start.saturating_sub(spare / 2);
        while start < represented_start && !text.is_char_boundary(start) {
            start += 1;
        }
        let mut end = text.len().min(start.saturating_add(max_bytes));
        while end > represented_end && !text.is_char_boundary(end) {
            end -= 1;
        }

        if anchor < start || anchor > end {
            anchor = cursor;
        }
        ImeSurroundingText::new(text.get(start..end)?.to_owned(), cursor - start, anchor - start).ok()
    }

    pub(super) fn ime_cursor_area(&self, fallback: Rectangle, scroll_y: f32) -> Rectangle {
        let Some(layout) = self.editor.try_layout() else {
            return fallback;
        };
        let cursor = parley_box_to_rect(self.editor.raw_selection().focus().geometry(layout, 1.0));
        let scale_factor = self.scale_factor as f32;

        Rectangle::new(
            self.origin.x as f32 + cursor.x() / scale_factor,
            self.origin.y as f32 + cursor.y() / scale_factor - scroll_y,
            NonNegativeF32::new((cursor.width() / scale_factor).max(f32::EPSILON)).unwrap(),
            NonNegativeF32::new((cursor.height() / scale_factor).max(f32::EPSILON)).unwrap(),
        )
    }

    pub fn disable_ime(&mut self, text_context: &mut TextContext) {
        self.driver(text_context).clear_compose();
        self.clear_cache();
    }

    pub(super) fn cancel_preedit(&mut self, data: &mut ElementData) {
        if self.editor.cancel_compose() {
            self.clear_cache();
            data.set_accessibility_value(self.editor.raw_text().to_owned());
        }
    }

    pub fn editor(&self) -> &PlainEditor {
        &self.editor
    }

    pub fn set_text(&mut self, text: &str) {
        self.editor.set_text(text);
        self.clear_cache();
    }

    pub fn set_ranged_styles(&mut self, ranged_styles: RangedStyles) {
        self.editor.set_ranged_styles(ranged_styles);
        self.clear_cache();
    }

    pub fn render_text(&mut self, style: &TextStyle) {
        let backgrounds: Vec<(Range<usize>, Brush)> = self
            .editor()
            .ranged_styles
            .styles
            .iter()
            .filter_map(|(range, style)| {
                if let TextStyleProperty::BackgroundBrush(color) = style {
                    Some((range.clone(), color.clone()))
                } else {
                    None
                }
            })
            .collect();

        let layout = self.editor.try_layout().unwrap();
        let backgrounds: Vec<(Selection, Brush)> = backgrounds
            .iter()
            .map(|(range, color)| {
                (
                    Selection::new(
                        Cursor::from_byte_index(layout, range.start, Affinity::Downstream),
                        Cursor::from_byte_index(layout, range.end, Affinity::Downstream),
                    ),
                    color.clone(),
                )
            })
            .collect();
        let text_renderer = self.text_render.as_mut().unwrap();
        let text_renderer = Arc::make_mut(text_renderer);
        for line in text_renderer.lines.iter_mut() {
            line.backgrounds.clear();
        }
        for (selection, color) in backgrounds.iter() {
            selection.geometry_with(layout, |rect, line| {
                text_renderer.lines[line]
                    .backgrounds
                    .push((parley_box_to_rect(rect), color.clone()));
            });
        }

        for line in text_renderer.lines.iter_mut() {
            line.selections.clear();
        }
        self.editor.selection_geometry_with(|rect, line| {
            text_renderer.lines[line]
                .selections
                .push((parley_box_to_rect(rect), style.selection_brush.clone()));
        });

        let cursor_brush = style.cursor_brush.as_ref().unwrap_or(&style.text_brush);
        text_renderer.cursor = self.editor.cursor_geometry(1.0).map(|r| (parley_box_to_rect(r), cursor_brush.clone()));
    }
}

pub(super) fn parley_box_to_rect(bounds: BoundingBox) -> Rectangle {
    Rectangle::from_kurbo(peniko::kurbo::Rect::new(bounds.x0, bounds.y0, bounds.x1, bounds.y1))
}

fn physical_width_constraint(
    known_width: Option<f32>,
    available_width: AvailableSpace,
    content_widths: ContentWidths,
    scale_factor: f64,
) -> Option<f32> {
    if let Some(width) = known_width {
        return Some(dpi::PhysicalUnit::from_logical::<f32, f32>(width, scale_factor).0);
    }

    match available_width {
        AvailableSpace::MinContent => Some(content_widths.min),
        AvailableSpace::MaxContent => Some(content_widths.max),
        AvailableSpace::Definite(width) => Some(dpi::PhysicalUnit::from_logical::<f32, f32>(width, scale_factor).0),
    }
}

fn physical_size_to_logical(width: f32, height: f32, scale_factor: f64) -> gummy::Size<f32> {
    gummy::Size {
        width: dpi::LogicalUnit::from_physical::<f32, f32>(width, scale_factor).0,
        height: dpi::LogicalUnit::from_physical::<f32, f32>(height, scale_factor).0,
    }
}

fn pointer_to_editor_position(pointer: Point, origin: Point, scroll_y: f64, scale_factor: f64) -> Point {
    let local = pointer - origin;
    Point::new(local.x * scale_factor, (local.y + scroll_y) * scale_factor)
}

fn logical_scroll_to_cursor(
    cursor_rect: Rectangle,
    scale_factor: f64,
    viewport_height: f32,
    current_scroll_y: f32,
) -> f32 {
    let scale_factor = scale_factor as f32;
    let margin = 2.0;
    let cursor_top = cursor_rect.top() / scale_factor - margin;
    let cursor_bottom = cursor_rect.bottom() / scale_factor + margin;

    let mut new_scroll = current_scroll_y;

    if cursor_top < current_scroll_y {
        new_scroll = cursor_top;
    } else if cursor_bottom > current_scroll_y + viewport_height {
        new_scroll = cursor_bottom - viewport_height;
    }

    new_scroll.max(0.0)
}

fn copy(drv: &mut PlainEditorDriver) {
    if let Some(text) = drv.editor.selected_text() {
        crate::clipboard::copy(text.to_owned());
    }
}

fn cut(drv: &mut PlainEditorDriver) {
    if let Some(text) = drv.editor.selected_text()
        && crate::clipboard::copy(text.to_owned())
    {
        drv.delete_selection(true);
    }
}
