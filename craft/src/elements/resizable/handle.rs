use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use issho::{AccessEvent, IsshoError, RangeValue, Role};
use peniko::kurbo::Rect;
use winit::cursor::CursorIcon;

use craft_renderer::RenderList;
use craft_resource_manager::ResourceManager;

use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_leaf_layout, default_on_removed_from_window};
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementData as _, ElementInternals};
use crate::events::{Event, EventKind, Key, NamedKey, PointerButton, PointerId};
use crate::geometry::{Circle, Point, Shape};
use crate::layout::GummyTree;
use crate::style::AlignSelf;
use crate::text::text_context::TextContext;
use crate::theme::ColorRole;
use crate::{Brush, NonNegativeF32, px, rgb};

use super::panel::ResizablePanelInner;
use super::{ResizableDirection, ResizableInner};

const HIT_SLOP: f32 = 6.0;

#[derive(Clone)]
pub struct ResizableHandle {
    inner: Rc<RefCell<ResizableHandleInner>>,
}

#[derive(Clone, Debug)]
pub struct WeakResizableHandle {
    inner: Weak<RefCell<ResizableHandleInner>>,
}

impl WeakResizableHandle {
    pub fn upgrade(&self) -> Option<ResizableHandle> {
        self.inner.upgrade().map(|inner| ResizableHandle { inner })
    }
}

#[derive(Clone)]
pub(super) struct ResizableHandleInner {
    data: ElementData,
    grip: bool,
    direction: ResizableDirection,
    /// The sum of the size of the adjacent panels.
    total: f64,
    /// Stores the min, max, value, and change increments for the handle.
    range: RangeValue,
    /// Current drag information.
    drag: Option<Drag>,
}

#[derive(Clone, Copy)]
struct Drag {
    pointer: PointerId,
    start: f64,
    value: f64,
}

impl Default for ResizableHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl ResizableHandle {
    pub fn new() -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<ResizableHandleInner>>| {
            let mut data = ElementData::new(me.clone(), false);
            data.style.set_flex_basis(px(1));
            data.style.set_flex_shrink(0.0);
            data.style.set_align_self(AlignSelf::Stretch);
            data.create_layout_node(None);
            data.set_accessibility_role(Role::Separator);
            data.set_accessibility_label("Resize panels");
            if let Some(key) = data.access_key
                && let Some(mut node) = data.access_tree.get_node_mut(key)
            {
                node.set_keyboard_focusable(Some(true));
            }
            RefCell::new(ResizableHandleInner {
                data,
                grip: false,
                direction: ResizableDirection::default(),
                total: 0.0,
                range: RangeValue {
                    value: 50.0,
                    minimum: 0.0,
                    maximum: 100.0,
                    small_change: 1.0,
                    large_change: 10.0,
                    read_only: false,
                },
                drag: None,
            })
        });
        Self { inner }
    }

    pub fn with_grip() -> Self {
        let handle = Self::new();
        handle.set_grip(true);
        handle
    }

    pub fn set_grip(&self, visible: bool) {
        let mut handle = self.inner.borrow_mut();
        handle.grip = visible;
        handle.request_window_redraw();
    }

    pub fn downgrade(&self) -> WeakResizableHandle {
        WeakResizableHandle {
            inner: Rc::downgrade(&self.inner),
        }
    }
}

impl Element for ResizableHandle {}

impl AsElement for ResizableHandle {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl Drop for ResizableHandleInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl crate::elements::ElementData for ResizableHandleInner {
    fn element_data(&self) -> &ElementData {
        &self.data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.data
    }
}

impl ResizableHandleInner {
    fn horizontal(&self) -> bool {
        self.direction == ResizableDirection::Horizontal
    }

    fn coordinate(&self, point: Point) -> f64 {
        if self.horizontal() { point.x } else { point.y }
    }

    fn panel_length(&self, child: &DynElement) -> Option<f32> {
        child.with(|element| {
            let panel = (element as &dyn Any).downcast_ref::<ResizablePanelInner>()?;
            panel.is_visible().then(|| panel.content_length(self.direction))
        })
    }

    /// Update the range based on the two adjacent panels.
    pub(super) fn update_range(&mut self, group: &ResizableInner, index: usize) {
        if self.direction != group.direction {
            self.direction = group.direction;
            self.drag = None;
        }
        let children = group.get_children();
        self.total = 0.0;
        if index == 0 || index + 1 >= children.len() {
            return;
        }
        let Some(a) = self.panel_length(&children[index - 1]) else {
            return;
        };
        let Some(b) = self.panel_length(&children[index + 1]) else {
            return;
        };
        let total = a + b;
        if total <= 0.0 {
            return;
        }
        self.total = f64::from(total);
        self.range.value = 100.0 * f64::from(a) / self.total;
        if let Some(key) = self.data.access_key {
            self.data.access_tree.set_range_value(key, self.range);
        }
    }

    /// Resize two adjacent panels so that the divider lies at the given percentage.
    fn resize(&mut self, value: f64) {
        if self.total <= 0.0 || !value.is_finite() {
            return;
        }
        let value = value.clamp(self.range.minimum, self.range.maximum);
        if value == self.range.value {
            return;
        }
        let Some(parent) = self.parent() else { return };
        let group = parent.borrow();
        let children = group.get_children();
        let me = self.to_dyn_element();
        let Some([before, _, after]) = children.windows(3).find(|items| items[1] == me) else {
            return;
        };

        let siblings = children.iter().filter(|child| *child != &me);
        let mut total = 0.0;
        let mut count = 0;
        for child in siblings.clone() {
            if let Some(length) = self.panel_length(child) {
                total += length;
                count += 1;
            } else if child == before || child == after {
                return;
            }
        }
        if total <= 0.0 {
            return;
        }
        let average = total / count as f32;
        let first = (self.total * value / 100.0) as f32;
        for child in siblings {
            let requested = if child == before {
                Some(first)
            } else if child == after {
                Some(self.total as f32 - first)
            } else {
                None
            };
            child.with_mut(|element| {
                if let Some(panel) = (element as &mut dyn Any).downcast_mut::<ResizablePanelInner>()
                    && panel.is_visible()
                {
                    panel.resize(self.direction, requested, average);
                }
            });
        }
    }

    fn drag_to(&mut self, drag: Drag, point: Point) {
        let delta = self.coordinate(point) - drag.start;
        self.resize(drag.value + 100.0 * delta / self.total);
    }

    fn cursor(&self, icon: CursorIcon) {
        if let Some(window) = self.data.window.as_ref().and_then(Weak::upgrade)
            && let Some(window) = window.borrow().winit_window()
        {
            window.set_cursor(icon.into());
        }
    }
}

impl ElementInternals for ResizableHandleInner {
    fn deep_clone(&self) -> DynElement {
        let cloned = clone_element::<Self, _>(self, |_, _| None);
        cloned.borrow_mut().drag = None;
        DynElement::new(cloned)
    }

    fn on_removed_from_window(&mut self) {
        self.drag = None;
        self.total = 0.0;
        default_on_removed_from_window(self);
    }

    fn apply_layout(&mut self, tree: &mut GummyTree, order: &mut u32, _: &mut TextContext, scale: f64) {
        apply_generic_leaf_layout(self, tree, order, scale);
    }

    fn in_bounds(&self, point: Point) -> bool {
        let layout = &self.data.layout;
        layout.world_box().border_rectangle().expand(HIT_SLOP).contains(&point)
            && layout.clip_bounds.is_none_or(|clip| clip.contains(&point))
    }

    fn draw(&mut self, list: &mut RenderList, _: Arc<ResourceManager>, scale: f64, _: &mut TextContext) {
        if !self.is_visible() {
            return;
        }
        let line = self.computed_box().border_rectangle();
        list.push_hit_testable(self.id(), line.expand(HIT_SLOP).scale(scale));
        self.draw_borders(list, scale);
        let active = self.drag.is_some() || self.is_focused();
        let color = if active {
            ColorRole::Primary.resolve_or(rgb(37, 99, 235))
        } else {
            ColorRole::OutlineVariant.resolve_or(rgb(212, 212, 216))
        };
        list.draw_rect(line.scale(scale), Brush::Color(color));
        if self.grip {
            let center = line.to_kurbo().center();
            let horizontal = self.horizontal();
            let size = if horizontal { (12.0, 20.0) } else { (20.0, 12.0) };
            let grip = Rect::from_center_size(center, size).scale_from_origin(scale);
            list.fill_bez_path(grip.to_rounded_rect(3.0 * scale).to_path(0.1), Brush::Color(color));
            let dots = if active {
                ColorRole::OnPrimary.resolve_or(rgb(255, 255, 255))
            } else {
                ColorRole::OnSurfaceVariant.resolve_or(rgb(63, 63, 70))
            };
            for x in [-2.0, 2.0] {
                for y in [-4.0, 0.0, 4.0] {
                    let (dx, dy) = if horizontal { (x, y) } else { (y, x) };
                    let dot = Circle::new(
                        center.x as f32 + dx,
                        center.y as f32 + dy,
                        NonNegativeF32::new(1.0).unwrap(),
                    );
                    list.draw_circle(dot.scale(scale), Brush::Color(dots));
                }
            }
        }
    }

    fn on_event(&mut self, event: &mut EventKind, _: &mut TextContext) {
        match event {
            EventKind::PointerEnter(_) => self.cursor(if self.horizontal() {
                CursorIcon::ColResize
            } else {
                CursorIcon::RowResize
            }),
            EventKind::PointerLeave(_) => self.cursor(CursorIcon::Default),
            EventKind::PointerDown(button)
                if button.button == Some(PointerButton::Left) && self.total > 0.0 && self.drag.is_none() =>
            {
                self.focus();
                self.set_pointer_capture(button.pointer_id);
                self.drag = Some(Drag {
                    pointer: button.pointer_id,
                    start: self.coordinate(button.position),
                    value: self.range.value,
                });
                button.stop_propagation();
            }
            EventKind::PointerMoved(moved) => {
                if let Some(drag) = self.drag
                    && moved.pointer_id == drag.pointer
                {
                    self.drag_to(drag, moved.current.logical_point());
                    moved.stop_propagation();
                }
            }
            EventKind::PointerUp(button) if button.button == Some(PointerButton::Left) => {
                if let Some(drag) = self.drag
                    && button.pointer_id == drag.pointer
                {
                    self.drag_to(drag, button.position);
                    self.drag = None;
                    self.release_pointer_capture(button.pointer_id);
                    button.stop_propagation();
                }
            }
            EventKind::LostPointerCapture(capture)
                if self.drag.is_some_and(|drag| drag.pointer == capture.pointer_id) =>
            {
                self.drag = None;
            }
            EventKind::KeyDown(key) if self.is_focused() => {
                let step = if key.modifiers.shift_key() {
                    self.range.large_change
                } else {
                    self.range.small_change
                };
                let value = match (&key.key, self.horizontal()) {
                    (Key::Named(NamedKey::ArrowLeft), true) | (Key::Named(NamedKey::ArrowUp), false) => {
                        self.range.value - step
                    }
                    (Key::Named(NamedKey::ArrowRight), true) | (Key::Named(NamedKey::ArrowDown), false) => {
                        self.range.value + step
                    }
                    (Key::Named(NamedKey::Home), _) => self.range.minimum,
                    (Key::Named(NamedKey::End), _) => self.range.maximum,
                    _ => return,
                };
                self.resize(value);
                key.stop_propagation();
                key.prevent_default();
            }
            _ => {}
        }
    }

    fn on_access_event(&mut self, event: AccessEvent) -> Result<(), IsshoError> {
        if let AccessEvent::SetRangeValue(value) = event {
            self.resize(value);
            return Ok(());
        }
        self.data.on_access_event(event)
    }
}
