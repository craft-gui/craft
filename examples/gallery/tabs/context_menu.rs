use craft::elements::{Button, Container, ContextMenu, ContextMenuItem, Element, Text};
use craft::events::Event;
use craft::px;
use craft::style::TextAlign;
use craft::theme::{ColorRole, ShapeRole, TypographyRole};

use craft_builder::{Component, ElementBuilder, TextBuilder};

pub(super) struct ContextMenuDemo {
    swatch: Text,
}

impl ContextMenuDemo {
    pub(super) fn new() -> Self {
        Self {
            swatch: Text::new("Primary")
                .selectable(false)
                .text_align(TextAlign::Center)
                .typography_role(TypographyRole::TitleLarge)
                .padding_vertical(px(48))
                .shape_role(ShapeRole::Large)
                .background_role(ColorRole::Primary),
        }
    }
}

impl Component<Container> for ContextMenuDemo {
    type Message = (&'static str, ColorRole);

    fn view(&self) -> Container {
        let color_item = |label: &'static str, color: ColorRole| {
            ContextMenuItem::row()
                .accessibility_label(label)
                .push(
                    Container::new()
                        .width(px(16))
                        .height(px(16))
                        .shape_role(ShapeRole::Small)
                        .background_role(color),
                )
                .push(Text::new(label).selectable(false))
                .on_click(move |_| (label, color))
        };
        let more_colors = ContextMenu::column()
            .width(px(176))
            .accessibility_label("More colors")
            .push(color_item("Error", ColorRole::Error))
            .push(color_item("Outline", ColorRole::Outline))
            .push(color_item("Inverse", ColorRole::InverseSurface));
        let menu = ContextMenu::column()
            .width(px(176))
            .accessibility_label("Swatch color")
            .push(color_item("Primary", ColorRole::Primary))
            .push(color_item("Secondary", ColorRole::Secondary))
            .push(color_item("Tertiary", ColorRole::Tertiary))
            .push(
                ContextMenuItem::row()
                    .accessibility_label("More colors")
                    .context_menu(more_colors)
                    .push(Text::new("More colors").selectable(false).flex_grow(1.0))
                    .push(
                        Text::new("›")
                            .selectable(false)
                            .typography_role(TypographyRole::TitleLarge),
                    ),
            );

        Container::column()
            .max_width(px(380))
            .row_gap(px(12))
            .push(Text::new(
                "Right-click the swatch or use the button to change its color.",
            ))
            .push(self.swatch.clone().context_menu(&menu).on_pointer_button_down(|event| {
                event.current_target().focus_element();
            }))
            .push(
                Button::new()
                    .context_menu(&menu)
                    .push(Text::new("Choose color").selectable(false))
                    .on_click(move |event| menu.show(&event.current_target(), None)),
            )
    }

    fn update(&mut self, (label, color): Self::Message) {
        self.swatch.set_background_role(color);
        self.swatch.set_text(label);
    }
}