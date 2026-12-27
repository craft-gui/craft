use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use issho::{AccessEvent, IsshoError, RangeValue};
use peniko::Color;

use craft_primitives::NonNegativeF32;
use craft_primitives::brush::Brush;
use craft_primitives::geometry::{Point, Rectangle};
use craft_primitives::gradient::Gradient;

use craft_renderer::RenderList;

use craft_resource_manager::ResourceManager;

use winit::event::ElementState;
use winit::keyboard::{Key, NamedKey};

use crate::app::queue_event;
use crate::elements::element_data::ElementData;
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals};
use crate::events::{Event, EventKind, PointerButton, SliderValueChangedEvent};
use crate::layout::GummyTree;
use crate::palette;
use crate::style::Unit;
use crate::text::text_context::TextContext;
use crate::theme::ColorRole;

const PAGE_STEPS: i32 = 10;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum SliderDirection {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Clone)]
pub struct Slider {
    pub(crate) inner: Rc<RefCell<SliderInner>>,
}

/// Holds a non-owning reference to a [`Slider`] element.
#[derive(Clone, Debug)]
pub struct WeakSlider {
    inner: Weak<RefCell<SliderInner>>,
}

impl WeakSlider {
    /// Attempts to upgrade to a [`Slider`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<Slider> {
        self.inner.upgrade().map(|inner| Slider { inner })
    }
}

#[derive(Clone)]
pub(crate) struct SliderInner {
    element_data: ElementData,

    step: f64,
    min: f64,
    max: f64,
    direction: SliderDirection,
    value: f64,
    value_text: Option<fn(f64, f64) -> String>,
    dragging: bool,

    // Thumb
    thumb_size: f64,
    thumb_background_brush: Option<Brush>,
    thumb_border_radius: Option<[(f32, f32); 4]>,

    // Track
    track_background_brush: Option<Brush>,
    track_border_radius: Option<[(f32, f32); 4]>,
}

impl Slider {
    /// Creates a new [`WeakSlider`] reference to this element.
    pub fn downgrade(&self) -> WeakSlider {
        WeakSlider {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn new(thumb_size: f32) -> Self {
        Self {
            inner: SliderInner::new(thumb_size),
        }
    }

    pub fn set_value(&self, value: f64) {
        self.inner.borrow_mut().set_value(value);
    }

    pub fn get_value(&self) -> f64 {
        self.inner.borrow().get_value()
    }

    pub fn set_accessibility_value_text_formatter(&self, formatter: fn(f64, f64) -> String) {
        let mut slider = self.inner.borrow_mut();
        slider.value_text = Some(formatter);
        slider.update_accessibility_range();
    }

    pub fn get_accessibility_value_text_formatter(&self) -> Option<fn(f64, f64) -> String> {
        self.inner.borrow().value_text
    }

    pub fn clear_accessibility_value_text_formatter(&self) {
        let mut slider = self.inner.borrow_mut();
        slider.value_text = None;
        slider.update_accessibility_range();
    }

    pub(crate) fn set_media_duration(&self, duration: f64) {
        let mut slider = self.inner.borrow_mut();
        let data = &slider.element_data;
        if let Some(key) = data.access_key
            && let Some(mut node) = data.access_tree.get_node_mut(key)
        {
            node.set_description(format!("Total time: {}", super::time_label(duration)));
        }
        slider.set_max(duration);
    }

    pub(crate) fn set_playback_position(&self, position: f64) {
        let mut slider = self.inner.borrow_mut();
        let position = position.clamp(slider.min, slider.max);
        if !position.is_finite() || position == slider.value {
            return;
        }
        slider.value = position;
        let data = &slider.element_data;
        if let Some(key) = data.access_key
            && let Some(mut node) = data.access_tree.get_node_mut(key)
        {
            // Updating the retained node directly keeps playback ticks silent.
            node.set_range_value_with_text(slider.range(), slider.formatted_value());
        }
        slider.request_window_redraw();
    }

    pub fn set_step(&self, value: f64) {
        self.inner.borrow_mut().set_step(value);
    }

    pub fn get_step(&self) -> f64 {
        self.inner.borrow().get_step()
    }

    pub fn set_min(&self, min: f64) {
        self.inner.borrow_mut().set_min(min);
    }

    pub fn get_min(&self) -> f64 {
        self.inner.borrow().get_min()
    }

    pub fn set_max(&self, max: f64) {
        self.inner.borrow_mut().set_max(max);
    }

    pub fn get_max(&self) -> f64 {
        self.inner.borrow().get_max()
    }

    pub fn set_direction(&self, direction: SliderDirection) {
        self.inner.borrow_mut().set_direction(direction);
    }

    pub fn get_direction(&self) -> SliderDirection {
        self.inner.borrow().get_direction()
    }

    pub fn set_thumb_size(&self, thumb_size: f64) {
        self.inner.borrow_mut().set_thumb_size(thumb_size);
    }

    pub fn get_thumb_size(&self) -> f64 {
        self.inner.borrow().get_thumb_size()
    }

    pub fn set_thumb_color(&self, thumb_background_color: Brush) {
        self.inner.borrow_mut().set_thumb_color(thumb_background_color);
    }

    pub fn get_thumb_brush(&self) -> Brush {
        self.inner.borrow().get_thumb_brush()
    }

    pub fn set_thumb_border_radius(&self, top: (f32, f32), right: (f32, f32), bottom: (f32, f32), left: (f32, f32)) {
        self.inner
            .borrow_mut()
            .set_thumb_border_radius(top, right, bottom, left);
    }

    pub fn get_thumb_border_radius(&self) -> Option<[(f32, f32); 4]> {
        self.inner.borrow().get_thumb_border_radius()
    }

    pub fn set_track_color(&self, track_background_color: Color) {
        self.inner
            .borrow_mut()
            .set_track_brush(Brush::Color(track_background_color));
    }

    pub fn set_track_gradient(&self, track_background_gradient: Gradient) {
        self.inner
            .borrow_mut()
            .set_track_brush(Brush::Gradient(track_background_gradient));
    }

    pub fn get_track_brush(&self) -> Option<Brush> {
        self.inner.borrow().get_track_brush()
    }

    pub fn set_track_border_radius(&self, top: (f32, f32), right: (f32, f32), bottom: (f32, f32), left: (f32, f32)) {
        self.inner
            .borrow_mut()
            .set_track_border_radius(top, right, bottom, left);
    }

    pub fn get_track_border_radius(&self) -> Option<[(f32, f32); 4]> {
        self.inner.borrow().get_track_border_radius()
    }
}

impl SliderInner {
    pub fn new(thumb_size: f32) -> Rc<RefCell<Self>> {
        let me = Rc::new_cyclic(|me: &Weak<RefCell<Self>>| {
            RefCell::new(Self {
                element_data: ElementData::new(me.clone(), false),
                step: 1.0,
                min: 0.0,
                max: 100.0,
                direction: Default::default(),
                value: 0.0,
                value_text: None,
                dragging: false,
                thumb_size: thumb_size as f64,
                thumb_background_brush: None,
                thumb_border_radius: None,
                track_background_brush: None,
                track_border_radius: None,
            })
        });

        me.borrow_mut().element_data.create_layout_node(None);
        me.borrow_mut().element_data.set_accessibility_role(issho::Role::Slider);
        me.borrow().update_accessibility_range();

        me.borrow_mut()
            .set_background_brush(Brush::Color(palette::css::LIGHT_GRAY));
        me.borrow_mut().element_data.style.background_role = Some(ColorRole::SecondaryContainer);
        let border_radius = 25.0;
        me.borrow_mut().set_border_radius(
            (border_radius, border_radius),
            (border_radius, border_radius),
            (border_radius, border_radius),
            (border_radius, border_radius),
        );
        if me.borrow_mut().direction == SliderDirection::Horizontal {
            me.borrow_mut().set_width(Unit::Px(140.0));
            me.borrow_mut().set_height(Unit::Px(10.0));
        } else {
            me.borrow_mut().set_height(Unit::Px(140.0));
            me.borrow_mut().set_width(Unit::Px(10.0));
        }

        // TODO: FIX
        /* {
            let mut gummy_tree = self.element_data.gummy_tree.borrow_mut();
            let node_id = gummy_tree.new_leaf(me.borrow().style().to_gummy_style());
            me.borrow_mut().element_data.layout_item.gummy_node_id = Some(node_id);
        });

        ELEMENTS.with_borrow_mut(|elements| {
            elements.insert(me.borrow().deref());
        });*/

        me
    }

    pub fn set_value(&mut self, value: f64) {
        if value.is_nan() {
            return;
        }
        self.value = value.clamp(self.min, self.max);
        // A bound can change without moving the thumb.
        self.update_accessibility_range();
        self.request_window_redraw();
    }

    fn range(&self) -> RangeValue {
        RangeValue {
            value: self.value,
            minimum: self.min,
            maximum: self.max,
            small_change: self.get_step(),
            large_change: self.get_step() * f64::from(PAGE_STEPS),
            read_only: false,
        }
    }

    fn formatted_value(&self) -> Option<String> {
        self.value_text.map(|format| format(self.value, self.max))
    }

    fn update_accessibility_range(&self) {
        if let Some(key) = self.element_data.access_key {
            self.element_data
                .access_tree
                .set_range_value_with_text(key, self.range(), self.formatted_value());
        }
    }

    fn update_value_from_event(&mut self, value: f64) {
        let value = value.clamp(self.min, self.max);
        if value.is_finite() && value != self.value {
            self.set_value(value);
            let target = self.element_data.me.upgrade().unwrap();
            queue_event(EventKind::SliderValueChanged(SliderValueChangedEvent::new(
                DynElement::new(target),
                self.value,
            )));
        }
    }

    pub fn get_value(&self) -> f64 {
        self.value
    }

    /// Set the slider step value. Defaults to 1.
    pub fn set_step(&mut self, value: f64) {
        if value > 0.0 && (value * f64::from(PAGE_STEPS)).is_finite() {
            self.step = value;
            self.update_accessibility_range();
        }
    }

    pub fn get_step(&self) -> f64 {
        self.step
    }

    /// Set the minimum slider value. Defaults to 0.
    pub fn set_min(&mut self, min: f64) {
        if !min.is_finite() {
            return;
        }
        self.min = min;
        self.set_value(self.value);
    }

    pub fn get_min(&self) -> f64 {
        self.min
    }

    /// Set the max slider value. Defaults to 100.
    pub fn set_max(&mut self, max: f64) {
        if !max.is_finite() {
            return;
        }
        self.max = max;
        self.set_value(self.value);
    }

    pub fn get_max(&self) -> f64 {
        self.max
    }

    /// Set the slider direction.
    pub fn set_direction(&mut self, direction: SliderDirection) {
        self.direction = direction;
        self.request_window_redraw();
    }

    pub fn get_direction(&self) -> SliderDirection {
        self.direction
    }

    pub fn set_thumb_size(&mut self, thumb_size: f64) {
        self.thumb_size = thumb_size;
        self.request_window_redraw();
    }

    pub fn get_thumb_size(&self) -> f64 {
        self.thumb_size
    }

    pub fn set_thumb_color(&mut self, thumb_background_brush: Brush) {
        self.thumb_background_brush = Some(thumb_background_brush);
        self.request_window_redraw();
    }

    pub fn get_thumb_brush(&self) -> Brush {
        self.thumb_background_brush.clone()
            .unwrap_or_else(|| Brush::Color(ColorRole::Primary.resolve_or(Color::BLACK)))
    }

    pub fn set_thumb_border_radius(
        &mut self,
        top: (f32, f32),
        right: (f32, f32),
        bottom: (f32, f32),
        left: (f32, f32),
    ) {
        self.thumb_border_radius = Some([top, right, bottom, left]);
        self.request_window_redraw();
    }

    pub fn get_thumb_border_radius(&self) -> Option<[(f32, f32); 4]> {
        self.thumb_border_radius
    }

    pub fn set_track_brush(&mut self, track_background_brush: Brush) {
        self.track_background_brush = Some(track_background_brush);
        self.request_window_redraw();
    }

    pub fn get_track_brush(&self) -> Option<Brush> {
        Some(self.track_background_brush.clone()
            .unwrap_or_else(|| Brush::Color(ColorRole::Primary.resolve_or(palette::css::DODGER_BLUE))))
    }

    pub fn set_track_border_radius(
        &mut self,
        top: (f32, f32),
        right: (f32, f32),
        bottom: (f32, f32),
        left: (f32, f32),
    ) {
        self.track_border_radius = Some([top, right, bottom, left]);
        self.request_window_redraw();
    }

    pub fn get_track_border_radius(&self) -> Option<[(f32, f32); 4]> {
        self.track_border_radius
    }
}

impl Element for Slider {}

impl Drop for SliderInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl AsElement for Slider {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for SliderInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl ElementInternals for SliderInner {
    fn deep_clone(&self) -> DynElement {
        DynElement::new(clone_element::<Self, _>(self, |_, _| None))
    }

    fn apply_layout(
        &mut self,
        gummy_tree: &mut GummyTree,
        z_index: &mut u32,
        _text_context: &mut TextContext,
        scale_factor: f64,
    ) {
        let node = self.element_data.layout.gummy_node_id.unwrap();
        let layout = gummy_tree.get_layout(node);
        let has_new_layout = gummy_tree.has_new_layout(node);

        self.element_data.layout.has_new_layout = has_new_layout;

        if has_new_layout {
            self.resolve_box(layout, z_index);
            self.apply_borders(scale_factor);
            gummy_tree.mark_seen(node);
        }
    }

    fn draw(
        &mut self,
        render_list: &mut RenderList,
        _resource_manager: Arc<ResourceManager>,
        _scale_factor: f64,
        _text_context: &mut TextContext,
    ) {
        if !self.is_visible() {
            return;
        }

        self.maybe_start_overlay(render_list);

        self.add_hit_testable(render_list, true, _scale_factor);

        self.draw_borders(render_list, _scale_factor);
        self.draw_track(render_list, _scale_factor);
        self.draw_thumb(render_list, _scale_factor);

        self.maybe_end_overlay(render_list);
    }

    fn add_hit_testable(&mut self, render_list: &mut RenderList, hit_testable: bool, scale_factor: f64) {
        if !hit_testable {
            return;
        }

        let track = self.element_data.layout.local_box().border_rectangle();
        let thumb = self.local_thumb_rect(self.value);
        let left = track.left().min(thumb.left());
        let top = track.top().min(thumb.top());
        let right = track.right().max(thumb.right());
        let bottom = track.bottom().max(thumb.bottom());
        let bounds = Rectangle::new(
            left,
            top,
            NonNegativeF32::new(right - left).unwrap(),
            NonNegativeF32::new(bottom - top).unwrap(),
        );
        render_list.push_hit_testable(self.element_data.internal_id, bounds.scale(scale_factor));
    }

    fn on_access_event(&mut self, event: AccessEvent) -> Result<(), IsshoError> {
        if let AccessEvent::SetRangeValue(value) = event
            && (self.min..=self.max).contains(&value)
        {
            self.update_value_from_event(value);
            return Ok(());
        }
        self.element_data.on_access_event(event)
    }

    fn on_event(&mut self, event: &mut EventKind, _text_context: &mut TextContext) {
        match event {
            EventKind::KeyDown(key) | EventKind::KeyUp(key) => {
                if key.state != ElementState::Pressed || !self.is_focused() {
                    return;
                }

                // Assistive input and the numeric keypad can send navigation
                // keys without the corresponding physical arrow key code.
                let new_value = match key.key {
                    Key::Named(NamedKey::ArrowUp | NamedKey::ArrowRight) => Some(self.compute_step(1, self.value)),
                    Key::Named(NamedKey::ArrowDown | NamedKey::ArrowLeft) => Some(self.compute_step(-1, self.value)),
                    Key::Named(NamedKey::Home) => Some(self.min),
                    Key::Named(NamedKey::End) => Some(self.max),
                    Key::Named(NamedKey::PageUp) => Some(self.compute_step(PAGE_STEPS, self.value)),
                    Key::Named(NamedKey::PageDown) => Some(self.compute_step(-PAGE_STEPS, self.value)),
                    _ => None,
                };

                if let Some(new_value) = new_value {
                    self.update_value_from_event(new_value);
                    key.stop_propagation();
                    key.prevent_default();
                }
            }
            EventKind::PointerUp(button) if button.button == Some(PointerButton::Left) && self.dragging => {
                self.focus();
                self.dragging = false;
                self.release_pointer_capture(button.pointer_id);

                let value = self.compute_slider_value(&button.state.logical_point());
                self.update_value_from_event(value);
            }
            EventKind::PointerDown(button) if button.button == Some(PointerButton::Left) => {
                self.dragging = true;
                self.set_pointer_capture(button.pointer_id);

                let value = self.compute_slider_value(&button.state.logical_point());
                self.update_value_from_event(value);
            }
            EventKind::PointerMoved(pointer_update) => {
                if !self.dragging {
                    return;
                }

                let value = self.compute_slider_value(&pointer_update.current.logical_point());
                self.update_value_from_event(value);
            }
            _ => {}
        }

        //println!("Slider Value: {}", self.value);
    }

    fn in_bounds(&self, point: Point) -> bool {
        let element_data = &self.element_data;
        let rect = element_data.layout.world_box().border_rectangle();

        let thumb_rect = self.thumb_rect(self.get_value());

        let contains = thumb_rect.contains(&point) || rect.contains(&point);
        contains && element_data.layout.clip_bounds.is_none_or(|clip| clip.contains(&point))
    }
}
