use craft::elements::{Container, Resizable, ResizableDirection, ResizableHandle, ResizablePanel, Text};
use craft::style::{AlignItems, FontWeight, JustifyContent, TextAlign};
use craft::theme::{ColorRole, ShapeRole, TypographyRole};
use craft::{max_content, min_content, pct, px};
use craft_builder::{Component, ElementBuilder, ResizableBuilder, ResizableHandleBuilder, ResizablePanelBuilder, TextBuilder};

pub(super) struct ResizableDemo;

impl Component<Container> for ResizableDemo {
    type Message = ();

    fn view(&self) -> Container {
        Container::column()
            .width(pct(100))
            .max_width(px(520))
            .row_gap(px(24))
            .push(example(
                "Nested panels",
                "Drag a divider or press Tab to focus it and use the arrow keys.",
                split(220)
                    .push(panel("One"))
                    .push(ResizableHandle::new().accessibility_label("Resize panel One"))
                    .push(
                        ResizablePanel::new().min_width(px(84)).push(
                            Resizable::new()
                                .direction(ResizableDirection::Vertical)
                                .width(pct(100))
                                .height(pct(100))
                                .push(panel("Two").default_size(pct(25)))
                                .push(ResizableHandle::new().accessibility_label("Resize panels Two and Three"))
                                .push(panel("Three")),
                        ),
                    ),
            ))
            .push(example(
                "Sidebar with a grip",
                "The sidebar starts at 25% of the width and can grow to 50%.",
                split(160)
                    .push(
                        panel("Sidebar")
                            .default_size(pct(25))
                            .max_width(pct(50))
                            .background_role(ColorRole::SurfaceContainerLow),
                    )
                    .push(ResizableHandle::new().grip(true).accessibility_label("Resize sidebar"))
                    .push(panel("Content")),
            ))
            .push(example(
                "Vertical split",
                "Drag the divider to resize the header from 44 to 100 px.",
                split(184)
                    .direction(ResizableDirection::Vertical)
                    .push(
                        panel("Header")
                            .default_size(px(64))
                            .max_height(px(100))
                            .background_role(ColorRole::SurfaceContainerLow),
                    )
                    .push(ResizableHandle::new().grip(true).accessibility_label("Resize header"))
                    .push(panel("Body")),
            ))
            .push(example(
                "Three panels",
                "Each divider resizes the two panels beside it.",
                split(140)
                    .push(panel("Files").background_role(ColorRole::SurfaceContainerLow))
                    .push(ResizableHandle::new().accessibility_label("Resize files and editor"))
                    .push(panel("Editor"))
                    .push(ResizableHandle::new().accessibility_label("Resize editor and preview"))
                    .push(panel("Preview").background_role(ColorRole::SurfaceContainerLow)),
            ))
            .push(example(
                "Content sizing",
                "The label wraps as you drag. Its longest word sets the minimum width.",
                split(120)
                    .push(
                        panel("Project settings")
                            .default_size(max_content())
                            .min_width(min_content())
                            .padding(px(0), px(16), px(0), px(16))
                            .background_role(ColorRole::SurfaceContainerLow),
                    )
                    .push(
                        ResizableHandle::new()
                            .grip(true)
                            .accessibility_label("Resize project settings"),
                    )
                    .push(panel("Details")),
            ))
    }

    fn update(&mut self, _: ()) {}
}

fn example(title: &str, description: &str, split: Resizable) -> Container {
    Container::column()
        .row_gap(px(8))
        .push(Text::h3(title).typography_role(TypographyRole::TitleMedium))
        .push(
            Text::new(description)
                .typography_role(TypographyRole::BodyMedium)
                .color_role(ColorRole::OnSurfaceVariant),
        )
        .push(split)
}

fn split(height: i32) -> Resizable {
    Resizable::row()
        .height(px(height))
        .min_height(px(height))
        .border_width_all(px(1))
        .border_role(ColorRole::OutlineVariant)
        .shape_role(ShapeRole::Small)
        .background_role(ColorRole::SurfaceContainerLowest)
}

fn panel(label: &str) -> ResizablePanel {
    ResizablePanel::new()
        .min_width(px(84))
        .min_height(px(44))
        .shape_role(ShapeRole::Small)
        .align_items(AlignItems::Center)
        .justify_content(JustifyContent::Center)
        .push(
            Text::new(label)
                .font_weight(FontWeight::SEMIBOLD)
                .text_align(TextAlign::Center)
                .selectable(false),
        )
}
