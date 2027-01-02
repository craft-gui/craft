pub(super) use theming::ThemingDemo;

use craft::elements::{AsElement, Container, Text};
use craft::style::Overflow;
use craft::{pct, px};
use craft_builder::{Component, ElementBuilder};

mod animations;
mod async_weather;
mod audio;
mod box_shadows;
mod calendar;
mod checkboxes;
mod collapsible;
mod context_menu;
mod dropdown;
mod gradients;
mod image;
mod menu_bar;
mod multiple_windows;
mod overlay;
mod radio_buttons;
mod resizable;
mod scrollable;
mod sliders;
mod text;
mod text_input;
mod theming;
mod tinyvg;
mod variable_fonts;
mod video;

pub(super) struct GalleryExample {
    pub(super) label: &'static str,
    pub(super) section: Container,
}

impl GalleryExample {
    pub(super) fn new<Root: AsElement>(label: &'static str, component: impl Component<Root>) -> Self {
        Self::section(label, component.mount())
    }

    fn titled<Root: AsElement>(label: &'static str, component: impl Component<Root>) -> Self {
        let content = Container::column().row_gap(px(12)).push(title(label)).push(component);

        Self::section(label, content)
    }

    fn section(label: &'static str, child: impl AsElement) -> Self {
        let section = Container::column()
            .flex_grow(1.0)
            .width(pct(100))
            .height(pct(100))
            .padding_all(px(32))
            .overflow(Overflow::Clip, Overflow::Scroll)
            .push(child);

        Self { label, section }
    }
}

fn title(label: &str) -> Text {
    Text::h1(label).margin(px(0), px(0), px(5), px(0))
}

pub(super) fn examples() -> impl IntoIterator<Item = GalleryExample> {
    [
        GalleryExample::new("Animations", animations::AnimationsDemo),
        GalleryExample::titled("Audio", audio::AudioDemo),
        GalleryExample::titled("Video", video::VideoDemo),
        GalleryExample::titled("Calendar", calendar::CalendarDemo),
        GalleryExample::new("Text Input", text_input::TextInputDemo::new()),
        GalleryExample::new("Dropdown", dropdown::DropdownDemo),
        GalleryExample::titled("Context Menu", context_menu::ContextMenuDemo::new()),
        GalleryExample::titled("Menu Bar", menu_bar::MenuBarDemo::new()),
        GalleryExample::new("Text", text::TextDemo),
        GalleryExample::new("Variable Fonts", variable_fonts::VariableFontsDemo::new()),
        GalleryExample::new("TinyVG", tinyvg::TinyVgDemo),
        GalleryExample::new("Image", image::ImageDemo),
        GalleryExample::new("Gradients", gradients::GradientsDemo),
        GalleryExample::new("Box Shadows", box_shadows::BoxShadowsDemo),
        GalleryExample::new("Async", async_weather::AsyncWeatherDemo::new()),
        GalleryExample::new("Overlay", overlay::OverlayDemo::new()),
        GalleryExample::new("Sliders", sliders::SlidersDemo),
        GalleryExample::new("Radio Buttons", radio_buttons::RadioButtonsDemo::new()),
        GalleryExample::new("Checkboxes", checkboxes::CheckboxesDemo),
        GalleryExample::titled("Collapsible", collapsible::CollapsibleDemo),
        GalleryExample::titled("Resizable", resizable::ResizableDemo),
        GalleryExample::new("Scrollable", scrollable::ScrollableDemo::new()),
        GalleryExample::new("Multiple Windows", multiple_windows::MultipleWindowsDemo),
    ]
}
