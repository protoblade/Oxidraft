//! Dimensions' arrowheads (DIMBLK, DIMBLK1, DIMBLK2): AutoCAD's twenty,
//! each drawn as its block there is.

use oxidraft_geom::Point;

use crate::annotation::arrowhead;
use crate::entity::{Geometry, Vertex};
use crate::hatch::HatchPattern;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DimArrow {
    #[default]
    ClosedFilled,
    ClosedBlank,
    Closed,
    Dot,
    ArchTick,
    Oblique,
    Open,
    Origin,
    Origin2,
    Open90,
    Open30,
    DotSmall,
    DotBlank,
    Small,
    BoxBlank,
    BoxFilled,
    DatumBlank,
    DatumFilled,
    Integral,
    None,
}

impl DimArrow {
    pub const ALL: [DimArrow; 20] = [
        DimArrow::ClosedFilled,
        DimArrow::ClosedBlank,
        DimArrow::Closed,
        DimArrow::Dot,
        DimArrow::ArchTick,
        DimArrow::Oblique,
        DimArrow::Open,
        DimArrow::Origin,
        DimArrow::Origin2,
        DimArrow::Open90,
        DimArrow::Open30,
        DimArrow::DotSmall,
        DimArrow::DotBlank,
        DimArrow::Small,
        DimArrow::BoxBlank,
        DimArrow::BoxFilled,
        DimArrow::DatumBlank,
        DimArrow::DatumFilled,
        DimArrow::Integral,
        DimArrow::None,
    ];

    /// Its block's name; empty for the closed filled one, which needs none.
    pub fn block_name(self) -> &'static str {
        match self {
            DimArrow::ClosedFilled => "",
            DimArrow::ClosedBlank => "_ClosedBlank",
            DimArrow::Closed => "_Closed",
            DimArrow::Dot => "_Dot",
            DimArrow::ArchTick => "_ArchTick",
            DimArrow::Oblique => "_Oblique",
            DimArrow::Open => "_Open",
            DimArrow::Origin => "_Origin",
            DimArrow::Origin2 => "_Origin2",
            DimArrow::Open90 => "_Open90",
            DimArrow::Open30 => "_Open30",
            DimArrow::DotSmall => "_DotSmall",
            DimArrow::DotBlank => "_DotBlank",
            DimArrow::Small => "_Small",
            DimArrow::BoxBlank => "_BoxBlank",
            DimArrow::BoxFilled => "_BoxFilled",
            DimArrow::DatumBlank => "_DatumBlank",
            DimArrow::DatumFilled => "_DatumFilled",
            DimArrow::Integral => "_Integral",
            DimArrow::None => "_None",
        }
    }

    /// The one a block's name stands for, with or without its underscore;
    /// a drawing's own arrowhead is taken for a closed filled one.
    pub fn from_block_name(name: &str) -> Self {
        let name = name.trim().trim_start_matches('_');
        Self::ALL
            .into_iter()
            .find(|a| *a != DimArrow::ClosedFilled && a.block_name()[1..].eq_ignore_ascii_case(name))
            .unwrap_or_default()
    }

    /// Drawn across the dimension line's end, which reaches the extension
    /// line, rather than in place of it.
    pub(crate) fn is_across(self) -> bool {
        use DimArrow::*;
        matches!(self, ArchTick | Oblique | DotSmall | Small | Integral | None)
    }

    /// How much of the dimension line it takes the place of, in its sizes.
    pub(crate) fn covers(self) -> f64 {
        if self.is_across() { 0.0 } else { 1.0 }
    }

    /// Its lines and fills with its tip at `tip`, `into` the unit direction
    /// from there back along the dimension line. Nothing of size 0.
    pub fn parts(self, tip: Point, into: Point, size: f64) -> Vec<Geometry> {
        if size <= 0.0 {
            return Vec::new();
        }
        // As in its block: one unit long, its tip at the origin, pointing right.
        let at = |x: f64, y: f64| tip + (into * -x + Point::new(into.y, -into.x) * y) * size;
        let turn = Point::ORIGIN.angle_to(into) + 180.0;
        let line = |a: (f64, f64), b: (f64, f64)| Geometry::Line { start: at(a.0, a.1), end: at(b.0, b.1) };
        let ring = |points: &[(f64, f64)]| -> Vec<Vertex> { points.iter().map(|p| Vertex::at(at(p.0, p.1))).collect() };
        let outline = |points: &[(f64, f64)]| Geometry::Polyline { vertices: ring(points), closed: true };
        let filled = |points: &[(f64, f64)]| Geometry::Hatch {
            origin: Default::default(),
            loops: vec![ring(points)],
            pattern: HatchPattern::Solid,
            scale: 1.0,
            angle: 0.0,
        };
        let circle = |r: f64| Geometry::Circle { center: tip, radius: r * size };
        // A filled disc: a circle half as big, drawn as wide.
        let disc = |r: f64| {
            let w = r * size;
            let ends = [at(-r / 2.0, 0.0), at(r / 2.0, 0.0)];
            Geometry::Polyline { vertices: ends.map(|p| Vertex::new(p, 1.0).with_widths(w, w)).to_vec(), closed: true }
        };
        let open = |half: f64, long: f64| {
            vec![line((-long, half), (0.0, 0.0)), line((0.0, 0.0), (-long, -half)), line((0.0, 0.0), (-1.0, 0.0))]
        };
        let sixth = 1.0 / 6.0;
        let triangle = [(-1.0, sixth), (0.0, 0.0), (-1.0, -sixth)];
        let square = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)];
        let datum = [(0.0, 0.57735027), (-1.0, 0.0), (0.0, -0.57735027)];
        let lead = line((-0.5, 0.0), (-1.0, 0.0));
        match self {
            DimArrow::ClosedFilled => vec![arrowhead(tip, into, size)],
            DimArrow::ClosedBlank => vec![outline(&triangle)],
            DimArrow::Closed => vec![outline(&triangle), line((0.0, 0.0), (-1.0, 0.0))],
            DimArrow::Dot => vec![disc(0.5), lead],
            DimArrow::ArchTick => {
                let w = size * 0.15;
                let ends = [at(-0.5, -0.5), at(0.5, 0.5)];
                vec![Geometry::Polyline {
                    vertices: ends.map(|p| Vertex::at(p).with_widths(w, w)).to_vec(),
                    closed: false,
                }]
            }
            DimArrow::Oblique => vec![line((-0.5, -0.5), (0.5, 0.5))],
            DimArrow::Open => open(sixth, 1.0),
            DimArrow::Open30 => open(0.26794919, 1.0),
            DimArrow::Open90 => open(0.5, 0.5),
            DimArrow::Origin => vec![circle(0.5), line((0.0, 0.0), (-1.0, 0.0))],
            DimArrow::Origin2 => vec![circle(0.5), circle(0.25), lead],
            DimArrow::DotSmall => vec![disc(0.25)],
            DimArrow::DotBlank => vec![circle(0.5), lead],
            DimArrow::Small => vec![circle(0.25)],
            DimArrow::BoxBlank => vec![outline(&square), lead],
            DimArrow::BoxFilled => vec![filled(&square), lead],
            DimArrow::DatumBlank => vec![outline(&datum)],
            DimArrow::DatumFilled => vec![filled(&datum)],
            DimArrow::Integral => {
                let r = 0.35355339;
                let arc = |x: f64, start: f64| Geometry::Arc {
                    center: at(x, 0.0),
                    radius: r * size,
                    start_angle: turn + start,
                    end_angle: turn + start + 90.0,
                };
                vec![arc(-r, -90.0), arc(r, 90.0)]
            }
            DimArrow::None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrowheads_are_known_by_their_blocks() {
        for a in DimArrow::ALL {
            assert_eq!(DimArrow::from_block_name(a.block_name()), a);
        }
        assert_eq!(DimArrow::from_block_name("OBLIQUE"), DimArrow::Oblique);
        assert_eq!(DimArrow::from_block_name("Моята стрелка"), DimArrow::ClosedFilled);
    }

    #[test]
    fn ticks_lean_the_same_way_at_both_ends() {
        // As AutoCAD has them: up to the right, whichever end.
        for into in [Point::new(1.0, 0.0), Point::new(-1.0, 0.0)] {
            let parts = DimArrow::Oblique.parts(Point::new(10.0, 5.0), into, 2.0);
            let [Geometry::Line { start, end }] = parts.as_slice() else { panic!("{parts:?}") };
            let (low, high) = if start.y < end.y { (start, end) } else { (end, start) };
            assert!(low.approx_eq(Point::new(9.0, 4.0)) && high.approx_eq(Point::new(11.0, 6.0)), "{parts:?}");
        }
        // One with a body lies along the line, behind its tip.
        for a in DimArrow::ALL.into_iter().filter(|a| a.covers() > 0.0) {
            let far =
                a.parts(Point::ORIGIN, Point::new(0.0, 1.0), 2.0).iter().map(|g| g.bounds().max.y).fold(0.0, f64::max);
            assert!((far - 2.0).abs() < 1e-6, "{a:?}: {far}");
        }
    }
}
