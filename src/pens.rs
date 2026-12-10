//! Our own transformed bezier pen to avoid a dependency on write-fonts which is not in google3

use kurbo::{Affine, BezPath, PathEl, Point};
use skrifa::{
    color::{Brush, ColorPainter, CompositeMode, Extend, Transform},
    font::{
        glyph::color::{Brush as ModelBrush, ColorStop as ModelColorStop, PaintSink},
        Font,
    },
    metrics::BoundingBox,
    outline::{DrawError, DrawSettings, OutlinePen},
    prelude::{LocationRef, Size},
    raw::{
        tables::cpal::ColorRecord,
        types::{BoundingBox as ModelBoundingBox, Matrix},
        FontRef, TableProvider,
    },
    DrawMemory, GlyphId, MetadataProvider, OutlineGlyphCollection, ScaleError, ScalerFont,
};
use thiserror::Error;
use tiny_skia::Color;

/// Produces an svg representation of a font glyph corrected to be Y-down (as in svg) instead of Y-up (as in fonts)
pub struct SvgPathPen {
    path: BezPath,
    transform: Affine,
}

impl Default for SvgPathPen {
    fn default() -> Self {
        Self::new()
    }
}

impl SvgPathPen {
    pub fn new() -> Self {
        SvgPathPen {
            path: Default::default(),
            transform: Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, 0.0]),
        }
    }

    pub fn new_with_transform(transform: Affine) -> Self {
        SvgPathPen {
            path: Default::default(),
            transform,
        }
    }

    pub fn transform_point(&self, x: f32, y: f32) -> Point {
        self.transform * Point::new(x as f64, y as f64)
    }

    pub fn into_inner(self) -> BezPath {
        self.path
    }
}

impl OutlinePen for SvgPathPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.transform_point(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.transform_point(x, y));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.path
            .quad_to(self.transform_point(cx0, cy0), self.transform_point(x, y));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.path.curve_to(
            self.transform_point(cx0, cy0),
            self.transform_point(cx1, cy1),
            self.transform_point(x, y),
        );
    }

    fn close(&mut self) {
        self.path.close_path();
    }
}

/// A color stop for a gradient.
#[derive(Debug, Clone, Copy)]
pub struct ColorStop {
    pub offset: f32,
    pub color: Color,
}

/// A fill produced by exercising a color glyph.
#[derive(Debug, Clone)]
pub struct ColorFill {
    /// What to draw.
    pub paint: Paint,
    /// The path to fill.
    pub clip_paths: Vec<BezPath>,
    /// The x-offset of the path.
    pub offset_x: f64,
    /// The y-offset of the path.
    pub offset_y: f64,
}

#[derive(Debug, Clone)]
pub enum Paint {
    Solid(Color),
    LinearGradient {
        p0: Point,
        p1: Point,
        stops: Vec<ColorStop>,
        extend: Extend,
        transform: Affine,
    },
    RadialGradient {
        c0: Point,
        r0: f32,
        c1: Point,
        r1: f32,
        stops: Vec<ColorStop>,
        extend: Extend,
        transform: Affine,
    },
    SweepGradient {
        c0: Point,
        start_angle: f32,
        end_angle: f32,
        stops: Vec<ColorStop>,
        extend: Extend,
        transform: Affine,
    },
}

/// A drawing operation produced by exercising a color glyph.
#[derive(Debug, Clone)]
pub enum ColorDraw {
    /// A single fill operation.
    Fill(ColorFill),
    /// A layer with a composite mode and child drawing operations.
    Layer {
        mode: CompositeMode,
        draws: Vec<ColorDraw>,
    },
}

/// Error that occurs when trying to use a color painter.
#[derive(Error, Debug)]
pub enum GlyphPainterError {
    #[error("glyph {0} not found")]
    GlyphNotFound(GlyphId),
    #[error("Unsupported font feature: {0}")]
    UnsupportedFontFeature(&'static str),
    #[error("{0}")]
    DrawError(#[from] DrawError),
    #[error("{0}")]
    ScaleError(#[from] ScaleError),
    #[error("Layer stack underflow")]
    LayerStackUnderflow,
    #[error("Layer stack not empty")]
    LayerStackNotEmpty,
}

enum GlyphOutlines<'a> {
    FontRef {
        outlines: Box<OutlineGlyphCollection<'a>>,
        location: LocationRef<'a>,
        size: Size,
    },
    Font {
        scaler: ScalerFont,
    },
}

/// A [ColorPainter] / [PaintSink] that generates a series of [ColorDraw]s.
pub struct GlyphPainter<'a> {
    /// The x-offset for the next fill operation.
    pub x: f64,
    /// The y-offset for the next fill operation.
    pub y: f64,
    scale: f32,
    outlines: GlyphOutlines<'a>,
    foreground: Color,
    is_colr: bool,
    colors: &'a [ColorRecord],
    builder: Result<ColorFillsBuilder, GlyphPainterError>,
}

struct ColorFillsBuilder {
    /// The path for the next fill.
    paths: Vec<BezPath>,
    transforms: Vec<Affine>,
    /// The current layer that is being drawn.
    current_layer: Vec<ColorDraw>,
    /// Stack of open drawing layers.
    layer_stack: Vec<Vec<ColorDraw>>,
}

pub const fn foreground_paint() -> ModelBrush<'static> {
    ModelBrush::Solid {
        palette_index: GlyphPainter::FOREGROUND_PALETTE_IDX,
        alpha: 1.0,
    }
}

impl<'a> GlyphPainter<'a> {
    /// Palette index reserved for the foreground color.
    const FOREGROUND_PALETTE_IDX: u16 = 0xFFFF;

    /// Creates a new color painter for a [`FontRef`].
    pub fn new(
        font: &FontRef<'a>,
        location: LocationRef<'a>,
        foreground: Color,
        size: Size,
    ) -> Self {
        let upem = font.head().map(|h| h.units_per_em());
        let scale = upem.map(|upem| size.linear_scale(upem)).unwrap_or(1.0);
        let outlines = font.outline_glyphs();
        let is_colr = font.colr().is_ok();
        let colors = match font.cpal().map(|c| c.color_records_array()) {
            Ok(Some(Ok(c))) => c,
            _ => &[],
        };
        GlyphPainter {
            x: 0.0,
            y: 0.0,
            scale,
            outlines: GlyphOutlines::FontRef {
                outlines: Box::new(outlines),
                location,
                size,
            },
            foreground,
            is_colr,
            colors,
            builder: Ok(ColorFillsBuilder {
                paths: Vec::new(),
                transforms: Vec::new(),
                layer_stack: vec![],
                current_layer: Vec::new(),
            }),
        }
    }

    /// Creates a new color painter for a [`Font`].
    pub fn from_font(font: &'a Font, foreground: Color, font_size: Option<f32>) -> Self {
        let upem = font.units_per_em();
        let scale = font_size
            .map(|ppem| if upem > 0 { ppem / upem as f32 } else { 0.0 })
            .unwrap_or(1.0);
        let is_colr = !font.color_glyphs().is_empty();
        // COLR may define transformations which should be applied before scaling.
        // We accomplish this by drawing unscaled and applying the scaling after.
        let scaler_ppem = if is_colr { None } else { font_size };
        let scaler = ScalerFont::force_unhinted(font.clone(), scaler_ppem);
        let colors = font.palettes().get(0).map(|p| p.colors()).unwrap_or(&[]);
        GlyphPainter {
            x: 0.0,
            y: 0.0,
            scale,
            outlines: GlyphOutlines::Font { scaler },
            foreground,
            is_colr,
            colors,
            builder: Ok(ColorFillsBuilder {
                paths: Vec::new(),
                transforms: Vec::new(),
                layer_stack: vec![],
                current_layer: Vec::new(),
            }),
        }
    }

    /// Returns the completed color drawing operations, or an error if one occurred.
    pub fn into_draws(self) -> Result<Vec<ColorDraw>, GlyphPainterError> {
        let builder = self.builder?;
        if !builder.layer_stack.is_empty() {
            return Err(GlyphPainterError::LayerStackNotEmpty);
        }
        Ok(builder.current_layer)
    }

    fn set_err(&mut self, err: GlyphPainterError) {
        // TODO: Consider collecting all errors instead of keeping just the first one.
        if self.builder.is_ok() {
            self.builder = Err(err);
        }
    }

    fn push_affine(&mut self, transform: Affine) {
        let Ok(builder) = self.builder.as_mut() else {
            return;
        };
        let new_transform = match builder.transforms.last().copied() {
            Some(prev_transform) => prev_transform * transform,
            None => transform,
        };
        builder.transforms.push(new_transform);
    }

    fn pop_affine(&mut self) {
        let Ok(builder) = self.builder.as_mut() else {
            return;
        };
        builder.transforms.pop();
    }

    fn push_clip_glyph_impl(&mut self, glyph_id: GlyphId) {
        let Ok(builder) = self.builder.as_mut() else {
            return;
        };
        let current_transform = builder.current_transform();
        match &self.outlines {
            GlyphOutlines::FontRef {
                outlines,
                location,
                size,
            } => {
                let Some(glyph) = outlines.get(glyph_id) else {
                    self.set_err(GlyphPainterError::GlyphNotFound(glyph_id));
                    return;
                };
                let (size, scale) = if self.is_colr {
                    // colr may define transformations which should be applied before scaling. We
                    // accomplish this by drawing unscaled and applying the scaling after.
                    (Size::unscaled(), self.scale as f64)
                } else {
                    (*size, 1.0)
                };
                let draw_settings = DrawSettings::unhinted(size, *location);
                let mut path_pen = SvgPathPen::new_with_transform(
                    current_transform.then_scale_non_uniform(scale, -scale),
                );
                match glyph.draw(draw_settings, &mut path_pen) {
                    Ok(_) => builder.paths.push(path_pen.into_inner()),
                    Err(err) => {
                        self.set_err(err.into());
                    }
                }
            }
            GlyphOutlines::Font { scaler } => {
                let Some(outline) = scaler.outline(glyph_id) else {
                    self.set_err(GlyphPainterError::GlyphNotFound(glyph_id));
                    return;
                };
                let scale = if self.is_colr { self.scale as f64 } else { 1.0 };
                let mut path_pen = SvgPathPen::new_with_transform(
                    current_transform.then_scale_non_uniform(scale, -scale),
                );
                match outline.draw(DrawMemory::Scratch, &mut path_pen) {
                    Ok(_) => builder.paths.push(path_pen.into_inner()),
                    Err(err) => {
                        self.set_err(err.into());
                    }
                }
            }
        }
    }

    fn push_clip_rect(&mut self, x_min: f32, y_min: f32, x_max: f32, y_max: f32) {
        let Ok(builder) = self.builder.as_mut() else {
            return;
        };
        let path = BezPath::from_vec(vec![
            PathEl::MoveTo(Point::new(x_min as f64, y_min as f64)),
            PathEl::LineTo(Point::new(x_max as f64, y_min as f64)),
            PathEl::LineTo(Point::new(x_max as f64, y_max as f64)),
            PathEl::LineTo(Point::new(x_min as f64, y_max as f64)),
            PathEl::ClosePath,
        ]);
        let transform = builder
            .current_transform()
            .then_scale_non_uniform(self.scale as f64, -self.scale as f64);
        builder.paths.push(transform * path);
    }

    fn pop_clip_impl(&mut self) {
        if let Ok(builder) = self.builder.as_mut() {
            builder.paths.pop();
        }
    }

    fn resolve_color(&mut self, palette_idx: u16, alpha: f32) -> Option<Color> {
        if palette_idx == Self::FOREGROUND_PALETTE_IDX {
            let mut color = self.foreground;
            color.set_alpha(alpha);
            Some(color)
        } else {
            let Some(color) = self.colors.get(palette_idx as usize) else {
                self.set_err(GlyphPainterError::UnsupportedFontFeature(
                    "color palette index out of bounds",
                ));
                return None;
            };
            let max = u8::MAX as f32;
            Some(Color::from_rgba8(
                color.red,
                color.green,
                color.blue,
                (alpha * max).clamp(0.0, max) as u8,
            ))
        }
    }

    fn resolve_stops(
        &mut self,
        color_stops: impl IntoIterator<Item = (f32, u16, f32)>,
    ) -> Option<Vec<ColorStop>> {
        let iter = color_stops.into_iter();
        let mut stops = Vec::with_capacity(iter.size_hint().0);
        for (offset, palette_index, alpha) in iter {
            stops.push(ColorStop {
                offset,
                color: self.resolve_color(palette_index, alpha)?,
            });
        }
        Some(stops)
    }

    fn fill_model_brush(&mut self, brush: ModelBrush<'_>) {
        let Ok(builder) = self.builder.as_ref() else {
            return;
        };
        let transform = builder
            .current_transform()
            .then_scale_non_uniform(self.scale as f64, -self.scale as f64);
        let paint = match brush {
            ModelBrush::Solid {
                palette_index,
                alpha,
            } => {
                let Some(color) = self.resolve_color(palette_index, alpha) else {
                    return;
                };
                Paint::Solid(color)
            }
            ModelBrush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => {
                let Some(stops) = self.resolve_stops(
                    color_stops
                        .iter()
                        .map(|s| (s.offset, s.palette_index, s.alpha)),
                ) else {
                    return;
                };
                Paint::LinearGradient {
                    p0: Point::new(p0.x as f64, p0.y as f64),
                    p1: Point::new(p1.x as f64, p1.y as f64),
                    stops,
                    extend,
                    transform,
                }
            }
            ModelBrush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => {
                let Some(stops) = self.resolve_stops(
                    color_stops
                        .iter()
                        .map(|s| (s.offset, s.palette_index, s.alpha)),
                ) else {
                    return;
                };
                Paint::RadialGradient {
                    c0: Point::new(c0.x as f64, c0.y as f64),
                    r0,
                    c1: Point::new(c1.x as f64, c1.y as f64),
                    r1,
                    stops,
                    extend,
                    transform,
                }
            }
            ModelBrush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => {
                let Some(stops) = self.resolve_stops(
                    color_stops
                        .iter()
                        .map(|s| (s.offset, s.palette_index, s.alpha)),
                ) else {
                    return;
                };
                Paint::SweepGradient {
                    c0: Point::new(c0.x as f64, c0.y as f64),
                    start_angle,
                    end_angle,
                    stops,
                    extend,
                    transform,
                }
            }
        };
        if let Ok(builder) = self.builder.as_mut() {
            builder.current_layer.push(ColorDraw::Fill(ColorFill {
                paint,
                clip_paths: builder.paths.clone(),
                offset_x: self.x,
                offset_y: self.y,
            }));
        }
    }

    fn push_layer_impl(&mut self) {
        let Ok(builder) = self.builder.as_mut() else {
            return;
        };
        let parent = std::mem::take(&mut builder.current_layer);
        builder.layer_stack.push(parent);
    }

    fn pop_layer_with_mode_impl(&mut self, mode: CompositeMode) {
        let Ok(builder) = self.builder.as_mut() else {
            return;
        };
        let Some(parent) = builder.layer_stack.pop() else {
            self.set_err(GlyphPainterError::LayerStackUnderflow);
            return;
        };
        let child = std::mem::replace(&mut builder.current_layer, parent);
        builder
            .current_layer
            .push(ColorDraw::Layer { mode, draws: child });
    }
}

impl ColorFillsBuilder {
    fn current_transform(&self) -> Affine {
        self.transforms.last().copied().unwrap_or_default()
    }
}

/// Loosely based on `sk_fontations::ColorPainter`.
///
/// See <https://skia.googlesource.com/skia/+/a0fd12aac6b3/src/ports/SkTypeface_fontations_priv.h.>
/// for another example implementation of `ColorPainter`.
impl<'a> ColorPainter for GlyphPainter<'a> {
    fn push_transform(&mut self, transform: Transform) {
        self.push_affine(Affine::new([
            transform.xx as f64,
            transform.yx as f64,
            transform.xy as f64,
            transform.yy as f64,
            transform.dx as f64,
            transform.dy as f64,
        ]));
    }

    fn pop_transform(&mut self) {
        self.pop_affine();
    }

    fn push_clip_glyph(&mut self, glyph_id: GlyphId) {
        self.push_clip_glyph_impl(glyph_id);
    }

    fn push_clip_box(&mut self, clip_box: BoundingBox) {
        self.push_clip_rect(
            clip_box.x_min,
            clip_box.y_min,
            clip_box.x_max,
            clip_box.y_max,
        );
    }

    fn pop_clip(&mut self) {
        self.pop_clip_impl();
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let model_stops: Vec<ModelColorStop>;
        let model_brush = match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => ModelBrush::Solid {
                palette_index,
                alpha,
            },
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => {
                model_stops = color_stops
                    .iter()
                    .map(|s| ModelColorStop {
                        offset: s.offset,
                        palette_index: s.palette_index,
                        alpha: s.alpha,
                    })
                    .collect();
                ModelBrush::LinearGradient {
                    p0: skrifa::raw::types::Point::new(p0.x, p0.y),
                    p1: skrifa::raw::types::Point::new(p1.x, p1.y),
                    color_stops: &model_stops,
                    extend,
                }
            }
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => {
                model_stops = color_stops
                    .iter()
                    .map(|s| ModelColorStop {
                        offset: s.offset,
                        palette_index: s.palette_index,
                        alpha: s.alpha,
                    })
                    .collect();
                ModelBrush::RadialGradient {
                    c0: skrifa::raw::types::Point::new(c0.x, c0.y),
                    r0,
                    c1: skrifa::raw::types::Point::new(c1.x, c1.y),
                    r1,
                    color_stops: &model_stops,
                    extend,
                }
            }
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => {
                model_stops = color_stops
                    .iter()
                    .map(|s| ModelColorStop {
                        offset: s.offset,
                        palette_index: s.palette_index,
                        alpha: s.alpha,
                    })
                    .collect();
                ModelBrush::SweepGradient {
                    c0: skrifa::raw::types::Point::new(c0.x, c0.y),
                    start_angle,
                    end_angle,
                    color_stops: &model_stops,
                    extend,
                }
            }
        };
        self.fill_model_brush(model_brush);
    }

    fn push_layer(&mut self, _mode: CompositeMode) {
        self.push_layer_impl();
    }

    fn pop_layer_with_mode(&mut self, mode: CompositeMode) {
        self.pop_layer_with_mode_impl(mode);
    }
}

impl<'a> PaintSink for GlyphPainter<'a> {
    fn push_transform(&mut self, transform: Matrix<f32>) {
        self.push_affine(Affine::new([
            transform.xx as f64,
            transform.yx as f64,
            transform.xy as f64,
            transform.yy as f64,
            transform.dx as f64,
            transform.dy as f64,
        ]));
    }

    fn pop_transform(&mut self) {
        self.pop_affine();
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        self.push_clip_glyph_impl(glyph);
    }

    fn push_clip_box(&mut self, clip_box: ModelBoundingBox<f32>) {
        self.push_clip_rect(
            clip_box.x_min,
            clip_box.y_min,
            clip_box.x_max,
            clip_box.y_max,
        );
    }

    fn pop_clip(&mut self) {
        self.pop_clip_impl();
    }

    fn fill(&mut self, brush: ModelBrush<'_>) {
        self.fill_model_brush(brush);
    }

    fn push_layer(&mut self, _composite_mode: CompositeMode) {
        self.push_layer_impl();
    }

    fn pop_layer_with_mode(&mut self, composite_mode: CompositeMode) {
        self.pop_layer_with_mode_impl(composite_mode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata;
    use skrifa::{prelude::LocationRef, raw::FontRef};

    #[test]
    fn painter_composite_glyph() {
        // Glyph 0xf0a0d in colr.ttf is composite_SCREEN
        let font = FontRef::new(testdata::COLR_FONT).unwrap();
        let cmap = font.cmap().unwrap();
        let glyph_id = cmap.map_codepoint(0xf0a0d_u32).unwrap();
        let color_glyph = font.color_glyphs().get(glyph_id).unwrap();

        let mut painter = GlyphPainter::new(
            &font,
            LocationRef::default(),
            Color::BLACK,
            Size::unscaled(),
        );
        color_glyph
            .paint(LocationRef::default(), &mut painter)
            .unwrap();
        let draws = painter.into_draws().unwrap();

        assert!(!draws.is_empty());
        fn has_layer_mode(draws: &[ColorDraw], expected: CompositeMode) -> bool {
            for draw in draws {
                if let ColorDraw::Layer { mode, draws } = draw {
                    if *mode == expected || has_layer_mode(draws, expected) {
                        return true;
                    }
                }
            }
            false
        }
        assert!(
            has_layer_mode(&draws, CompositeMode::Screen),
            "Expected at least one Layer with Screen mode in draws: {draws:?}"
        );
    }
}
