//! A dimension as the file it's from shows it. AutoCAD keeps each one's
//! lines, arrowheads and text in a block of its own (`*D1`, …) and shows
//! that until the dimension changes; so does Oxidraft. What it can't draw
//! itself (an office's own arrowhead, fractions, tolerances) then looks
//! right as long as nobody touches it.

use std::sync::Arc;

use oxidraft_geom::Point;

use crate::annotation::{DimStyle, Inspection, dim_style};
use crate::entity::{Color, Geometry};

/// What a dimension of another kind than linear has of its own (a linear
/// one's is in its [`DimExtra`](crate::annotation::DimExtra)).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DimOwn {
    /// Its own style, where that isn't the drawing's.
    pub style: Option<DimStyle>,
    pub picture: Option<Arc<DimPicture>>,
}

impl DimOwn {
    /// `None` for nothing.
    pub fn boxed(self) -> Option<Box<Self>> {
        (self != Self::default()).then(|| Box::new(self))
    }
}

impl From<DimStyle> for DimOwn {
    fn from(style: DimStyle) -> Self {
        Self { style: Some(style), picture: None }
    }
}

/// What's drawn, and what it was drawn for.
#[derive(Debug, Clone, PartialEq)]
pub struct DimPicture {
    of: Measured,
    style: DimStyle,
    /// ByBlock is the dimension's own color.
    parts: Vec<(Geometry, Color)>,
}

/// All that a dimension's look goes by, but for its style.
#[derive(Debug, Clone, PartialEq)]
struct Measured {
    points: Vec<Point>,
    numbers: Vec<f64>,
    text: Option<String>,
    inspection: Option<Inspection>,
}

impl Measured {
    fn new(g: &Geometry) -> Option<Measured> {
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let mut inspection = None;
        let (points, numbers, text) = match g {
            Geometry::Dimension { p1, p2, line, rotation, aligned, text, scale, extra } => {
                inspection.clone_from(&extra.inspection);
                let mut points = vec![*p1, *p2, *line];
                points.extend(extra.text_at.iter().chain(&extra.jog));
                points.extend(extra.breaks.iter().flat_map(|(a, b)| [*a, *b]));
                let marks = [extra.text_at.is_some(), extra.jog.is_some()].map(flag);
                let angles = [extra.text_angle, extra.oblique].map(|a| a.unwrap_or(f64::MAX));
                let turn = if *aligned { 0.0 } else { *rotation };
                (points, [&marks[..], &angles, &[turn, flag(*aligned), *scale]].concat(), text)
            }
            Geometry::RadialDimension { center, point, text_at, diameter, text, scale, .. } => {
                (vec![*center, *point, *text_at], vec![flag(*diameter), *scale], text)
            }
            Geometry::AngularDimension { vertex, p1, p2, arc, text, scale, .. } => {
                (vec![*vertex, *p1, *p2, *arc], vec![*scale], text)
            }
            // It says where it is: moved, it says something else.
            Geometry::OrdinateDimension { feature, leader_end, x_datum, text, scale, .. } => {
                (vec![*feature, *leader_end], vec![feature.x, feature.y, flag(*x_datum), *scale], text)
            }
            Geometry::ArcLengthDimension {
                center, radius, start_angle, end_angle, dim_radius, text, scale, ..
            } => (vec![*center], vec![*radius, *start_angle, *end_angle, *dim_radius, *scale], text),
            Geometry::JoggedDimension { center, point, center_override, jog, text, scale, .. } => {
                (vec![*center, *point, *center_override, *jog], vec![*scale], text)
            }
            _ => return None,
        };
        Some(Measured { points, numbers, text: text.clone(), inspection })
    }

    /// How far `other` is from this one, if it's the same moved.
    fn moved(&self, other: &Measured) -> Option<Point> {
        let by = *other.points.first()? - *self.points.first()?;
        let far = other.points.iter().map(|p| p.x.abs().max(p.y.abs())).fold(1.0, f64::max);
        let near = |a: f64, b: f64| (a - b).abs() <= far * 1e-10;
        let same = self.points.len() == other.points.len()
            && self.numbers.len() == other.numbers.len()
            && self.points.iter().zip(&other.points).all(|(a, b)| near(a.x + by.x, b.x) && near(a.y + by.y, b.y))
            && self.numbers.iter().zip(&other.numbers).all(|(a, b)| near(*a, *b))
            && self.text == other.text
            && self.inspection == other.inspection;
        same.then_some(by)
    }
}

impl DimPicture {
    /// `parts` as what `g` looks like in the style in effect. `None` if
    /// it isn't a dimension, or is drawn like that anyway.
    pub fn new(g: &Geometry, parts: Vec<(Geometry, Color)>) -> Option<Self> {
        let of = Measured::new(g)?;
        if parts.is_empty() || g.primitives().is_some_and(|own| same_look(&own, &parts)) {
            return None;
        }
        Some(Self { of, style: Self::style_of(g), parts })
    }

    /// The style `g` is drawn in. Being annotative doesn't show.
    fn style_of(g: &Geometry) -> DimStyle {
        DimStyle { annotative: false, ..g.in_dim_style(dim_style) }
    }

    /// The parts, where `g` is now, if it's still as it was drawn.
    pub(crate) fn parts(&self, g: &Geometry) -> Option<Vec<(Geometry, Color)>> {
        if Self::style_of(g) != self.style {
            return None;
        }
        let by = self.of.moved(&Measured::new(g)?)?;
        if by == Point::ORIGIN {
            return Some(self.parts.clone());
        }
        Some(self.parts.iter().map(|(g, c)| (g.translated(by), *c)).collect())
    }
}

/// Whether what Oxidraft draws is what the file has.
fn same_look(own: &[Geometry], file: &[(Geometry, Color)]) -> bool {
    let sizes = own.iter().map(|g| g.bounds()).map(|b| b.min.distance(b.max));
    let tol = sizes.fold(0.0, f64::max) * 1e-6;
    let near = |a: Point, b: Point| a.distance(b) <= tol;
    let same = |a: &Geometry, b: &Geometry| match (a, b) {
        (Geometry::Line { start: a, end: b }, Geometry::Line { start: c, end: d }) => {
            near(*a, *c) && near(*b, *d) || near(*a, *d) && near(*b, *c)
        }
        (Geometry::Circle { center: a, radius: r }, Geometry::Circle { center: b, radius: q }) => {
            near(*a, *b) && (r - q).abs() <= tol
        }
        (Geometry::Arc { radius: r, .. }, Geometry::Arc { radius: q, .. }) => {
            let ends = |g: &Geometry| {
                let Geometry::Arc { center, radius, start_angle, end_angle } = g else { return [Point::ORIGIN; 2] };
                [center.polar(*radius, *start_angle), center.polar(*radius, *end_angle)]
            };
            let (a, b) = (ends(a), ends(b));
            (r - q).abs() <= tol && near(a[0], b[0]) && near(a[1], b[1])
        }
        (Geometry::Polyline { vertices: a, closed: c }, Geometry::Polyline { vertices: b, closed: d }) => {
            c == d
                && a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| near(a.point, b.point) && (a.start_width - b.start_width).abs() <= tol)
        }
        (Geometry::Hatch { loops: a, .. }, Geometry::Hatch { loops: b, .. }) => {
            let corners = |loops: &[Vec<crate::Vertex>]| loops.iter().flatten().map(|v| v.point).collect::<Vec<_>>();
            let (a, b) = (corners(a), corners(b));
            a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| near(*p, *q)))
        }
        (
            Geometry::Text { position: a, height: h, rotation: r, attach: i, content: s, look: l, .. },
            Geometry::Text { position: b, height: k, rotation: q, attach: j, content: t, look: m, .. },
        ) => {
            let turned = (r - q).rem_euclid(360.0);
            near(*a, *b)
                && (h - k).abs() <= tol
                && turned.min(360.0 - turned) < 1e-3
                && (i, s) == (j, t)
                && l.style == m.style
        }
        _ => false,
    };
    own.len() == file.len()
        && file.iter().all(|(_, c)| *c == Color::ByBlock)
        && own.iter().all(|a| file.iter().any(|(b, _)| same(a, b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::{DimExtra, with_dim_style};

    fn dimension() -> Geometry {
        Geometry::Dimension {
            p1: Point::ORIGIN,
            p2: Point::new(100.0, 0.0),
            line: Point::new(100.0, 20.0),
            rotation: 0.0,
            aligned: false,
            text: None,
            scale: 1.0,
            extra: Box::new(DimExtra::default()),
        }
    }

    /// Drawn as one line, in red.
    fn pictured() -> Geometry {
        let mut g = dimension();
        let line = Geometry::Line { start: Point::new(0.0, 20.0), end: Point::new(100.0, 20.0) };
        let picture = DimPicture::new(&g, vec![(line, Color::Index(1))]).unwrap();
        g.set_dim_picture(Some(Arc::new(picture)));
        g
    }

    #[test]
    fn it_shows_until_the_dimension_changes() {
        let g = pictured();
        assert_eq!(g.primitives().unwrap().len(), 1);
        let moved = g.translated(Point::new(5.0e6, 3.0));
        let shown = moved.colored_primitives().unwrap();
        let [(Geometry::Line { start, .. }, Color::Index(1))] = shown.as_slice() else { panic!("{shown:?}") };
        assert!(start.distance(Point::new(5.0e6, 23.0)) < 1e-6);
        // Its points, its text, its style or the drawing's, its size, or
        // the way it lies: drawn anew.
        let anew = |g: &Geometry| g.primitives().unwrap().len() > 1;
        let changed = |f: fn(&mut Geometry)| {
            let mut g = pictured();
            f(&mut g);
            anew(&g)
        };
        assert!(changed(|g| if let Geometry::Dimension { p2, .. } = g {
            p2.x = 90.0;
        }));
        assert!(changed(|g| if let Geometry::Dimension { text, .. } = g {
            *text = Some("A".into());
        }));
        assert!(changed(|g| if let Geometry::Dimension { scale, .. } = g {
            *scale = 2.0;
        }));
        assert!(changed(|g| if let Geometry::Dimension { extra, .. } = g {
            extra.text_at = Some(Point::new(20.0, 20.0));
        }));
        assert!(changed(|g| {
            g.set_own_dim_style(Some(DimStyle { decimals: 0, ..Default::default() }));
        }));
        assert!(with_dim_style(DimStyle { decimals: 0, ..Default::default() }, || anew(&g)));
        assert!(anew(&g.rotated(Point::ORIGIN, 90.0)));
        assert!(!anew(&g.clone()));
    }

    #[test]
    fn one_drawn_the_same_anyway_needs_no_picture() {
        let g = dimension();
        let own: Vec<_> = g.primitives().unwrap().into_iter().map(|g| (g, Color::ByBlock)).collect();
        assert!(DimPicture::new(&g, own.clone()).is_none());
        assert!(DimPicture::new(&g, Vec::new()).is_none());
        let mut without_arrow = own.clone();
        without_arrow.retain(|(g, _)| !matches!(g, Geometry::Hatch { .. }));
        assert!(DimPicture::new(&g, without_arrow).is_some());
        let mut red = own;
        red[0].1 = Color::Index(1);
        assert!(DimPicture::new(&g, red).is_some());
    }
}
