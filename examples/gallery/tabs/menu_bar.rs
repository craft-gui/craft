use craft::elements::{Container, MenuBar, MenuBarItem, MenuItem, MenuSeparator, Text};
use craft::events::{Key, KeyboardModifiers, Shortcut};
use craft::theme::{ColorRole, ShapeRole, TypographyRole};
use craft::{Role, pct, px};
use craft_builder::{Component, ElementBuilder, MenuItemBuilder, TextBuilder};

pub(super) struct MenuBarDemo {
    status: Text,
}

impl MenuBarDemo {
    pub(super) fn new() -> Self {
        Self {
            status: Text::new("No item selected").accessibility_role(Role::Status),
        }
    }
}

impl Component<Container> for MenuBarDemo {
    type Message = &'static str;

    fn view(&self) -> Container {
        let command = |label: &'static str| MenuItem::new(label).on_click(move |_| label);
        let ctrl = |key: &str| Shortcut::new(Key::Character(key.into()), KeyboardModifiers::CONTROL);
        let icon = |glyph: &str| Text::new(glyph).selectable(false);

        Container::column()
            .width(pct(100))
            .max_width(px(520))
            .row_gap(px(12))
            .push(
                Text::new("Try Ctrl+X with Edit closed, or open View and hover over Zoom or Layout.")
                    .typography_role(TypographyRole::BodyMedium)
                    .color_role(ColorRole::OnSurfaceVariant),
            )
            .push(
                MenuBar::new()
                    .accessibility_label("Application")
                    .shape_role(ShapeRole::Small)
                    .push(
                        MenuBarItem::new("File")
                            .extend(["New", "Open", "Save"].map(command))
                            .push(MenuSeparator::new())
                            .push(command("Exit")),
                    )
                    .push(
                        MenuBarItem::new("Edit")
                            .push(command("Cut").icon(icon("✂")).shortcut(ctrl("x")))
                            .push(command("Copy").icon(icon("⧉")).shortcut(ctrl("c")))
                            .push(command("Paste").shortcut(ctrl("v"))),
                    )
                    .push(
                        MenuBarItem::new("View")
                            .push(
                                MenuItem::new("Zoom")
                                    .extend(["Zoom In", "Zoom Out"].map(command))
                                    .push(MenuSeparator::new())
                                    .push(command("Reset Zoom")),
                            )
                            .push(MenuItem::new("Layout").extend(["Single Page", "Two Pages"].map(command))),
                    )
                    .push(MenuBarItem::new("Help").extend(["Documentation", "About Craft"].map(command))),
            )
            .push(&self.status)
    }

    fn update(&mut self, label: Self::Message) {
        self.status.set_text(&format!("{label} selected"));
    }
}
