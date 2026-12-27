use glifo::{Glyph, GlyphRenderError, GlyphRunBackend, GlyphRunBuilder};

use peniko::color::ColorSpaceTag;
use peniko::kurbo::{Affine, BezPath, Rect, Shape, Stroke};
use peniko::{BlendMode, Color, Compose, Fill, InterpolationAlphaSpace, Mix};

use craft_primitives::NonNegativeF32;
use craft_primitives::geometry::{Point, Rectangle, TOLERANCE};
use craft_primitives::gradient::{Extend, GradientKind, HueDirection};

use vello_common::filter_effects::{Filter, FilterFunction};
use vello_common::paint::{Image, ImageSource, PaintType};

use winit_core::window::Window;

use crate::Brush;
use crate::render_command::{
    BoxShadowCmd, DrawBoxShadow, DrawCircleCmd, DrawCircleOutlineCmd, DrawRectCmd, DrawRectOutlineCmd, DrawTextCmd,
    FillBezPathCmd, PushLayerCmd, StrokeBezPathCmd,
};
use crate::text_renderer_data::{TextRenderItem, TextRenderLine};

pub(crate) fn pre_present_notify(window: &dyn Window) {
    // Wayland needs this to schedule frame callbacks. On macOS even this no-op
    // synchronously calls the main thread, which waits for us during resize.
    if !cfg!(target_os = "macos") {
        window.pre_present_notify();
    }
}

fn brush_to_paint(rect: Rectangle, brush: &Brush) -> PaintType {
    match brush {
        Brush::Color(color) => PaintType::Solid(*color),
        Brush::Gradient(gradient) => {
            let width = rect.width();
            let height = rect.height();
            let kind: peniko::GradientKind = match &gradient.kind {
                GradientKind::Linear(linear) => {
                    let start_x = rect.left() as f64 + (linear.start.x * width as f64);
                    let start_y = rect.top() as f64 + (linear.start.y * height as f64);

                    let end_x = rect.left() as f64 + (linear.end.x * width as f64);
                    let end_y = rect.top() as f64 + (linear.end.y * height as f64);

                    peniko::GradientKind::Linear(peniko::LinearGradientPosition {
                        start: Point::new(start_x, start_y),
                        end: Point::new(end_x, end_y),
                    })
                }
                GradientKind::Radial(radial) => {
                    let start_center_x = rect.left() as f64 + (radial.start_center.x * width as f64);
                    let start_center_y = rect.top() as f64 + (radial.start_center.y * height as f64);

                    let end_center_x = rect.left() as f64 + (radial.end_center.x * width as f64);
                    let end_center_y = rect.top() as f64 + (radial.end_center.y * height as f64);

                    let radius_scale = width.max(height);

                    peniko::GradientKind::Radial(peniko::RadialGradientPosition {
                        start_center: Point::new(start_center_x, start_center_y),
                        start_radius: radial.start_radius * radius_scale,
                        end_center: Point::new(end_center_x, end_center_y),
                        end_radius: radial.end_radius * radius_scale,
                    })
                }
                GradientKind::Sweep(sweep) => {
                    let center_x = rect.left() as f64 + (sweep.center.x * width as f64);
                    let center_y = rect.top() as f64 + (sweep.center.y * height as f64);

                    peniko::GradientKind::Sweep(peniko::SweepGradientPosition {
                        center: Point::new(center_x, center_y),
                        start_angle: sweep.start_angle,
                        end_angle: sweep.end_angle,
                    })
                }
            };

            let extend: peniko::Extend = match &gradient.extend {
                Extend::Pad => peniko::Extend::Pad,
                Extend::Repeat => peniko::Extend::Repeat,
                Extend::Reflect => peniko::Extend::Reflect,
            };

            let hue_direction: peniko::color::HueDirection = match &gradient.hue_direction {
                HueDirection::Shorter => peniko::color::HueDirection::Shorter,
                HueDirection::Longer => peniko::color::HueDirection::Longer,
                HueDirection::Increasing => peniko::color::HueDirection::Increasing,
                HueDirection::Decreasing => peniko::color::HueDirection::Decreasing,
            };

            let stops: Vec<peniko::ColorStop> = gradient
                .color_stops
                .iter()
                .map(|c| peniko::ColorStop {
                    offset: c.offset,
                    color: c.color.into(),
                })
                .collect();

            PaintType::Gradient(peniko::Gradient {
                kind,
                extend,
                interpolation_cs: ColorSpaceTag::Srgb,
                hue_direction,
                interpolation_alpha_space: InterpolationAlphaSpace::Premultiplied,
                stops: peniko::ColorStops(stops.into()),
            })
        }
    }
}

// Both Vello backends expose the same stateful drawing operations, but no shared trait.
pub(crate) trait VelloScene {
    fn set_brush(&mut self, transform: Affine, paint: PaintType);
    fn draw_rect(&mut self, rect: &Rect, stroke: Option<Stroke>);
    fn draw_path(&mut self, path: &BezPath, stroke: Option<Stroke>);
    fn fill_shadow(&mut self, path: &BezPath, rule: Fill, blend: BlendMode);
    fn begin_layer(&mut self, transform: Affine, clip: Option<&BezPath>, filter: Option<Filter>);
    fn end_layer(&mut self);
}

macro_rules! impl_vello_scene {
    ($scene:ty) => {
        impl VelloScene for $scene {
            fn set_brush(&mut self, transform: Affine, paint: PaintType) {
                self.set_transform(transform);
                self.reset_paint_transform();
                self.set_paint(paint);
            }

            fn draw_rect(&mut self, rect: &Rect, stroke: Option<Stroke>) {
                if let Some(stroke) = stroke {
                    self.set_stroke(stroke);
                    self.stroke_rect(rect);
                } else {
                    self.fill_rect(rect);
                }
            }

            fn draw_path(&mut self, path: &BezPath, stroke: Option<Stroke>) {
                if let Some(stroke) = stroke {
                    self.set_stroke(stroke);
                    self.stroke_path(path);
                } else {
                    self.fill_path(path);
                }
            }

            fn fill_shadow(&mut self, path: &BezPath, rule: Fill, blend: BlendMode) {
                self.set_fill_rule(rule);
                self.set_blend_mode(blend);
                self.fill_path(path);
                self.set_fill_rule(Fill::NonZero);
                self.set_blend_mode(BlendMode::default());
            }

            fn begin_layer(&mut self, transform: Affine, clip: Option<&BezPath>, filter: Option<Filter>) {
                self.set_transform(transform);
                self.push_layer(clip, None, None, None, filter);
            }

            fn end_layer(&mut self) {
                self.pop_layer();
            }
        }
    };
}

#[cfg(feature = "vello_cpu_renderer")]
impl_vello_scene!(vello_cpu::RenderContext);
#[cfg(feature = "vello_gpu_renderer")]
impl_vello_scene!(vello_gpu::Scene);

pub(crate) fn draw_rect(scene: &mut impl VelloScene, cmd: &DrawRectCmd) {
    scene.set_brush(cmd.transform, brush_to_paint(cmd.rect, &cmd.brush));
    scene.draw_rect(&cmd.rect.to_kurbo(), None);
}

pub(crate) fn draw_texture(
    scene: &mut impl VelloScene,
    cmd: &crate::render_command::DrawTextureCmd,
    image: ImageSource,
) {
    let mut paint = Image {
        image,
        sampler: Default::default(),
    };
    // Work in texture coordinates so a sprite needs no cropped copy. Nearest
    // sampling keeps adjacent sprites out of magnified regions.
    let source = if let Some(region) = cmd.source {
        paint.sampler.quality = peniko::ImageQuality::Low;
        region.to_kurbo()
    } else {
        Rect::new(0.0, 0.0, cmd.texture.width() as f64, cmd.texture.height() as f64)
    };
    let transform = cmd.transform
        * Affine::translate((cmd.rect.x() as f64, cmd.rect.y() as f64))
        * Affine::scale_non_uniform(
            cmd.rect.width() as f64 / source.width(),
            cmd.rect.height() as f64 / source.height(),
        )
        * Affine::translate((-source.x0, -source.y0));
    scene.set_brush(transform, PaintType::Image(paint));
    scene.draw_rect(&source, None);
}

pub(crate) fn draw_rect_outline(scene: &mut impl VelloScene, cmd: &DrawRectOutlineCmd) {
    scene.set_brush(cmd.transform, brush_to_paint(cmd.rect, &cmd.outline_brush));
    scene.draw_rect(&cmd.rect.to_kurbo(), Some(Stroke::new(cmd.thickness)));
}

pub(crate) fn draw_circle(scene: &mut impl VelloScene, cmd: &DrawCircleCmd) {
    scene.set_brush(cmd.transform, brush_to_paint(cmd.circle.bounding_box(), &cmd.brush));
    scene.draw_path(&cmd.circle.to_kurbo().to_path(TOLERANCE), None);
}

pub(crate) fn draw_circle_outline(scene: &mut impl VelloScene, cmd: &DrawCircleOutlineCmd) {
    scene.set_brush(
        cmd.transform,
        brush_to_paint(cmd.circle.bounding_box(), &cmd.outline_brush),
    );
    scene.draw_path(
        &cmd.circle.to_kurbo().to_path(TOLERANCE),
        Some(Stroke::new(cmd.thickness.into())),
    );
}

pub(crate) fn draw_filled_bez_path(scene: &mut impl VelloScene, cmd: &FillBezPathCmd) {
    let bounds = Rectangle::from_kurbo(cmd.path.bounding_box());
    scene.set_brush(cmd.transform, brush_to_paint(bounds, &cmd.brush));
    scene.draw_path(&cmd.path, None);
}

pub(crate) fn draw_stroked_bez_path(scene: &mut impl VelloScene, cmd: &StrokeBezPathCmd) {
    let bounds = Rectangle::from_kurbo(cmd.path.bounding_box());
    scene.set_brush(cmd.transform, brush_to_paint(bounds, &cmd.brush));
    scene.draw_path(&cmd.path, Some(Stroke::new(cmd.thickness)));
}

pub(crate) fn push_layer(scene: &mut impl VelloScene, cmd: &PushLayerCmd) {
    match cmd {
        PushLayerCmd::BezPath(path, transform) => scene.begin_layer(*transform, Some(path), None),
        PushLayerCmd::Rect(rect, transform) => {
            scene.begin_layer(*transform, Some(&rect.to_kurbo().to_path(TOLERANCE)), None)
        }
    }
}

fn inset_shadow_path(shadow: &DrawBoxShadow) -> BezPath {
    let padding = (shadow.blur_radius * 1.5) as f32;
    let mut path = shadow.border_box.expand(padding).to_kurbo().to_path(TOLERANCE);
    let offset = Affine::translate(shadow.offset);
    path.extend(shadow.path.iter().map(|el| offset * el));
    path
}

pub(crate) fn draw_box_shadow(scene: &mut impl VelloScene, cmd: &BoxShadowCmd) {
    let shadow = &cmd.box_shadow;
    let filter = Filter::from_function(FilterFunction::Blur {
        radius: (shadow.blur_radius * 0.5) as f32,
    });

    if shadow.inset {
        let clip_path = inset_shadow_path(shadow);
        scene.begin_layer(cmd.transform, Some(&shadow.outline), Some(filter));
        scene.set_brush(cmd.transform, PaintType::Solid(shadow.color));
        scene.fill_shadow(&clip_path, Fill::EvenOdd, BlendMode::default());
    } else {
        // Blur the whole shadow before cutting out the box, even when the background is transparent.
        scene.begin_layer(cmd.transform, None, None);
        if shadow.blur_radius > 0.0 {
            scene.begin_layer(cmd.transform, None, Some(filter));
        }
        let transform = cmd.transform * Affine::translate(shadow.offset);
        scene.set_brush(transform, PaintType::Solid(shadow.color));
        scene.draw_path(&shadow.path, None);
        if shadow.blur_radius > 0.0 {
            scene.end_layer();
        }

        scene.set_brush(cmd.transform, PaintType::Solid(Color::WHITE));
        scene.fill_shadow(
            &shadow.outline,
            Fill::NonZero,
            BlendMode::new(Mix::Normal, Compose::DestOut),
        );
    }
    scene.end_layer();
}

pub(crate) fn draw_text<S: VelloScene>(
    scene: &mut S,
    cmd: &DrawTextCmd,
    window: &Rectangle,
    mut draw_glyphs: impl FnMut(&mut S, &TextRenderItem),
) {
    let text_container = Rectangle::from_kurbo(cmd.transform.transform_rect_bbox(cmd.rect.to_kurbo()));
    let scroll = cmd.text_scroll.unwrap_or_default().scroll_y;
    let transform = cmd.transform * Affine::translate((cmd.rect.x() as f64, cmd.rect.y() as f64 - scroll as f64));

    let text_render = &cmd.data;
    let text_paint_bounds = text_bounds(&text_render.lines).unwrap_or_default();

    let draw_text_rect = |scene: &mut S, rect: &Rectangle, brush: &Brush| {
        draw_rect(
            scene,
            &DrawRectCmd {
                rect: position_text_rect(*rect, cmd.rect, scroll),
                brush: brush.clone(),
                transform: cmd.transform,
            },
        );
    };

    for line in &text_render.lines {
        let scrolled_text_container_y = text_container.y() - scroll;
        let line_top = scrolled_text_container_y + line.min_y;
        let line_bottom = scrolled_text_container_y + line.max_y;

        if line_bottom < window.top() {
            continue;
        }
        if line_top > window.bottom() {
            break;
        }

        // Draw background and selection
        for (rect, brush) in line.backgrounds.iter().chain(&line.selections) {
            draw_text_rect(scene, rect, brush);
        }

        // Draw the text
        for item in &line.items {
            if let Some(underline) = &item.underline {
                let stroke = Stroke::new(underline.width.into());
                scene.set_brush(transform, brush_to_paint(text_paint_bounds, &underline.brush));
                scene.draw_path(&underline.line.to_path(0.1), Some(stroke));
            }

            let brush = text_render.override_brush.as_ref().unwrap_or(&item.brush);
            scene.set_brush(transform, brush_to_paint(text_paint_bounds, brush));
            draw_glyphs(scene, item);
        }
    }

    // Draw the cursor
    if cmd.show_cursor
        && let Some((cursor, cursor_brush)) = &text_render.cursor
    {
        draw_text_rect(scene, cursor, cursor_brush);
    }
}

pub(crate) fn fill_glyphs<'a>(
    run: GlyphRunBuilder<'a, impl GlyphRunBackend<'a>>,
    item: &'a TextRenderItem,
    use_glyph_cache: bool,
) -> Result<(), GlyphRenderError> {
    run.atlas_cache(use_glyph_cache)
        .font_size(item.font_size)
        .normalized_coords(&item.normalized_coords)
        .fill_glyphs(item.glyphs.iter().map(|glyph| Glyph {
            id: glyph.id,
            x: glyph.x,
            y: glyph.y,
        }))
}

fn position_text_rect(mut rect: Rectangle, container: Rectangle, scroll: f32) -> Rectangle {
    rect.set_x(rect.x() + container.x());
    rect.set_y(rect.y() - scroll + container.y());
    rect
}

fn text_bounds(lines: &[TextRenderLine]) -> Option<Rectangle> {
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for line in lines {
        if line.items.iter().any(|item| !item.glyphs.is_empty()) {
            min_x = min_x.min(line.min_x);
            max_x = max_x.max(line.max_x);
            min_y = min_y.min(line.min_y);
            max_y = max_y.max(line.max_y);
        }
    }

    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        let width = NonNegativeF32::new(max_x - min_x)?;
        let height = NonNegativeF32::new(max_y - min_y)?;
        Some(Rectangle::new(min_x, min_y, width, height))
    } else {
        None
    }
}

#[cfg(feature = "vello_cpu_renderer")]
pub const fn rgba_to_encoded_u32(r: u32, g: u32, b: u32, a: u32) -> u32 {
    b | (g << 8) | (r << 16) | (a << 24)
}
