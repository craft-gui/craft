use craft::elements::{Container, MenuBar, MenuBarItem, MenuItem, MenuSeparator, Text, TinyVg};
use craft::events::{Key, KeyboardModifiers, Shortcut};
use craft::theme::{ColorRole, ShapeRole, TypographyRole};
use craft::{ResourceId, Role, pct, px};
use craft_builder::{Component, ElementBuilder, MenuItemBuilder};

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
        let edit_command = |label, key: &str, bytes: &'static [u8]| {
            let icon = TinyVg::new(ResourceId::StaticBytes(bytes))
                .width(px(16))
                .height(px(16))
                .color_role(ColorRole::OnSurface);
            let shortcut = Shortcut::new(Key::Character(key.into()), KeyboardModifiers::CONTROL);
            command(label).icon(icon).shortcut(shortcut)
        };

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
                            .push(edit_command("Cut", "x", include_bytes!("../assets/cut.tvg")))
                            .push(edit_command("Copy", "c", include_bytes!("../assets/copy.tvg")))
                            .push(edit_command("Paste", "v", include_bytes!("../assets/paste.tvg"))),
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
