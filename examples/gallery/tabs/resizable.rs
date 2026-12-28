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
            .push(nested_panels())
            .push(sidebar_with_grip())
            .push(vertical_split())
            .push(three_panels())
            .push(content_sizing())
    }

    fn update(&mut self, _: ()) {}
}

fn nested_panels() -> Container {
    Container::column()
        .row_gap(px(8))
        .push(Text::h3("Nested panels").typography_role(TypographyRole::TitleMedium))
        .push(
            Text::new("Drag a divider or press Tab to focus it and use the arrow keys.")
                .typography_role(TypographyRole::BodyMedium)
                .color_role(ColorRole::OnSurfaceVariant),
        )
        .push(
            Resizable::row()
                .height(px(220))
                .min_height(px(220))
                .border_width_all(px(1))
                .border_role(ColorRole::OutlineVariant)
                .shape_role(ShapeRole::Small)
                .background_role(ColorRole::SurfaceContainerLowest)
                .push(
                    ResizablePanel::new()
                        .min_width(px(84))
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(Text::new("One").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                )
                .push(ResizableHandle::new().accessibility_label("Resize panel One"))
                .push(
                    ResizablePanel::new().min_width(px(84)).push(
                        Resizable::new()
                            .direction(ResizableDirection::Vertical)
                            .width(pct(100))
                            .height(pct(100))
                            .push(
                                ResizablePanel::new()
                                    .default_size(pct(25))
                                    .min_height(px(44))
                                    .align_items(AlignItems::Center)
                                    .justify_content(JustifyContent::Center)
                                    .push(Text::new("Two").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                            )
                            .push(ResizableHandle::new().accessibility_label("Resize panels Two and Three"))
                            .push(
                                ResizablePanel::new()
                                    .min_height(px(44))
                                    .align_items(AlignItems::Center)
                                    .justify_content(JustifyContent::Center)
                                    .push(Text::new("Three").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                            ),
                    ),
                ),
        )
}

fn sidebar_with_grip() -> Container {
    Container::column()
        .row_gap(px(8))
        .push(Text::h3("Sidebar with a grip").typography_role(TypographyRole::TitleMedium))
        .push(
            Text::new("The sidebar starts at 25% of the width and can grow to 50%.")
                .typography_role(TypographyRole::BodyMedium)
                .color_role(ColorRole::OnSurfaceVariant),
        )
        .push(
            Resizable::row()
                .height(px(160))
                .min_height(px(160))
                .border_width_all(px(1))
                .border_role(ColorRole::OutlineVariant)
                .shape_role(ShapeRole::Small)
                .background_role(ColorRole::SurfaceContainerLowest)
                .push(
                    ResizablePanel::new()
                        .default_size(pct(25))
                        .min_width(px(84))
                        .max_width(pct(50))
                        .shape_role(ShapeRole::Small)
                        .background_role(ColorRole::SurfaceContainerLow)
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(Text::new("Sidebar").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                )
                .push(ResizableHandle::new().grip(true).accessibility_label("Resize sidebar"))
                .push(
                    ResizablePanel::new()
                        .min_width(px(84))
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(Text::new("Content").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                ),
        )
}

fn vertical_split() -> Container {
    Container::column()
        .row_gap(px(8))
        .push(Text::h3("Vertical split").typography_role(TypographyRole::TitleMedium))
        .push(
            Text::new("Drag the divider to resize the header from 44 to 100 px.")
                .typography_role(TypographyRole::BodyMedium)
                .color_role(ColorRole::OnSurfaceVariant),
        )
        .push(
            Resizable::new()
                .direction(ResizableDirection::Vertical)
                .height(px(184))
                .min_height(px(184))
                .border_width_all(px(1))
                .border_role(ColorRole::OutlineVariant)
                .shape_role(ShapeRole::Small)
                .background_role(ColorRole::SurfaceContainerLowest)
                .push(
                    ResizablePanel::new()
                        .default_size(px(64))
                        .min_height(px(44))
                        .max_height(px(100))
                        .shape_role(ShapeRole::Small)
                        .background_role(ColorRole::SurfaceContainerLow)
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(Text::new("Header").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                )
                .push(ResizableHandle::new().grip(true).accessibility_label("Resize header"))
                .push(
                    ResizablePanel::new()
                        .min_height(px(44))
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(Text::new("Body").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                ),
        )
}

fn three_panels() -> Container {
    Container::column()
        .row_gap(px(8))
        .push(Text::h3("Three panels").typography_role(TypographyRole::TitleMedium))
        .push(
            Text::new("Each divider resizes the two panels beside it.")
                .typography_role(TypographyRole::BodyMedium)
                .color_role(ColorRole::OnSurfaceVariant),
        )
        .push(
            Resizable::row()
                .height(px(140))
                .min_height(px(140))
                .border_width_all(px(1))
                .border_role(ColorRole::OutlineVariant)
                .shape_role(ShapeRole::Small)
                .background_role(ColorRole::SurfaceContainerLowest)
                .push(
                    ResizablePanel::new()
                        .min_width(px(84))
                        .shape_role(ShapeRole::Small)
                        .background_role(ColorRole::SurfaceContainerLow)
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(Text::new("Files").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                )
                .push(ResizableHandle::new().accessibility_label("Resize files and editor"))
                .push(
                    ResizablePanel::new()
                        .min_width(px(84))
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(Text::new("Editor").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                )
                .push(ResizableHandle::new().accessibility_label("Resize editor and preview"))
                .push(
                    ResizablePanel::new()
                        .min_width(px(84))
                        .shape_role(ShapeRole::Small)
                        .background_role(ColorRole::SurfaceContainerLow)
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(Text::new("Preview").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                ),
        )
}

fn content_sizing() -> Container {
    Container::column()
        .row_gap(px(8))
        .push(Text::h3("Content sizing").typography_role(TypographyRole::TitleMedium))
        .push(
            Text::new("The label wraps as you drag. Its longest word sets the minimum width.")
                .typography_role(TypographyRole::BodyMedium)
                .color_role(ColorRole::OnSurfaceVariant),
        )
        .push(
            Resizable::row()
                .height(px(120))
                .min_height(px(120))
                .border_width_all(px(1))
                .border_role(ColorRole::OutlineVariant)
                .shape_role(ShapeRole::Small)
                .background_role(ColorRole::SurfaceContainerLowest)
                .push(
                    ResizablePanel::new()
                        .default_size(max_content())
                        .min_width(min_content())
                        .padding_horizontal(px(16))
                        .shape_role(ShapeRole::Small)
                        .background_role(ColorRole::SurfaceContainerLow)
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(
                            Text::new("Project settings")
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_align(TextAlign::Center)
                                .selectable(false),
                        ),
                )
                .push(
                    ResizableHandle::new()
                        .grip(true)
                        .accessibility_label("Resize project settings"),
                )
                .push(
                    ResizablePanel::new()
                        .min_width(px(84))
                        .align_items(AlignItems::Center)
                        .justify_content(JustifyContent::Center)
                        .push(Text::new("Details").font_weight(FontWeight::SEMIBOLD).selectable(false)),
                ),
        )
}
