use craft::elements::{
    AsElement, Audio, Calendar, Collapsible, Dropdown, Element, Image, MenuItem, Radio, Resizable, ResizableDirection,
    ResizableHandle, ResizablePanel, Slider, SliderDirection, Text, TextArea, TextInput, TinyVg, Video,
};
use craft::events::{CalendarDateSelectedEvent, Shortcut};
use craft::style::Unit;
use craft::text::RangedStyles;
use craft::{Brush, Color, Gradient, ResourceId};

use crate::{ElementBuilder, IntoElement};
use crate::component::event_handler;

pub trait TextBuilder: ElementBuilder<Element = Text> {
    fn heading_level(self, level: u8) -> Self {
        self.element().set_heading_level(level);
        self
    }

    /// Set whether the text is selectable.
    fn selectable(self, selectable: bool) -> Self {
        self.element().set_selectable(selectable);
        self
    }
    /// Set the content of the text. Layout and render will happen during the next frame.
    fn text(self, text: &str) -> Self {
        self.element().set_text(text);
        self
    }
}
impl<B: ElementBuilder<Element = Text>> TextBuilder for B {}

pub trait TextAreaBuilder: ElementBuilder<Element = TextArea> {
    fn disabled(self, disabled: bool) -> Self {
        self.element().set_disabled(disabled);
        self
    }
    fn text(self, text: &str) -> Self {
        self.element().set_text(text);
        self
    }
    fn ranged_styles(self, ranged_styles: RangedStyles) -> Self {
        self.element().set_ranged_styles(ranged_styles);
        self
    }
}
impl<B: ElementBuilder<Element = TextArea>> TextAreaBuilder for B {}

pub trait TextInputBuilder: ElementBuilder<Element = TextInput> {
    fn disabled(self, disabled: bool) -> Self {
        self.element().set_disabled(disabled);
        self
    }
    fn text(self, text: &str) -> Self {
        self.element().set_text(text);
        self
    }
    fn ranged_styles(self, ranged_styles: RangedStyles) -> Self {
        self.element().set_ranged_styles(ranged_styles);
        self
    }
}
impl<B: ElementBuilder<Element = TextInput>> TextInputBuilder for B {}

pub trait MenuItemBuilder: ElementBuilder<Element = MenuItem> {
    fn icon(self, icon: impl AsElement) -> Self {
        self.element().set_icon(icon);
        self
    }

    fn shortcut(self, shortcut: Shortcut) -> Self {
        self.element().set_shortcut(shortcut);
        self
    }
}
impl<B: ElementBuilder<Element = MenuItem>> MenuItemBuilder for B {}

pub trait ResizableBuilder: ElementBuilder<Element = Resizable> {
    fn direction(self, direction: ResizableDirection) -> Self {
        self.element().set_direction(direction);
        self
    }
}
impl<B: ElementBuilder<Element = Resizable>> ResizableBuilder for B {}

pub trait ResizableHandleBuilder: ElementBuilder<Element = ResizableHandle> {
    fn grip(self, visible: bool) -> Self {
        self.element().set_grip(visible);
        self
    }
}
impl<B: ElementBuilder<Element = ResizableHandle>> ResizableHandleBuilder for B {}

pub trait ResizablePanelBuilder: ElementBuilder<Element = ResizablePanel> {
    fn default_size(self, size: Unit) -> Self {
        self.element().set_default_size(size);
        self
    }
}
impl<B: ElementBuilder<Element = ResizablePanel>> ResizablePanelBuilder for B {}

pub trait SliderBuilder: ElementBuilder<Element = Slider> {
    fn accessibility_value_text_formatter(self, formatter: fn(f64, f64) -> String) -> Self {
        self.element().set_accessibility_value_text_formatter(formatter);
        self
    }

    fn value(self, value: f64) -> Self {
        self.element().set_value(value);
        self
    }
    fn step(self, value: f64) -> Self {
        self.element().set_step(value);
        self
    }
    fn min(self, min: f64) -> Self {
        self.element().set_min(min);
        self
    }
    fn max(self, max: f64) -> Self {
        self.element().set_max(max);
        self
    }
    fn direction(self, direction: SliderDirection) -> Self {
        self.element().set_direction(direction);
        self
    }
    fn thumb_size(self, thumb_size: f64) -> Self {
        self.element().set_thumb_size(thumb_size);
        self
    }
    fn thumb_color(self, thumb_background_color: Brush) -> Self {
        self.element().set_thumb_color(thumb_background_color);
        self
    }
    fn thumb_border_radius(self, top: (f32, f32), right: (f32, f32), bottom: (f32, f32), left: (f32, f32)) -> Self {
        self.element().set_thumb_border_radius(top, right, bottom, left);
        self
    }
    fn track_color(self, track_background_color: Color) -> Self {
        self.element().set_track_color(track_background_color);
        self
    }
    fn track_gradient(self, track_background_gradient: Gradient) -> Self {
        self.element().set_track_gradient(track_background_gradient);
        self
    }
    fn track_border_radius(self, top: (f32, f32), right: (f32, f32), bottom: (f32, f32), left: (f32, f32)) -> Self {
        self.element().set_track_border_radius(top, right, bottom, left);
        self
    }
}
impl<B: ElementBuilder<Element = Slider>> SliderBuilder for B {}

pub trait ImageBuilder: ElementBuilder<Element = Image> {
    fn decorative(self, decorative: bool) -> Self {
        self.element().set_decorative(decorative);
        self
    }

    fn resource_id(self, resource_id: ResourceId) -> Self {
        self.element().set_resource(resource_id);
        self
    }
}
impl<B: ElementBuilder<Element = Image>> ImageBuilder for B {}

pub trait TinyVgBuilder: ElementBuilder<Element = TinyVg> {
    fn decorative(self, decorative: bool) -> Self {
        self.element().set_decorative(decorative);
        self
    }

    fn resource_id(self, resource_id: ResourceId) -> Self {
        self.element().set_resource_id(resource_id);
        self
    }
}
impl<B: ElementBuilder<Element = TinyVg>> TinyVgBuilder for B {}

pub trait DropdownBuilder: ElementBuilder<Element = Dropdown> {
    fn selected_item(self, index: usize) -> Self {
        self.element().set_selected_item(index);
        self
    }
}
impl<B: ElementBuilder<Element = Dropdown>> DropdownBuilder for B {}

pub trait CollapsibleBuilder: ElementBuilder<Element = Collapsible> {
    /// Sets whether the content is expanded without emitting a toggle event.
    fn expanded(self, expanded: bool) -> Self {
        self.element().set_collapsed(!expanded);
        self
    }

    /// Push the content of a Collapsible.
    fn content<Root: AsElement, const IS_COMPONENT: bool>(self, child: impl IntoElement<Root, IS_COMPONENT>) -> Self {
        let child = child.into_element();
        self.element().push_child(&child);
        self.element().set_content_child(&child);
        self
    }
}
impl<B: ElementBuilder<Element = Collapsible>> CollapsibleBuilder for B {}

pub trait CalendarBuilder: ElementBuilder<Element = Calendar> {
    fn on_date_selected<Message: 'static>(self, handler: impl Fn(&mut CalendarDateSelectedEvent) -> Message + 'static) -> Self {
        self.element().add_date_selected_listener(event_handler(handler));
        self
    }
    fn start_year(self, year: i32) -> Self {
        self.element().set_start_year(year);
        self
    }
    fn end_year(self, year: i32) -> Self {
        self.element().set_end_year(year);
        self
    }
}
impl<B: ElementBuilder<Element = Calendar>> CalendarBuilder for B {}

pub trait AudioBuilder: ElementBuilder<Element = Audio> {
    fn controls(self, controls: bool) -> Self {
        self.element().set_controls(controls);
        self
    }
}
impl<B: ElementBuilder<Element = Audio>> AudioBuilder for B {}

pub trait VideoBuilder: ElementBuilder<Element = Video> {
    fn controls(self, controls: bool) -> Self {
        self.element().set_controls(controls);
        self
    }
}
impl<B: ElementBuilder<Element = Video>> VideoBuilder for B {}

pub trait RadioBuilder: ElementBuilder<Element = Radio> {
    fn hide_radio(self) -> Self {
        self.element().set_hide_radio(true);
        self
    }
}
impl<B: ElementBuilder<Element = Radio>> RadioBuilder for B {}
