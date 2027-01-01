pub use component::{Component, IntoElement};
#[cfg(feature = "code_highlighting")]
pub use constructors::code_editor;
pub use constructors::{
    audio, button, calendar, checkbox, checkbox_group, collapsible, collapsible_title, column, container, dropdown,
    dropdown_item, h1, h2, h3, h4, h5, h6, image, menu, menu_bar, menu_bar_item, menu_item, menu_separator, radio,
    radio_group, resizable, resizable_handle, resizable_panel, row, slider, text, text_area, text_input, tiny_vg,
    video, window,
};
pub use element::ElementBuilder;
pub use elements::{
    AudioBuilder, CalendarBuilder, CollapsibleBuilder, DropdownBuilder, ImageBuilder, MenuItemBuilder, RadioBuilder,
    ResizableBuilder, ResizableHandleBuilder, ResizablePanelBuilder, SliderBuilder, TextAreaBuilder, TextBuilder,
    TextInputBuilder, TinyVgBuilder, VideoBuilder,
};

use craft::elements::{Element, Menu};

mod component;
mod constructors;
mod element;
mod elements;

pub struct Builder<E: Element> {
    element: E,
}

impl<E: Element> Builder<E> {
    pub fn new(element: E) -> Self {
        Self { element }
    }

    pub fn build(self) -> E {
        self.element
    }
}

impl<E: Element> From<E> for Builder<E> {
    fn from(element: E) -> Self {
        Self::new(element)
    }
}

impl From<Builder<Menu>> for Option<Menu> {
    fn from(menu: Builder<Menu>) -> Self {
        Some(menu.build())
    }
}

pub trait IntoBuilder: Element {
    fn builder(self) -> Builder<Self> {
        Builder::new(self)
    }
}

impl<E: Element> IntoBuilder for E {}

impl<E: Element> ElementBuilder for Builder<E> {
    type Element = E;

    fn element(&self) -> &E {
        &self.element
    }
}

impl<E: Element> ElementBuilder for E {
    type Element = E;

    fn element(&self) -> &E {
        self
    }
}

impl<E: Element> craft::elements::AsElement for Builder<E> {
    fn with<R>(&self, callback: impl FnOnce(&dyn craft::elements::ElementInternals) -> R) -> R {
        self.element.with(callback)
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn craft::elements::ElementInternals) -> R) -> R {
        self.element.with_mut(callback)
    }
}
