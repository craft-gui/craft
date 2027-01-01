use std::path::Path;

use craft::ResourceId;
#[cfg(feature = "code_highlighting")]
use craft::elements::CodeEditor;
use craft::elements::{
    AsElement, Audio, Button, Calendar, Checkbox, CheckboxGroup, Collapsible, CollapsibleTitle, Container, Dropdown,
    DropdownItem, Image, Menu, MenuBar, MenuBarItem, MenuItem, MenuSeparator, Radio, RadioGroup, Resizable, ResizableHandle,
    ResizablePanel, Slider, Text, TextArea, TextInput, TinyVg, Video, Window,
};

use crate::Builder;

pub fn audio(path: &Path) -> Builder<Audio> {
    Builder::new(Audio::new(path))
}

pub fn button() -> Builder<Button> {
    Builder::new(Button::new())
}

pub fn calendar() -> Builder<Calendar> {
    Builder::new(Calendar::new())
}

pub fn checkbox(label: &str, checked: bool) -> Builder<Checkbox> {
    Builder::new(Checkbox::new(label, checked))
}

pub fn checkbox_group(label: &str) -> Builder<CheckboxGroup> {
    Builder::new(CheckboxGroup::new(label))
}

pub fn collapsible() -> Builder<Collapsible> {
    Builder::new(Collapsible::new())
}

pub fn collapsible_title() -> Builder<CollapsibleTitle> {
    Builder::new(CollapsibleTitle::new())
}

pub fn container() -> Builder<Container> {
    Builder::new(Container::new())
}

/// Builds a horizontal flex container.
pub fn row() -> Builder<Container> {
    Builder::new(Container::row())
}

/// Builds a vertical flex container.
pub fn column() -> Builder<Container> {
    Builder::new(Container::column())
}

pub fn dropdown() -> Builder<Dropdown> {
    Builder::new(Dropdown::new())
}

pub fn dropdown_item(content: impl AsElement) -> Builder<DropdownItem> {
    Builder::new(DropdownItem::new(content))
}

pub fn image(resource_id: ResourceId) -> Builder<Image> {
    Builder::new(Image::new(resource_id))
}

pub fn menu() -> Builder<Menu> {
    Builder::new(Menu::new())
}

pub fn menu_bar() -> Builder<MenuBar> {
    Builder::new(MenuBar::new())
}

pub fn menu_bar_item(label: &str) -> Builder<MenuBarItem> {
    Builder::new(MenuBarItem::new(label))
}

pub fn menu_item(label: &str) -> Builder<MenuItem> {
    Builder::new(MenuItem::new(label))
}

pub fn menu_separator() -> Builder<MenuSeparator> {
    Builder::new(MenuSeparator::new())
}

pub fn radio(active_value: std::rc::Rc<std::cell::RefCell<String>>, value: &str, label: &str) -> Builder<Radio> {
    Builder::new(Radio::new(value, label, active_value))
}

pub fn radio_group(label: &str) -> Builder<RadioGroup> {
    Builder::new(RadioGroup::new(label))
}

pub fn resizable() -> Builder<Resizable> {
    Builder::new(Resizable::new())
}

pub fn resizable_handle() -> Builder<ResizableHandle> {
    Builder::new(ResizableHandle::new())
}

pub fn resizable_panel() -> Builder<ResizablePanel> {
    Builder::new(ResizablePanel::new())
}

pub fn slider(thumb_size: f32) -> Builder<Slider> {
    Builder::new(Slider::new(thumb_size))
}

/// Create a selectable text element with a given string.
pub fn text(text: &str) -> Builder<Text> {
    Builder::new(Text::new(text))
}

pub fn h1(text: &str) -> Builder<Text> {
    Builder::new(Text::h1(text))
}

pub fn h2(text: &str) -> Builder<Text> {
    Builder::new(Text::h2(text))
}

pub fn h3(text: &str) -> Builder<Text> {
    Builder::new(Text::h3(text))
}

pub fn h4(text: &str) -> Builder<Text> {
    Builder::new(Text::h4(text))
}

pub fn h5(text: &str) -> Builder<Text> {
    Builder::new(Text::h5(text))
}

pub fn h6(text: &str) -> Builder<Text> {
    Builder::new(Text::h6(text))
}

pub fn text_area(text: &str) -> Builder<TextArea> {
    Builder::new(TextArea::new(text))
}

pub fn text_input(text: &str) -> Builder<TextInput> {
    Builder::new(TextInput::new(text))
}

pub fn tiny_vg(resource_id: ResourceId) -> Builder<TinyVg> {
    Builder::new(TinyVg::new(resource_id))
}

pub fn video(path: &Path) -> Builder<Video> {
    Builder::new(Video::new(path))
}

pub fn window(title: &str) -> Builder<Window> {
    Builder::new(Window::new(title))
}

#[cfg(feature = "code_highlighting")]
pub fn code_editor(code: &str, extension: &str, theme: &str) -> Builder<CodeEditor> {
    Builder::new(CodeEditor::new(code, extension, theme))
}

#[cfg(test)]
mod tests {
    use craft::drivers::headless::run;
    use craft::elements::{Element, Window};
    use craft::geometry::{Point, Size};
    use craft::{RendererType, px};

    use crate::{ElementBuilder, column, container, menu, menu_item, row};

    #[test]
    fn menu_builder_attaches_directly_to_a_context_menu_host() {
        let item = menu_item("Copy").build();
        let host = container().context_menu(menu().push(&item)).build();
        let menu = host.get_context_menu().unwrap();
        assert!(menu.get_first_child().unwrap() == item);
    }

    #[test]
    fn nested_rows_and_columns_apply_gaps_on_their_respective_axes() {
        run("Flex containers", |test| {
            let square = || container().width(px(10)).height(px(10)).build();
            let right = square();
            let below = square();
            let top = row().column_gap(px(7)).push(square()).push(&right);
            let stack = column().row_gap(px(5)).push(top).push(&below);
            let window = Window::new_with_renderer("Flex containers", RendererType::Blank).push(stack);

            test.open(&window, Size::new(100.0, 100.0));

            assert_eq!(right.get_computed_box_transformed().position, Point::new(17.0, 0.0));
            assert_eq!(below.get_computed_box_transformed().position, Point::new(0.0, 15.0));
        });
    }
}
