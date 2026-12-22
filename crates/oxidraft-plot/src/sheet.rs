//! The plotted sheet: the drawing as strokes, fills and text in
//! millimeters on the paper, ready to write as PDF or show as a preview.

use std::collections::HashMap;
use std::sync::Arc;

use oxidraft_geom::{Aabb, Point, curve::Seg, intersect::clip_segment};
use oxidraft_model::{
    Document, Entity, Geometry, HatchPattern, MODEL, Space, Styled, Vertex, constant_width, hatch, linetype,
};

use crate::{
    font,
    setup::{Layout, PlotSettings},
};

pub type Rgb = [u8; 3];

/// Arcs are drawn as straight pieces this close to them, in millimeters.
const TOLERANCE: f64 = 0.01;

/// A line through points, open or closed.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub points: Vec<Point>,
    pub closed: bool,
}

/// One thing drawn on the sheet, in millimeters from its lower-left corner.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// Lines `width` millimeters wide (0: as thin as the device draws), with
    /// round ends; `wide` ones are polylines with a width, with square ends
    /// and mitered corners.
    Stroke { paths: Vec<Path>, width: f64, color: Rgb, wide: bool },
    /// Areas filled even-odd.
    Fill { polygons: Vec<Vec<Point>>, color: Rgb },
    /// A line of text from the start of its baseline; `size` is the font
    /// size in millimeters.
    /// A line of text from its baseline's start: `width_factor` stretches
    /// it along the line, `oblique` slants it (degrees, leaning right).
    /// `font` is the text style's (see [`crate::font::typeface`]).
    Text {
        at: Point,
        rotation: f64,
        size: f64,
        text: String,
        color: Rgb,
        width_factor: f64,
        oblique: f64,
        font: String,
    },
    /// Picture `name` over the parallelogram from `origin` along `u` and
    /// `v`, inside `clip` when that has points; in grays for monochrome
    /// and grayscale pen tables.
    Image { name: String, origin: Point, u: Point, v: Point, clip: Vec<Point>, gray: bool },
    /// What a layout viewport shows: `items` cut to its frame, and to
    /// `shape` too when it isn't rectangular.
    Clipped { clip: Aabb, shape: Vec<Point>, items: Vec<Item> },
}

/// An image's pixels, RGBA, rows top to bottom.
#[derive(Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A plotted sheet, with the pictures its images show.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub layout: Layout,
    pub items: Vec<Item>,
    pub pictures: HashMap<String, Arc<Picture>>,
}

/// Model space as a layout viewport shows it.
#[derive(Clone, Copy)]
struct Through {
    /// The viewport's center on the sheet, and the model point shown there.
    center: Point,
    view_center: Point,
    /// Paper units per model unit.
    k: f64,
    /// Degrees model space shows turned in it.
    twist: f64,
    /// The part of model space it shows.
    window: Aabb,
}

struct Plotter<'a> {
    doc: &'a Document,
    settings: &'a PlotSettings,
    layout: Layout,
    items: Vec<Item>,
    lookup: &'a dyn Fn(&str) -> Option<Arc<Picture>>,
    pictures: HashMap<String, Arc<Picture>>,
    /// Plotting model space through a viewport.
    through: Option<Through>,
}

/// How many straight pieces draw an arc of radius `r` and `sweep` radians
/// (both on paper) within [`TOLERANCE`].
fn arc_steps(r: f64, sweep: f64) -> usize {
    if r <= TOLERANCE {
        return 1;
    }
    let step = 2.0 * (1.0 - TOLERANCE / r).acos();
    ((sweep.abs() / step).ceil() as usize).clamp(2, 4096)
}

fn overlaps(a: &Aabb, b: &Aabb) -> bool {
    a.max.x >= b.min.x && a.min.x <= b.max.x && a.max.y >= b.min.y && a.min.y <= b.max.y
}

impl<'a> Plotter<'a> {
    fn paper(&self, p: Point) -> Point {
        match self.through {
            Some(t) => {
                self.layout.to_paper(t.center + ((p - t.view_center) * t.k).rotated_about(Point::ORIGIN, t.twist))
            }
            None => self.layout.to_paper(p),
        }
    }

    /// Degrees what's plotted turns: a viewport's twist.
    fn twist(&self) -> f64 {
        self.through.map_or(0.0, |t| t.twist)
    }

    /// Millimeters on paper per drawing unit.
    fn unit(&self) -> f64 {
        self.layout.scale * self.through.map_or(1.0, |t| t.k)
    }

    /// Plots `entities` that show and fall in `window`, but those on the
    /// `frozen` layers. A layout's viewports show model space through them.
    fn objects(&mut self, entities: Vec<&'a Entity>, window: Aabb, frozen: &[String]) {
        let doc = self.doc;
        for e in entities {
            if !doc.object_shown(e) || frozen.iter().any(|f| f.eq_ignore_ascii_case(&e.layer)) {
                continue;
            }
            if !e.geometry.is_infinite() && !overlaps(&doc.entity_bounds(e), &window) {
                continue;
            }
            if self.through.is_none() {
                self.viewport(&e.geometry);
            }
            // Annotative objects: at a viewport's scale through it, 1:1 on
            // a sheet, at the current annotation scale in model space.
            let scale = match &self.through {
                Some(t) => Some(1.0 / t.k),
                None if e.space != MODEL => Some(1.0),
                None => None,
            };
            let Some(e) = doc.shown_at(e, scale) else { continue };
            for s in doc.expanded_styled(&e) {
                self.styled(&s);
            }
        }
    }

    /// A viewport that's on: model space at its scale, cut to its frame
    /// (which plots as its own lines).
    fn viewport(&mut self, g: &'a Geometry) {
        let Geometry::Viewport {
            center,
            width,
            height,
            view_center,
            view_height,
            twist,
            frozen,
            on: true,
            clip: boundary,
            ..
        } = g
        else {
            return;
        };
        if *view_height <= 0.0 || *height <= 0.0 {
            return;
        }
        let k = height / view_height;
        let half = Point::new(width / 2.0, height / 2.0);
        // What it shows of model space: its frame, turned back by its twist.
        let frame = Aabb::from_points(*center - half, *center + half);
        let back =
            frame.corners().map(|c| *view_center + ((c - *center) * (1.0 / k)).rotated_about(Point::ORIGIN, -twist));
        let window = back.iter().fold(Aabb::from_points(back[0], back[0]), |b, p| b.union(Aabb::from_points(*p, *p)));
        let clip = Aabb::from_points(self.layout.to_paper(*center - half), self.layout.to_paper(*center + half));
        let sheet = std::mem::take(&mut self.items);
        self.through = Some(Through { center: *center, view_center: *view_center, k, twist: *twist, window });
        self.objects(self.doc.space_in_draw_order(MODEL), window, frozen);
        self.through = None;
        let items = std::mem::replace(&mut self.items, sheet);
        if !items.is_empty() {
            let shape = boundary.iter().map(|p| self.layout.to_paper(*p)).collect();
            self.items.push(Item::Clipped { clip, shape, items });
        }
    }

    /// A curve on paper, arcs split finely.
    fn path(&self, g: &Geometry) -> Vec<Point> {
        let mut points = Vec::new();
        for seg in g.segments() {
            let steps = match seg {
                Seg::Line(_) => 1,
                Seg::Arc(a) => arc_steps(a.radius * self.unit(), a.sweep.to_radians()),
            };
            let first = usize::from(!points.is_empty());
            for i in first..=steps {
                points.push(self.paper(seg.point_at(i as f64 / steps as f64)));
            }
        }
        points
    }

    fn push_stroke(&mut self, paths: Vec<Path>, width: f64, color: Rgb, wide: bool) {
        if paths.is_empty() {
            return;
        }
        // Runs of strokes alike share one item.
        if let Some(Item::Stroke { paths: last, width: w, color: c, wide: v }) = self.items.last_mut()
            && (*w, *c, *v) == (width, color, wide)
        {
            last.extend(paths);
            return;
        }
        self.items.push(Item::Stroke { paths, width, color, wide });
    }

    /// A path in the object's linetype: dashes scaled by LTSCALE and the
    /// plot scale; too fine to see, solid. Through a viewport they're as
    /// long as on the sheet (PSLTSCALE 1), whatever its scale.
    fn dashed(&mut self, points: Vec<Point>, closed: bool, s: &Styled, width: f64, color: Rgb) {
        let k = self.doc.ltscale() * self.layout.scale;
        let lt = self.doc.linetype(&s.linetype).filter(|l| !l.is_continuous() && l.length() * k >= 0.5);
        let Some(lt) = lt else {
            return self.push_stroke(vec![Path { points, closed }], width, color, false);
        };
        let mut points = points;
        if closed && let Some(&first) = points.first() {
            points.push(first);
        }
        let pattern: Vec<f64> = lt.pattern.iter().map(|d| d * k).collect();
        let paths = linetype::dashes(&points, &pattern, 1.0)
            .into_iter()
            .map(|run| Path { points: if run.len() == 1 { vec![run[0], run[0]] } else { run }, closed: false })
            .collect();
        self.push_stroke(paths, width, color, false);
        self.embedded(&points, &lt, k, width, color);
    }

    /// A complex linetype's shapes and texts along a path on the sheet,
    /// its pattern `k` millimeters to the unit: shapes, and text in SHX
    /// fonts, as strokes in the object's pen.
    fn embedded(&mut self, points: &[Point], lt: &oxidraft_model::Linetype, k: f64, width: f64, color: Rgb) {
        use oxidraft_model::{Attach, EmbeddedContent, TextLook};
        for (e, at, along) in linetype::embedded_along(points, lt, k) {
            let (angle, turned) = e.direction(along);
            match &e.content {
                EmbeddedContent::Shape { number, file } => {
                    let Some(shape) = crate::shx::shape(file, *number) else { continue };
                    let size = e.scale * k;
                    // Turned around its middle.
                    let middle = if turned { shape.middle() * (2.0 * size) } else { Point::ORIGIN };
                    let place = |p: &Point| at + (*p * size - middle).rotated_about(Point::ORIGIN, angle);
                    let paths = shape
                        .strokes
                        .iter()
                        .map(|s| Path { points: s.iter().map(place).collect(), closed: false })
                        .collect();
                    self.push_stroke(paths, width, color, false);
                }
                EmbeddedContent::Text { text, style } => {
                    let style = self.doc.text_style(style);
                    let height = e.scale * k * style.map_or(1.0, |s| if s.height > 0.0 { s.height } else { 1.0 });
                    let look = style.map(TextLook::of).unwrap_or_default();
                    // Turned around, its top right corner is where its start was.
                    let attach = if turned { Attach::TopRight } else { Attach::BottomLeft };
                    let g = Geometry::Text {
                        position: at,
                        height,
                        rotation: angle,
                        width: 0.0,
                        attach,
                        content: text.clone(),
                        look,
                    };
                    let font = style.map(|s| s.font.clone()).unwrap_or_default();
                    if let Some(shx) = crate::shx::shx_font(&font) {
                        let big = style.and_then(|s| crate::shx::shx_font(&s.big_font));
                        let paths = crate::shx::text_strokes(shx, big, &g)
                            .into_iter()
                            .map(|points| Path { points, closed: false })
                            .collect();
                        self.push_stroke(paths, width, color, false);
                    } else if !text.trim().is_empty() {
                        let Geometry::Text { look, .. } = g else { continue };
                        let wf = if look.width_factor > 0.0 { look.width_factor } else { 1.0 };
                        let size = height / 0.7;
                        let shift = if turned {
                            Point::new(font::typeface(&font).width(text) * wf * size, height)
                        } else {
                            Point::ORIGIN
                        };
                        self.items.push(Item::Text {
                            at: at - shift.rotated_about(Point::ORIGIN, angle),
                            rotation: angle,
                            size,
                            text: text.clone(),
                            color,
                            width_factor: wf,
                            oblique: look.oblique,
                            font,
                        });
                    }
                }
            }
        }
    }

    fn styled(&mut self, s: &Styled) {
        let color = self.settings.style.rgb(s.color);
        // A plot style table's lineweight for the color, else the object's.
        let width = match self.settings.style.lineweight(s.color) {
            Some(w) => w,
            None if self.settings.lineweights => s.lineweight.mm().unwrap_or(0.25),
            None => 0.0,
        };
        let g = &s.geometry;
        match g {
            // Unloaded images don't plot; frames do with IMAGEFRAME (PDFFRAME) 1.
            Geometry::Image { image, origin, u, v, clip, adjust } => {
                let paper = |q: Point| self.paper(q);
                let ring: Vec<Point> = if clip.len() >= 3 {
                    clip.clone()
                } else {
                    oxidraft_model::image_corners(*origin, *u, *v).to_vec()
                };
                let frame: Vec<Point> = ring.iter().map(|q| paper(*q)).collect();
                let (o, pu, pv) =
                    (paper(*origin), paper(*origin + *u) - paper(*origin), paper(*origin + *v) - paper(*origin));
                let paper_clip: Vec<Point> = clip.iter().map(|q| paper(*q)).collect();
                if let Some(picture) = (self.lookup)(image) {
                    let pdf = self.doc.image_def(image).is_some_and(|d| d.is_pdf());
                    // Adjusted (ADJUST): its own pixels, under a name of their own.
                    let shown = adjust.shown(pdf);
                    let name = if shown.is_plain() {
                        image.clone()
                    } else {
                        format!("{image}|{}-{}-{}-{}", shown.brightness, shown.contrast, shown.fade, shown.monochrome)
                    };
                    if !self.pictures.contains_key(&name) {
                        let picture = if shown.is_plain() {
                            picture
                        } else {
                            let mut rgba = picture.rgba.clone();
                            shown.apply(&mut rgba);
                            Arc::new(Picture { width: picture.width, height: picture.height, rgba })
                        };
                        self.pictures.insert(name.clone(), picture);
                    }
                    let gray = self.settings.style != crate::PlotStyle::None;
                    self.items.push(Item::Image { name, origin: o, u: pu, v: pv, clip: paper_clip, gray });
                }
                if self.doc.frame_of(image) == 1 {
                    self.push_stroke(vec![Path { points: frame, closed: true }], width, color, false);
                }
            }
            Geometry::Text { .. } => self.text(g, color, width),
            // White paper over what's under it, and its frame (WIPEOUTFRAME 1).
            Geometry::Wipeout { points } => {
                let polygon: Vec<Point> = points.iter().map(|p| self.paper(*p)).collect();
                self.items.push(Item::Fill { polygons: vec![polygon.clone()], color: [255, 255, 255] });
                if self.doc.wipeout_frame() == 1 {
                    self.push_stroke(vec![Path { points: polygon, closed: true }], width, color, false);
                }
            }
            Geometry::Hatch { .. } => self.hatch(g, color, width),
            Geometry::Point { position } => self.point(*position, color, width),
            Geometry::Polyline { vertices, closed }
                if vertices.iter().any(|v| v.start_width > 0.0 || v.end_width > 0.0) =>
            {
                self.wide(vertices, *closed, color);
            }
            _ if g.is_infinite() => {
                let Some(Seg::Line(line)) = g.segments().first().copied() else { return };
                let window = self.through.map_or(self.layout.window, |t| t.window);
                if let Some(c) = clip_segment(line, &window) {
                    self.dashed(vec![self.paper(c.start), self.paper(c.end)], false, s, width, color);
                }
            }
            _ => {
                let mut points = self.path(g);
                // A viewport's frame closes like a rectangle's.
                let closed = g.is_closed() || matches!(g, Geometry::Viewport { .. });
                if closed && points.len() > 2 && points[0].distance(points[points.len() - 1]) < 1e-9 {
                    points.pop();
                }
                if points.len() >= 2 {
                    self.dashed(points, closed, s, width, color);
                }
            }
        }
    }

    /// Text placed as the drawing area places it: the block anchored by its
    /// attachment between the first line's capitals and the last line's
    /// baseline, its lines set left, centered or right by it.
    fn text(&mut self, g: &Geometry, color: Rgb, pen: f64) {
        let Geometry::Text { height, rotation, attach, content, look, .. } = g else { return };
        let size = height / 0.7;
        let wf = if look.width_factor > 0.0 { look.width_factor } else { 1.0 };
        let style = self.doc.text_style(&look.style);
        let font = style.map(|s| s.font.clone()).unwrap_or_default();
        if look.needs_pieces(content) {
            let big = style.map(|s| s.big_font.clone()).unwrap_or_default();
            return self.formatted_text(g, &font, &big, color, pen);
        }
        // An SHX font's text plots as its strokes, in the object's pen.
        if let Some(shx) = crate::shx::shx_font(&font) {
            let big = style.and_then(|s| crate::shx::shx_font(&s.big_font));
            let paths: Vec<Path> = crate::shx::text_strokes(shx, big, g)
                .into_iter()
                .map(|s| Path { points: s.into_iter().map(|p| self.paper(p)).collect(), closed: false })
                .collect();
            if !paths.is_empty() {
                self.items.push(Item::Stroke { paths, width: pen, color, wide: false });
            }
            return;
        }
        let face = font::typeface(&font);
        let (fx, _) = attach.fractions();
        for (line, at) in font::placed_lines(face, g) {
            let back = Point::new(-fx * face.width(&line) * wf * size, 0.0);
            let item = Item::Text {
                at: self.paper(at + back.rotated_about(Point::ORIGIN, *rotation)),
                rotation: rotation + self.twist(),
                size: size * self.unit(),
                text: line,
                color,
                width_factor: wf,
                oblique: look.oblique,
                font: font.clone(),
            };
            self.items.push(item);
        }
    }

    /// MTEXT that changes its look inline: each piece in its own font,
    /// size, color, width and slant (an SHX one as strokes), underlined,
    /// overlined or struck through as it asks.
    fn formatted_text(&mut self, g: &Geometry, style_font: &str, big_font: &str, color: Rgb, pen: f64) {
        for piece in crate::rich::formatted_pieces(g, style_font, big_font) {
            let piece_color = piece.color.map_or(color, |c| self.settings.style.rgb(c));
            if piece.shx().is_some() {
                let paths: Vec<Path> = piece
                    .strokes()
                    .into_iter()
                    .map(|s| Path { points: s.into_iter().map(|p| self.paper(p)).collect(), closed: false })
                    .collect();
                self.push_stroke(paths, pen, piece_color, false);
            } else if !piece.text.trim().is_empty() {
                self.items.push(Item::Text {
                    at: self.paper(piece.at),
                    rotation: piece.rotation + self.twist(),
                    size: piece.height / 0.7 * self.unit(),
                    text: piece.text.clone(),
                    color: piece_color,
                    width_factor: piece.width_factor,
                    oblique: piece.oblique,
                    font: piece.font.clone(),
                });
            }
            let paths: Vec<Path> = piece
                .rules()
                .into_iter()
                .map(|(a, b)| Path { points: vec![self.paper(a), self.paper(b)], closed: false })
                .collect();
            self.push_stroke(paths, pen, piece_color, false);
        }
    }

    fn hatch(&mut self, g: &Geometry, color: Rgb, width: f64) {
        let Geometry::Hatch { loops, pattern, scale, angle, origin } = g else { return };
        let polys = hatch::polygons(loops);
        if let HatchPattern::Gradient { kind, from, to } = *pattern {
            // Small triangles, each in the color halfway through it.
            let (from, to) = (self.settings.style.rgb(from), self.settings.style.rgb(to));
            for t in hatch::gradient_triangles(&polys, kind, *angle) {
                let mid = (t[0].1 + t[1].1 + t[2].1) / 3.0;
                let polygon = t.iter().map(|(p, _)| self.paper(*p)).collect();
                self.items.push(Item::Fill { polygons: vec![polygon], color: hatch::blend_rgb(from, to, mid) });
            }
        } else if *pattern == HatchPattern::Solid {
            let polygons = polys.iter().map(|p| p.iter().map(|q| self.paper(*q)).collect()).collect();
            self.items.push(Item::Fill { polygons, color });
        } else if let Some(lines) = hatch::pattern_lines(&polys, *pattern, *scale, *angle, *origin, None, 200_000) {
            let paths =
                lines.into_iter().map(|(a, b)| Path { points: vec![self.paper(a), self.paper(b)], closed: false });
            self.push_stroke(paths.collect(), width, color, false);
        }
    }

    /// A point in the PDMODE style; PDSIZE is relative to the plotted area.
    fn point(&mut self, at: Point, color: Rgb, width: f64) {
        let (mode, size) = (self.doc.pdmode(), self.doc.pdsize());
        let area = self.layout.window.height() * self.layout.scale;
        let full = match size {
            s if s > 0.0 => s * self.unit(),
            s if s < 0.0 => area * -s / 100.0,
            _ => area * 0.05,
        };
        let (c, h) = (self.paper(at), full / 2.0);
        let p = |x: f64, y: f64| c + Point::new(x, y);
        let open = |points: Vec<Point>| Path { points, closed: false };
        let mut paths = match mode & 31 {
            0 => vec![open(vec![c, c])],
            2 => vec![open(vec![p(-h, 0.0), p(h, 0.0)]), open(vec![p(0.0, -h), p(0.0, h)])],
            3 => vec![open(vec![p(-h, -h), p(h, h)]), open(vec![p(-h, h), p(h, -h)])],
            4 => vec![open(vec![c, p(0.0, h)])],
            _ => Vec::new(),
        };
        if mode & 32 != 0 {
            let n = arc_steps(h, std::f64::consts::TAU);
            let ring = (0..n).map(|i| c.polar(h, 360.0 * i as f64 / n as f64)).collect();
            paths.push(Path { points: ring, closed: true });
        }
        if mode & 64 != 0 {
            paths.push(Path { points: vec![p(-h, -h), p(h, -h), p(h, h), p(-h, h)], closed: true });
        }
        // A dot needs some width to show.
        self.push_stroke(paths, if mode & 31 == 0 { width.max(0.25) } else { width }, color, false);
    }

    /// Wide polylines plot filled: one width throughout as a wide line,
    /// tapers as a band per segment.
    fn wide(&mut self, vertices: &[Vertex], closed: bool, color: Rgb) {
        let g = Geometry::Polyline { vertices: vertices.to_vec(), closed };
        if let Some(w) = constant_width(vertices) {
            let mut points = self.path(&g);
            if closed && points.len() > 2 && points[0].distance(points[points.len() - 1]) < 1e-9 {
                points.pop();
            }
            self.push_stroke(vec![Path { points, closed }], w * self.unit(), color, true);
            return;
        }
        let mut polygons = Vec::new();
        for (seg, v) in g.segments().iter().zip(vertices) {
            let steps = match seg {
                Seg::Line(_) => 1,
                Seg::Arc(a) => arc_steps(a.radius * self.unit(), a.sweep.to_radians()),
            };
            let (mut left, mut right) = (Vec::new(), Vec::new());
            for i in 0..=steps {
                let t = i as f64 / steps as f64;
                let half = (v.start_width + (v.end_width - v.start_width) * t) / 2.0;
                let (p, d) = (seg.point_at(t), seg.tangent_at(t));
                let n = Point::new(-d.y, d.x) * half;
                left.push(self.paper(p + n));
                right.push(self.paper(p - n));
            }
            right.reverse();
            left.extend(right);
            polygons.push(left);
        }
        self.items.push(Item::Fill { polygons, color });
    }
}

/// The sheet `settings` plot `space` of `doc` on (model space, or a
/// layout with model space through its viewports), or `None` when there's
/// nothing to plot; images draw as nothing. Objects plot in draw order, as
/// on screen.
pub fn render(doc: &Document, space: Space, settings: &PlotSettings) -> Option<Sheet> {
    render_with_pictures(doc, space, settings, &|_| None)
}

/// Like [`render`], with images showing the pictures `lookup` has for
/// them (loaded ones).
pub fn render_with_pictures(
    doc: &Document,
    space: Space,
    settings: &PlotSettings,
    lookup: &dyn Fn(&str) -> Option<Arc<Picture>>,
) -> Option<Sheet> {
    let layout = settings.layout(doc, space)?;
    let mut plotter =
        Plotter { doc, settings, layout, items: Vec::new(), lookup, pictures: HashMap::new(), through: None };
    plotter.objects(doc.space_in_draw_order(space), layout.window, &[]);
    Some(Sheet { layout, items: plotter.items, pictures: plotter.pictures })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::{PlotArea, PlotScale, PlotStyle};
    use oxidraft_model::{Attach, Color, Layer, Lineweight};

    fn settings(window: Aabb) -> PlotSettings {
        PlotSettings {
            area: PlotArea::Window(window),
            scale: PlotScale::Custom { mm: 1.0, units: 1.0 },
            center: false,
            ..PlotSettings::default()
        }
    }

    #[test]
    fn lines_land_on_the_paper_in_their_color_and_weight() {
        let mut doc = Document::new();
        doc.add_layer(Layer::new("Red", 1));
        let id = doc.add_on_layer(
            Geometry::Line { start: Point::ORIGIN, end: Point::new(10.0, 0.0) },
            "Red",
            Color::ByLayer,
        );
        doc.update(id, |e| e.lineweight = Lineweight::Hundredths(50));
        doc.add(Geometry::Circle { center: Point::new(50.0, 50.0), radius: 5.0 });
        let window = Aabb::from_points(Point::ORIGIN, Point::new(100.0, 100.0));
        let sheet = render(&doc, MODEL, &settings(window)).unwrap();
        let Item::Stroke { paths, width, color, .. } = &sheet.items[0] else { panic!() };
        assert_eq!((*width, *color), (0.5, [255, 0, 0]));
        assert_eq!(paths[0].points, vec![Point::new(5.0, 5.0), Point::new(15.0, 5.0)]);
        // Color 7 plots black; the circle is closed and smooth to 0.01 mm.
        let Item::Stroke { paths, color, .. } = &sheet.items[1] else { panic!() };
        assert_eq!(*color, [0, 0, 0]);
        assert!(paths[0].closed && paths[0].points.len() >= 40);
        // Monochrome, without lineweights.
        let mono = PlotSettings { style: PlotStyle::Monochrome, lineweights: false, ..settings(window) };
        let Item::Stroke { width, color, .. } = &render(&doc, MODEL, &mono).unwrap().items[0] else { panic!() };
        assert_eq!((*width, *color), (0.0, [0, 0, 0]));
    }

    #[test]
    fn annotative_text_plots_at_each_viewports_scale() {
        let mut doc = Document::new();
        let text = doc.add(Geometry::Text {
            look: Default::default(),
            position: Point::new(500.0, 0.0),
            height: 2.5,
            rotation: 0.0,
            width: 0.0,
            attach: oxidraft_model::Attach::BottomLeft,
            content: "ROOM".into(),
        });
        doc.set_annotative(text, true);
        doc.set_anno_scale(10.0, true);
        let paper = oxidraft_model::Paper { width: 297.0, height: 210.0, millimeters: true, ..Default::default() };
        let space = doc.add_layout(oxidraft_model::layout::Layout { id: 0, name: "L".into(), tab_order: 1, paper });
        doc.set_space(space);
        // A 1:10 viewport: the text 2.5 mm tall on paper.
        doc.add(Geometry::Viewport {
            center: Point::new(150.0, 100.0),
            width: 100.0,
            height: 50.0,
            view_center: Point::new(500.0, 0.0),
            view_height: 500.0,
            twist: 0.0,
            frozen: Vec::new(),
            locked: false,
            on: true,
            clip: Vec::new(),
        });
        doc.set_space(MODEL);
        let settings = PlotSettings { area: PlotArea::Layout, ..PlotSettings::default() };
        let size = |doc: &Document| {
            let sheet = render(doc, space, &settings).unwrap();
            let Some(Item::Clipped { items, .. }) = sheet.items.iter().find(|i| matches!(i, Item::Clipped { .. }))
            else {
                return None;
            };
            items.iter().find_map(|i| if let Item::Text { size, .. } = i { Some(*size) } else { None })
        };
        let at_10 = size(&doc).expect("the text, through the viewport");
        // Sized for 1:1 in model space now: the 1:10 viewport still shows it 1:10.
        doc.set_anno_scale(1.0, true);
        let at_1 = size(&doc).unwrap();
        assert!((at_10 - at_1).abs() < 1e-9, "{at_10} {at_1}");
        // Not supporting the viewport's scale, and ANNOALLVISIBLE off: hidden.
        doc.update(text, |e| {
            if let Some(a) = e.annotative.as_mut() {
                a.scales = vec![1.0];
            }
        });
        doc.set_anno_all_visible(false);
        assert_eq!(size(&doc), None);
    }

    #[test]
    fn a_layout_plots_its_sheet_and_model_space_through_its_viewports() {
        let mut doc = Document::new();
        doc.add_layer(Layer::new("Trees", 3));
        doc.add(Geometry::Line { start: Point::new(0.0, 0.0), end: Point::new(1000.0, 0.0) });
        doc.add_on_layer(Geometry::Circle { center: Point::new(500.0, 0.0), radius: 50.0 }, "Trees", Color::ByLayer);
        let paper = oxidraft_model::Paper {
            width: 297.0,
            height: 210.0,
            margins: [10.0, 10.0, 10.0, 10.0],
            millimeters: true,
            ..Default::default()
        };
        let space = doc.add_layout(oxidraft_model::layout::Layout { id: 0, name: "L".into(), tab_order: 1, paper });
        doc.set_space(space);
        doc.add(Geometry::Line { start: Point::new(0.0, 0.0), end: Point::new(277.0, 0.0) });
        // 1:10, showing model 0..1000 x -250..250 in 100 x 50 at 150, 100.
        let viewport = doc.add(Geometry::Viewport {
            center: Point::new(150.0, 100.0),
            width: 100.0,
            height: 50.0,
            view_center: Point::new(500.0, 0.0),
            view_height: 500.0,
            twist: 0.0,
            frozen: vec!["Trees".into()],
            locked: false,
            on: true,
            clip: Vec::new(),
        });
        doc.set_space(MODEL);
        let settings = PlotSettings { area: PlotArea::Layout, ..PlotSettings::default() };
        let sheet = render(&doc, space, &settings).unwrap();
        assert_eq!((sheet.layout.width, sheet.layout.height), (297.0, 210.0));
        // The sheet's line, at its place on paper (origin 10 mm in).
        let Item::Stroke { paths, .. } = &sheet.items[0] else { panic!("{:?}", sheet.items[0]) };
        assert_eq!(paths[0].points, vec![Point::new(10.0, 10.0), Point::new(287.0, 10.0)]);
        // Model space through the viewport, cut to its frame; Trees frozen there.
        let Item::Clipped { clip, items, .. } = &sheet.items[1] else { panic!("{:?}", sheet.items[1]) };
        assert_eq!(*clip, Aabb::from_points(Point::new(110.0, 85.0), Point::new(210.0, 135.0)));
        assert_eq!(items.len(), 1, "the line, not the frozen circle");
        let Item::Stroke { paths, .. } = &items[0] else { panic!() };
        assert!(paths[0].points[0].approx_eq(Point::new(110.0, 110.0)));
        assert!(paths[0].points[1].approx_eq(Point::new(210.0, 110.0)));
        // Then the viewport's own frame.
        assert!(matches!(&sheet.items[2], Item::Stroke { paths, .. } if paths[0].closed), "{:?}", sheet.items.get(2));
        // Twisted a quarter turn, the model's line stands up in the frame.
        doc.update(viewport, |e| {
            if let Geometry::Viewport { twist, .. } = &mut e.geometry {
                *twist = 90.0;
            }
        });
        let sheet = render(&doc, space, &settings).unwrap();
        let Item::Clipped { items, .. } = &sheet.items[1] else { panic!("{:?}", sheet.items[1]) };
        let Item::Stroke { paths, .. } = &items[0] else { panic!() };
        let (a, b) = (paths[0].points[0], paths[0].points[1]);
        assert!((a.x - 160.0).abs() < 1e-9 && (b.x - 160.0).abs() < 1e-9, "{a:?} {b:?}");
        assert!(((a.y - b.y).abs() - 100.0).abs() < 1e-9);
        // A viewport turned off shows nothing through it.
        doc.update(viewport, |e| {
            if let Geometry::Viewport { on, .. } = &mut e.geometry {
                *on = false;
            }
        });
        let sheet = render(&doc, space, &settings).unwrap();
        assert!(!sheet.items.iter().any(|i| matches!(i, Item::Clipped { .. })));
    }

    #[test]
    fn dashes_text_and_wide_polylines() {
        let mut doc = Document::new();
        let id = doc.add(Geometry::Line { start: Point::ORIGIN, end: Point::new(50.0, 0.0) });
        doc.update(id, |e| e.linetype = "DASHED".into());
        doc.add(Geometry::Text {
            look: Default::default(),
            position: Point::new(10.0, 20.0),
            height: 3.5,
            rotation: 0.0,
            width: 0.0,
            attach: Attach::BottomLeft,
            content: "A\\PB".into(),
        });
        doc.add(Geometry::Polyline {
            vertices: vec![
                Vertex::at(Point::new(0.0, 40.0)).with_widths(2.0, 2.0),
                Vertex::at(Point::new(20.0, 40.0)).with_widths(2.0, 2.0),
            ],
            closed: false,
        });
        let sheet = render(&doc, MODEL, &settings(Aabb::from_points(Point::ORIGIN, Point::new(60.0, 60.0)))).unwrap();
        // DASHED is 12.7 on, 6.35 off: three dashes in 50.
        let Item::Stroke { paths, .. } = &sheet.items[0] else { panic!() };
        assert_eq!(paths.len(), 3);
        assert!(paths[1].points[0].approx_eq(Point::new(5.0 + 19.05, 5.0)));
        // Two lines; the last one's baseline sits on the insertion point.
        let texts: Vec<&Item> = sheet.items.iter().filter(|i| matches!(i, Item::Text { .. })).collect();
        assert_eq!(texts.len(), 2);
        let Item::Text { at, size, .. } = texts[1] else { panic!() };
        assert!(at.approx_eq(Point::new(15.0, 25.0)) && (size - 5.0).abs() < 1e-9);
        assert!(matches!(sheet.items.last(), Some(Item::Stroke { width: 2.0, wide: true, .. })));
    }

    #[test]
    fn a_texts_lines_plot_aligned_as_its_attached() {
        // Where the lines start and end on the paper (5 in, at 1:1).
        let ends = |attach: Attach| {
            let mut doc = Document::new();
            doc.add(Geometry::Text {
                look: Default::default(),
                position: Point::new(30.0, 20.0),
                height: 3.5,
                rotation: 0.0,
                width: 0.0,
                attach,
                content: "WWW\\Pi".into(),
            });
            let area = Aabb::from_points(Point::ORIGIN, Point::new(60.0, 60.0));
            let sheet = render(&doc, MODEL, &settings(area)).unwrap();
            let face = font::typeface(&doc.text_style("Standard").unwrap().font);
            let ends = sheet.items.iter().filter_map(|i| match i {
                Item::Text { at, size, text, .. } => Some((at.x, at.x + face.width(text) * size)),
                _ => None,
            });
            ends.collect::<Vec<_>>()
        };
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(ends(Attach::TopLeft).iter().all(|e| near(e.0, 35.0)));
        assert!(ends(Attach::TopRight).iter().all(|e| near(e.1, 35.0)));
        let center = ends(Attach::TopCenter);
        assert!(center.len() == 2 && center.iter().all(|e| near((e.0 + e.1) / 2.0, 35.0)), "{center:?}");
    }

    #[test]
    fn complex_linetypes_plot_their_shapes_and_texts() {
        use oxidraft_model::{Embedded, EmbeddedContent, EmbeddedTurn, Linetype, TextStyle};
        let mut doc = Document::new();
        let labels = TextStyle { name: "Labels".into(), font: "arial.ttf".into(), ..TextStyle::standard() };
        doc.set_text_style(labels).unwrap();
        // GAS where a gap ends, level, a little back and down.
        let gas = Linetype {
            embedded: vec![Embedded {
                element: 1,
                content: EmbeddedContent::Text { text: "GAS".into(), style: "Labels".into() },
                scale: 2.5,
                rotation: 0.0,
                turn: EmbeddedTurn::Absolute,
                offset: Point::new(-2.5, -1.25),
            }],
            ..Linetype::new("GAS_LINE", "", &[12.7, -5.08, -6.35])
        };
        // A tick 1 up and 1 down from a shape file of its own, halfway.
        let dir = std::env::temp_dir().join(format!("oxidraft-ltype-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plot_tick_test.shx");
        let tick = [b"TICK\0".as_slice(), &[0x14, 2, 0x1C, 1, 0x1C, 0]].concat();
        let mut data = b"AutoCAD-86 shapes 1.0\r\n\x1A".to_vec();
        for v in [1u16, 1, 1, 1, tick.len() as u16] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        data.extend_from_slice(&tick);
        std::fs::write(&file, data).unwrap();
        let ticks = Linetype {
            embedded: vec![Embedded {
                element: 0,
                content: EmbeddedContent::Shape { number: 1, file: file.to_string_lossy().into_owned() },
                scale: 2.0,
                rotation: 0.0,
                turn: EmbeddedTurn::Relative,
                offset: Point::ORIGIN,
            }],
            ..Linetype::new("TICKS", "", &[5.0, 5.0])
        };
        for (lt, y) in [(&gas, 0.0), (&ticks, 20.0)] {
            doc.define_linetype(lt.clone());
            let id = doc.add(Geometry::Line { start: Point::new(0.0, y), end: Point::new(50.0, y) });
            doc.update(id, |e| e.linetype = lt.name.clone());
        }
        let sheet = render(&doc, MODEL, &settings(Aabb::from_points(Point::ORIGIN, Point::new(60.0, 60.0)))).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        // The pattern is 24.13 long: GAS at 17.78 and 41.91, the paper 5 in.
        let texts: Vec<(String, Point, f64)> = sheet
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text { text, at, size, .. } => Some((text.clone(), *at, *size)),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert!(texts[0].1.approx_eq(Point::new(5.0 + 15.28, 5.0 - 1.25)), "{texts:?}");
        assert!(texts[1].1.approx_eq(Point::new(5.0 + 39.41, 5.0 - 1.25)), "{texts:?}");
        assert!(texts.iter().all(|t| t.0 == "GAS" && (t.2 - 2.5 / 0.7).abs() < 1e-9));
        // Ticks 2 up and 2 down where each 5 long dash ends: at 5, 15, … 45.
        let ticks: Vec<Point> = sheet
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Stroke { paths, .. } => Some(paths),
                _ => None,
            })
            .flatten()
            .filter(|p| p.points.len() == 2 && (p.points[0].x - p.points[1].x).abs() < 1e-9)
            .map(|p| p.points[1])
            .collect();
        assert_eq!(ticks.len(), 10, "{ticks:?}");
        assert!(ticks[0].approx_eq(Point::new(10.0, 27.0)) && ticks[1].approx_eq(Point::new(10.0, 23.0)), "{ticks:?}");
    }

    #[test]
    fn mtext_plots_its_inline_fonts_heights_and_colors() {
        let mut doc = Document::new();
        doc.add(Geometry::Text {
            look: Default::default(),
            position: Point::new(10.0, 20.0),
            height: 3.5,
            rotation: 0.0,
            width: 0.0,
            attach: Attach::BottomLeft,
            content: "Plain {\\H2x;\\C1;\\LBig\\l} end".into(),
        });
        let sheet = render(&doc, MODEL, &settings(Aabb::from_points(Point::ORIGIN, Point::new(60.0, 60.0)))).unwrap();
        let texts: Vec<(String, f64, Rgb, Point)> = sheet
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text { text, size, color, at, .. } => Some((text.clone(), *size, *color, *at)),
                _ => None,
            })
            .collect();
        let words: Vec<&str> = texts.iter().map(|t| t.0.as_str()).collect();
        assert_eq!(words, ["Plain ", "Big", " end"]);
        assert!((texts[1].1 - 2.0 * texts[0].1).abs() < 1e-9, "twice the height");
        assert_ne!(texts[1].2, texts[0].2, "in red");
        assert!(texts[0].3.x < texts[1].3.x && texts[1].3.x < texts[2].3.x, "one after the other");
        assert!((texts[0].3.y - texts[1].3.y).abs() < 1e-9, "on one baseline");
        // Big is underlined, in its color.
        assert!(sheet.items.iter().any(|i| matches!(i, Item::Stroke { color, paths, .. }
            if *color == texts[1].2 && paths.len() == 1 && paths[0].points.len() == 2)));
    }
}
