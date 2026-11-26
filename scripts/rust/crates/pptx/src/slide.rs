use std::collections::HashMap;

use base64::{Engine, engine::general_purpose::STANDARD};
use ooxml_drawingml::GeometryPathCommand;
use pptx_parse::MediaPart;
use pptx_render::{GradientType, Paint, Primitive, SurfaceDisplayList, Transform};
use svg::node::element::{
    ClipPath, Definitions, Group, Image, LinearGradient, Path, RadialGradient, Rectangle, Stop,
    TSpan, Text, Use, path::Data,
};
use svg::{Document, Node};

use crate::Preview;

pub(crate) fn preview(slide: &SurfaceDisplayList, media: &[MediaPart]) -> Preview {
    let mut writer = SlideWriter {
        media,
        images: HashMap::new(),
        defs: Definitions::new(),
        description: Vec::new(),
    };
    let background = slide
        .background
        .as_ref()
        .map_or_else(|| "white".into(), |p| writer.paint(p));
    let mut content = Group::new().add(
        Rectangle::new()
            .set("width", slide.width)
            .set("height", slide.height)
            .set("fill", background),
    );
    for primitive in &slide.primitives {
        content.append(writer.draw(primitive));
    }
    let svg = Document::new()
        .set("viewBox", (0, 0, slide.width, slide.height))
        .set("width", slide.width)
        .set("height", slide.height)
        .set("font-family", "sans-serif")
        .add(writer.defs)
        .add(content)
        .to_string();
    Preview {
        svg,
        description: writer.description.join("\n"),
    }
}

#[derive(Clone, Copy)]
struct Frame {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Frame {
    fn rect(self) -> Rectangle {
        Rectangle::new()
            .set("x", self.x)
            .set("y", self.y)
            .set("width", self.w)
            .set("height", self.h)
    }

    fn group(self, transform: &Transform) -> Group {
        let group = Group::new();
        if transform.is_identity() {
            return group;
        }
        let cx = self.x + self.w / 2.0;
        let cy = self.y + self.h / 2.0;
        let sx = if transform.flip_h { -1 } else { 1 };
        let sy = if transform.flip_v { -1 } else { 1 };
        group.set(
            "transform",
            format!(
                "translate({cx} {cy}) rotate({}) scale({sx} {sy}) translate({} {})",
                transform.rotation_deg, -cx, -cy
            ),
        )
    }

    // DrawingML geometry paths are normalized to the shape's bounding rectangle.
    fn path(self, commands: &[GeometryPathCommand]) -> Path {
        let point = |x, y| {
            (
                f64::from(self.x) + x * f64::from(self.w),
                f64::from(self.y) + y * f64::from(self.h),
            )
        };
        let mut data = Data::new();
        for command in commands {
            use GeometryPathCommand::*;
            data = match *command {
                Move { x, y } => data.move_to(point(x, y)),
                Line { x, y } => data.line_to(point(x, y)),
                Quad { cpx, cpy, x, y } => data.quadratic_curve_to((point(cpx, cpy), point(x, y))),
                Cubic {
                    cp1x,
                    cp1y,
                    cp2x,
                    cp2y,
                    x,
                    y,
                } => data.cubic_curve_to((point(cp1x, cp1y), point(cp2x, cp2y), point(x, y))),
                Close => data.close(),
            }
        }
        Path::new().set("d", data)
    }
}

struct SlideWriter<'a> {
    media: &'a [MediaPart],
    images: HashMap<String, String>,
    defs: Definitions,
    description: Vec<String>,
}

impl SlideWriter<'_> {
    fn define(&mut self, mut element: impl Node) -> String {
        let id = format!("d{}", self.defs.get_children().map_or(0, Vec::len));
        element.assign("id", id.clone());
        self.defs.append(element);
        id
    }

    fn paint(&mut self, paint: &Paint) -> String {
        match paint {
            Paint::Solid { color } => safe_color(color).to_owned(),
            Paint::Gradient {
                gradient_type,
                angle_deg,
                stops,
            } => {
                let stops = stops.iter().map(|stop| {
                    Stop::new()
                        .set("offset", stop.position.clamp(0.0, 1.0))
                        .set("stop-color", safe_color(&stop.color))
                });
                let id = if matches!(gradient_type, GradientType::Linear) {
                    let angle = angle_deg.unwrap_or(0.0);
                    let gradient = LinearGradient::new()
                        .set("gradientTransform", format!("rotate({angle} .5 .5)"));
                    self.define(stops.fold(gradient, LinearGradient::add))
                } else {
                    self.define(stops.fold(RadialGradient::new(), RadialGradient::add))
                };
                format!("url(#{id})")
            }
        }
    }

    fn clip(&mut self, group: Group, outline: impl Node) -> Group {
        let id = self.define(ClipPath::new().add(outline));
        group.set("clip-path", format!("url(#{id})"))
    }

    fn image(&mut self, asset: &str) -> Option<String> {
        if let Some(id) = self.images.get(asset) {
            return Some(id.clone());
        }
        let media = self.media.iter().find(|part| part.part_path == asset)?;
        let mime = match media.content_type.as_str() {
            mime @ ("image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp"
            | "image/svg+xml") => mime,
            _ => return None,
        };
        let href = format!("data:{mime};base64,{}", STANDARD.encode(&media.bytes));
        let id = self.define(
            Image::new()
                .set("href", href)
                .set("width", 1)
                .set("height", 1)
                .set("preserveAspectRatio", "none"),
        );
        self.images.insert(asset.to_owned(), id.clone());
        Some(id)
    }

    fn draw(&mut self, primitive: &Primitive) -> Group {
        use Primitive::*;
        let (frame, transform) = match primitive {
            Shape {
                x,
                y,
                w,
                h,
                transform,
                ..
            }
            | TextBox {
                x,
                y,
                w,
                h,
                transform,
                ..
            }
            | Image {
                x,
                y,
                w,
                h,
                transform,
                ..
            }
            | Chart {
                x,
                y,
                w,
                h,
                transform,
                ..
            }
            | Table {
                x,
                y,
                w,
                h,
                transform,
                ..
            }
            | Placeholder {
                x,
                y,
                w,
                h,
                transform,
                ..
            } => (
                Frame {
                    x: *x,
                    y: *y,
                    w: *w,
                    h: *h,
                },
                transform,
            ),
        };
        let mut group = frame.group(transform);
        match primitive {
            Shape {
                path,
                fill,
                stroke,
                even_odd,
                clip,
                ..
            } => {
                let mut shape = frame.path(path).set(
                    "fill",
                    fill.as_ref()
                        .map_or_else(|| "none".into(), |p| self.paint(p)),
                );
                if *even_odd {
                    shape = shape.set("fill-rule", "evenodd");
                }
                if let Some(stroke) = stroke {
                    let color = stroke
                        .paint
                        .as_ref()
                        .map_or_else(|| safe_color(&stroke.color).to_owned(), |p| self.paint(p));
                    shape = shape.set("stroke", color).set("stroke-width", stroke.width);
                    if stroke.dashed {
                        shape =
                            shape.set("stroke-dasharray", (3.0 * stroke.width, 2.0 * stroke.width));
                    }
                }
                if let Some(clip) = clip {
                    group = self.clip(group, frame.path(clip));
                }
                group.append(shape);
            }
            TextBox {
                lines,
                overflow,
                shape_id,
                story_id,
                ..
            } => {
                if !overflow {
                    group = self.clip(group, frame.rect());
                }
                if let (Some(shape), Some(story)) = (shape_id, story_id) {
                    group.assign("data-shape", shape.as_str());
                    group.assign("data-story", story.as_str());
                }
                for line in lines {
                    if line.runs.iter().all(|run| run.text.is_empty()) {
                        let hit = if lines.len() == 1 {
                            frame.rect()
                        } else {
                            frame.rect().set("y", line.y).set("height", line.height)
                        };
                        group.append(hit.set("fill", "transparent").set("data-start", line.start));
                    }
                    let mut line_text = String::new();
                    let mut text_line = svg::node::element::Element::new("text");
                    for run in &line.runs {
                        line_text.push_str(&run.text);
                        let mut text = TSpan::new(&run.text)
                            .set("data-start", run.start)
                            .set("x", run.x)
                            .set("y", line.baseline - run.baseline_offset_px)
                            .set("font-size", run.font_size_px)
                            .set("font-family", format!("{}, sans-serif", run.font_family))
                            .set("xml:space", "preserve")
                            .set("fill", safe_color(&run.color));
                        if run.width > 0.0 {
                            text = text
                                .set("textLength", run.width)
                                .set("lengthAdjust", "spacingAndGlyphs");
                        }
                        if run.bold {
                            text = text.set("font-weight", "bold");
                        }
                        if run.italic {
                            text = text.set("font-style", "italic");
                        }
                        if run.underline {
                            text = text.set("text-decoration", "underline");
                        }
                        text_line.append(text);
                    }
                    group.append(text_line);
                    self.description.push(line_text);
                }
            }
            Image {
                asset_id,
                crop,
                destination,
                path,
                name,
                ..
            } => {
                let Some(id) = asset_id.as_deref().and_then(|asset| self.image(asset)) else {
                    return self.placeholder(frame, group, name);
                };
                let (kx, ky) = crop.kept();
                if kx > 0.0 && ky > 0.0 {
                    let dest = destination.map_or(frame, |r| Frame {
                        x: r.x,
                        y: r.y,
                        w: r.w,
                        h: r.h,
                    });
                    let (w, h) = (dest.w / kx, dest.h / ky);
                    let (x, y) = (dest.x - crop.left * w, dest.y - crop.top * h);
                    group = match path {
                        Some(path) => self.clip(group, frame.path(path)),
                        None => self.clip(group, frame.rect()),
                    };
                    group.append(
                        Use::new()
                            .set("href", format!("#{id}"))
                            .set("transform", format!("translate({x} {y}) scale({w} {h})")),
                    );
                    self.description.push(name.clone());
                }
            }
            Table { primitives, .. } | Chart { primitives, .. } => {
                group = self.clip(group, frame.rect());
                for child in primitives {
                    group.append(self.draw(child));
                }
            }
            Placeholder { label, name, .. } => {
                return self.placeholder(frame, group, label.as_deref().unwrap_or(name));
            }
        }
        group
    }

    fn placeholder(&mut self, frame: Frame, group: Group, label: &str) -> Group {
        self.description.push(label.to_owned());
        self.clip(group, frame.rect())
            .add(frame.rect().set("fill", "#f3f3f3").set("stroke", "#888"))
            .add(
                Text::new(label)
                    .set("x", frame.x + 4.0)
                    .set("y", frame.y + 16.0)
                    .set("font-size", 12),
            )
    }
}

fn safe_color(color: &str) -> &str {
    if let Some(hex) = color.strip_prefix('#')
        && matches!(hex.len(), 3 | 4 | 6 | 8)
        && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        color
    } else {
        "transparent"
    }
}
