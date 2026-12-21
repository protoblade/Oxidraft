//! Hatch patterns and the geometry behind drawing them: point-in-area tests,
//! pattern lines clipped to the boundary, and triangles for solid fills.
//! Boundaries are filled even-odd, so islands inside islands alternate
//! (AutoCAD's "Normal" island style).

use oxidraft_geom::{Aabb, Point, curve::Seg};

use crate::entity::Vertex;

/// The predefined patterns Oxidraft knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HatchPattern {
    Solid,
    /// 45° lines (iron, brick, general section).
    #[default]
    Ansi31,
    /// 45° crosshatch.
    Ansi37,
    /// Horizontal lines.
    Line,
    /// Square grid.
    Net,
    /// A gradient fill (GRADIENT) from one color to another.
    Gradient {
        kind: GradientKind,
        from: u8,
        to: u8,
    },
}

/// AutoCAD's nine gradient patterns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientKind {
    Linear,
    Cylinder,
    InvCylinder,
    Spherical,
    InvSpherical,
    Hemispherical,
    InvHemispherical,
    Curved,
    InvCurved,
}

impl GradientKind {
    pub const ALL: [GradientKind; 9] = [
        GradientKind::Linear,
        GradientKind::Cylinder,
        GradientKind::InvCylinder,
        GradientKind::Spherical,
        GradientKind::InvSpherical,
        GradientKind::Hemispherical,
        GradientKind::InvHemispherical,
        GradientKind::Curved,
        GradientKind::InvCurved,
    ];

    pub fn name(self) -> &'static str {
        match self {
            GradientKind::Linear => "LINEAR",
            GradientKind::Cylinder => "CYLINDER",
            GradientKind::InvCylinder => "INVCYLINDER",
            GradientKind::Spherical => "SPHERICAL",
            GradientKind::InvSpherical => "INVSPHERICAL",
            GradientKind::Hemispherical => "HEMISPHERICAL",
            GradientKind::InvHemispherical => "INVHEMISPHERICAL",
            GradientKind::Curved => "CURVED",
            GradientKind::InvCurved => "INVCURVED",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name.trim()))
    }

    /// How far from the first color to the second `p` is, 0 to 1, in a
    /// gradient across `bounds` turned `angle` degrees.
    pub fn at(self, p: Point, bounds: (Point, Point), angle: f64) -> f64 {
        let (lo, hi) = bounds;
        let c = lo.midpoint(hi);
        let u = (p - c).rotated_about(Point::ORIGIN, -angle);
        let corners = [lo, Point::new(hi.x, lo.y), hi, Point::new(lo.x, hi.y)]
            .map(|q| (q - c).rotated_about(Point::ORIGIN, -angle));
        let half_w = corners.iter().map(|q| q.x.abs()).fold(1e-12, f64::max);
        let half_h = corners.iter().map(|q| q.y.abs()).fold(1e-12, f64::max);
        let s = ((u.x / half_w + 1.0) / 2.0).clamp(0.0, 1.0);
        let reach = corners.iter().map(|q| q.length()).fold(1e-12, f64::max);
        let from_below = Point::new(u.x, u.y + half_h).length() / Point::new(half_w, 2.0 * half_h).length().max(1e-12);
        let t = match self {
            GradientKind::Linear => s,
            GradientKind::Cylinder => (2.0 * s - 1.0).abs(),
            GradientKind::InvCylinder => 1.0 - (2.0 * s - 1.0).abs(),
            GradientKind::Spherical => u.length() / reach,
            GradientKind::InvSpherical => 1.0 - u.length() / reach,
            GradientKind::Hemispherical => from_below,
            GradientKind::InvHemispherical => 1.0 - from_below,
            GradientKind::Curved => s * s,
            GradientKind::InvCurved => 1.0 - (1.0 - s) * (1.0 - s),
        };
        t.clamp(0.0, 1.0)
    }
}

/// Line spacing of the line patterns at scale 1 (1/8", as in acad.pat).
const SPACING: f64 = 3.175;

impl HatchPattern {
    pub const ALL: [HatchPattern; 5] =
        [HatchPattern::Solid, HatchPattern::Ansi31, HatchPattern::Ansi37, HatchPattern::Line, HatchPattern::Net];

    /// Filled rather than drawn in lines.
    pub fn is_fill(self) -> bool {
        matches!(self, HatchPattern::Solid | HatchPattern::Gradient { .. })
    }

    pub fn name(self) -> &'static str {
        match self {
            HatchPattern::Gradient { kind, .. } => kind.name(),
            HatchPattern::Solid => "SOLID",
            HatchPattern::Ansi31 => "ANSI31",
            HatchPattern::Ansi37 => "ANSI37",
            HatchPattern::Line => "LINE",
            HatchPattern::Net => "NET",
        }
    }

    /// A pattern by name; a gradient's (LINEAR, SPHERICAL, …) blue to yellow.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(name.trim()))
            .or_else(|| GradientKind::from_name(name).map(|kind| HatchPattern::Gradient { kind, from: 5, to: 2 }))
    }

    /// Line families as (angle in degrees, spacing at scale 1).
    pub fn families(self) -> &'static [(f64, f64)] {
        match self {
            HatchPattern::Solid | HatchPattern::Gradient { .. } => &[],
            HatchPattern::Ansi31 => &[(45.0, SPACING)],
            HatchPattern::Ansi37 => &[(45.0, SPACING), (135.0, SPACING)],
            HatchPattern::Line => &[(0.0, SPACING)],
            HatchPattern::Net => &[(0.0, SPACING), (90.0, SPACING)],
        }
    }
}

/// Segments of one closed boundary loop.
pub fn loop_segments(vertices: &[Vertex]) -> Vec<Seg> {
    let n = vertices.len();
    (0..n).map(|i| Seg::from_bulge(vertices[i].point, vertices[(i + 1) % n].point, vertices[i].bulge)).collect()
}

/// Boundary loops as polygons, with arcs split into short chords.
pub fn polygons(loops: &[Vec<Vertex>]) -> Vec<Vec<Point>> {
    loops
        .iter()
        .map(|l| {
            let mut pts = Vec::new();
            for seg in loop_segments(l) {
                let steps = match seg {
                    Seg::Line(_) => 1,
                    Seg::Arc(a) => (a.sweep.abs() / 5.0).ceil().max(1.0) as usize,
                };
                pts.extend((0..steps).map(|i| seg.point_at(i as f64 / steps as f64)));
            }
            pts
        })
        .filter(|p: &Vec<Point>| p.len() >= 3)
        .collect()
}

/// Even-odd point-in-area test.
pub fn contains(polys: &[Vec<Point>], p: Point) -> bool {
    let mut inside = false;
    for poly in polys {
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
                inside = !inside;
            }
        }
    }
    inside
}

/// Signed area of a polygon (positive when counterclockwise).
pub fn signed_area(poly: &[Point]) -> f64 {
    (0..poly.len()).map(|i| poly[i].cross(poly[(i + 1) % poly.len()])).sum::<f64>() / 2.0
}

/// The pattern's lines clipped to the boundary, or `None` when there would be
/// more than `max_lines` of them (AutoCAD refuses such dense hatches too).
pub fn pattern_lines(
    polys: &[Vec<Point>],
    pattern: HatchPattern,
    scale: f64,
    angle: f64,
    origin: Point,
    max_lines: usize,
) -> Option<Vec<(Point, Point)>> {
    let mut out = Vec::new();
    for &(family_angle, spacing) in pattern.families() {
        let a = family_angle + angle;
        let spacing = spacing * scale;
        if spacing <= 0.0 {
            return None;
        }
        // Rotate the boundary so this family's lines are horizontal.
        let rotated: Vec<Vec<Point>> =
            polys.iter().map(|p| p.iter().map(|q| q.rotated_about(Point::ORIGIN, -a)).collect()).collect();
        let (lo, hi) =
            rotated.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)));
        if !lo.is_finite() {
            return Some(out);
        }
        // The lines run through the origin (HATCHSETORIGIN).
        let shift = origin.rotated_about(Point::ORIGIN, -a).y;
        let first = ((lo - shift) / spacing).ceil() as i64;
        let last = ((hi - shift) / spacing).floor() as i64;
        if (last - first) as usize + out.len() > max_lines {
            return None;
        }
        for k in first..=last {
            let y = shift + k as f64 * spacing;
            let mut xs: Vec<f64> = Vec::new();
            for poly in &rotated {
                for i in 0..poly.len() {
                    let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
                    if (p.y > y) != (q.y > y) {
                        xs.push(p.x + (y - p.y) * (q.x - p.x) / (q.y - p.y));
                    }
                }
            }
            xs.sort_by(f64::total_cmp);
            for &[x0, x1] in xs.as_chunks::<2>().0 {
                let back = |x: f64| Point::new(x, y).rotated_about(Point::ORIGIN, a);
                out.push((back(x0), back(x1)));
            }
        }
    }
    Some(out)
}

/// Triangles covering the boundary, even-odd: loops in no other, or in an
/// even number of them, are outsides, each less the ones next inside it.
pub fn triangles(polys: &[Vec<Point>]) -> Vec<[Point; 3]> {
    if let [only] = polys {
        return cut(only, &[]);
    }
    let areas: Vec<f64> = polys.iter().map(|p| signed_area(p).abs()).collect();
    let boxes: Vec<Option<Aabb>> = polys.iter().map(|p| bounds(p)).collect();
    let inside: Vec<Option<Point>> = polys.iter().map(|p| point_in(p)).collect();
    // The loops each one is in, the smallest of them last.
    let around: Vec<Vec<usize>> = (0..polys.len())
        .map(|i| {
            let Some(p) = inside[i] else { return Vec::new() };
            let mut around: Vec<usize> = (0..polys.len())
                .filter(|&j| j != i && (areas[j], j) > (areas[i], i) && boxes[j].is_some_and(|b| b.contains(p)))
                .filter(|&j| contains(&polys[j..=j], p))
                .collect();
            around.sort_by(|&a, &b| areas[b].total_cmp(&areas[a]));
            around
        })
        .collect();
    let mut holes: Vec<Vec<&[Point]>> = vec![Vec::new(); polys.len()];
    for (i, around) in around.iter().enumerate() {
        if let Some(&outer) = around.last().filter(|_| !around.len().is_multiple_of(2)) {
            holes[outer].push(&polys[i]);
        }
    }
    (0..polys.len())
        .filter(|&i| inside[i].is_some() && around[i].len().is_multiple_of(2))
        .flat_map(|i| cut(&polys[i], &holes[i]))
        .collect()
}

fn bounds(poly: &[Point]) -> Option<Aabb> {
    poly.iter().map(|&p| Aabb::from_points(p, p)).reduce(Aabb::union)
}

/// A point well inside a loop: midway along the longest stretch inside it
/// at half its height (or near, so as not to run along an edge).
fn point_in(poly: &[Point]) -> Option<Point> {
    let b = bounds(poly)?;
    let mut best: Option<(f64, Point)> = None;
    for part in [0.5, 0.37, 0.71] {
        let y = b.min.y + (b.max.y - b.min.y) * part;
        let mut xs: Vec<f64> = (0..poly.len())
            .map(|i| (poly[i], poly[(i + 1) % poly.len()]))
            .filter(|(p, q)| (p.y > y) != (q.y > y))
            .map(|(p, q)| p.x + (y - p.y) * (q.x - p.x) / (q.y - p.y))
            .collect();
        xs.sort_by(f64::total_cmp);
        for &[x0, x1] in xs.as_chunks::<2>().0 {
            if x1 > x0 && best.is_none_or(|(w, _)| x1 - x0 > w) {
                best = Some((x1 - x0, Point::new((x0 + x1) / 2.0, y)));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Triangles covering `outer` less `holes`.
fn cut(outer: &[Point], holes: &[&[Point]]) -> Vec<[Point; 3]> {
    let mut points = outer.to_vec();
    let mut starts = Vec::new();
    for hole in holes {
        starts.push(points.len());
        points.extend_from_slice(hole);
    }
    let coords: Vec<f64> = points.iter().flat_map(|p| [p.x, p.y]).collect();
    let Ok(indices) = earcutr::earcut(&coords, &starts, 2) else { return Vec::new() };
    indices.as_chunks::<3>().0.iter().map(|&[a, b, c]| [points[a], points[b], points[c]]).collect()
}

/// A gradient's triangles, small enough to shade smoothly, each corner
/// with how far it is from the first color to the second.
pub fn gradient_triangles(polys: &[Vec<Point>], kind: GradientKind, angle: f64) -> Vec<[(Point, f64); 3]> {
    let all: Vec<Point> = polys.iter().flatten().copied().collect();
    let Some(first) = all.first() else { return Vec::new() };
    let (lo, hi) = all.iter().fold((*first, *first), |(lo, hi), p| {
        (Point::new(lo.x.min(p.x), lo.y.min(p.y)), Point::new(hi.x.max(p.x), hi.y.max(p.y)))
    });
    let fine = lo.distance(hi) / 24.0;
    let mut out = Vec::new();
    let mut stack: Vec<([Point; 3], u8)> = triangles(polys).into_iter().map(|t| (t, 0)).collect();
    while let Some((t, depth)) = stack.pop() {
        let longest = (0..3).max_by(|&a, &b| t[a].distance(t[(a + 1) % 3]).total_cmp(&t[b].distance(t[(b + 1) % 3])));
        let i = longest.unwrap_or(0);
        let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
        if a.distance(b) > fine && depth < 12 {
            let m = a.midpoint(b);
            stack.push(([a, m, c], depth + 1));
            stack.push(([m, b, c], depth + 1));
            continue;
        }
        out.push(t.map(|p| (p, kind.at(p, (lo, hi), angle))));
    }
    out
}

/// A color between `from` and `to`, `t` of the way.
pub fn blend_rgb(from: [u8; 3], to: [u8; 3], t: f64) -> [u8; 3] {
    let mix = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round().clamp(0.0, 255.0) as u8;
    [mix(from[0], to[0]), mix(from[1], to[1]), mix(from[2], to[2])]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x0: f64, y0: f64, size: f64) -> Vec<Vertex> {
        [(x0, y0), (x0 + size, y0), (x0 + size, y0 + size), (x0, y0 + size)]
            .iter()
            .map(|&(x, y)| Vertex::at(Point::new(x, y)))
            .collect()
    }

    #[test]
    fn even_odd_with_an_island() {
        let polys = polygons(&[square(0.0, 0.0, 10.0), square(4.0, 4.0, 2.0)]);
        assert!(contains(&polys, Point::new(1.0, 1.0)));
        assert!(!contains(&polys, Point::new(5.0, 5.0)), "inside the island");
        assert!(!contains(&polys, Point::new(11.0, 5.0)));
    }

    #[test]
    fn fills_cover_separate_loops_and_islands_in_islands() {
        let area = |t: &[[Point; 3]]| t.iter().map(|t| signed_area(t).abs()).sum::<f64>();
        let covered = |t: &[[Point; 3]], p: Point| t.iter().any(|t| contains(&[t.to_vec()], p));
        // Two squares apart, one with an island that has one of its own.
        let loops = [square(4.0, 4.0, 2.0), square(20.0, 0.0, 5.0), square(0.0, 0.0, 10.0), square(4.5, 4.5, 1.0)];
        let t = triangles(&polygons(&loops));
        assert!((area(&t) - (100.0 - 4.0 + 1.0 + 25.0)).abs() < 1e-9, "{}", area(&t));
        for (x, y, filled) in [(1.0, 2.0, true), (4.2, 5.1, false), (5.1, 5.2, true), (22.0, 1.0, true)] {
            assert_eq!(covered(&t, Point::new(x, y)), filled, "({x}, {y})");
        }
        // Touching along an edge, neither is in the other.
        let t = triangles(&polygons(&[square(0.0, 0.0, 10.0), square(10.0, 2.0, 4.0)]));
        assert!((area(&t) - 116.0).abs() < 1e-9, "{}", area(&t));
    }

    #[test]
    fn horizontal_lines_skip_the_island() {
        let polys = polygons(&[square(0.0, 0.0, 10.0), square(4.0, 4.0, 2.0)]);
        // Scale 0.25 puts lines 0.79375 apart, so some cross the island at y 4..6.
        let lines = pattern_lines(&polys, HatchPattern::Line, 0.25, 0.0, Point::ORIGIN, 1000).unwrap();
        assert!(lines.iter().all(|(a, b)| (a.y - b.y).abs() < 1e-9));
        let crossing: Vec<_> = lines.iter().filter(|(a, _)| a.y > 4.0 && a.y < 6.0).collect();
        assert_eq!(crossing.len(), 4, "two rows, each split in two by the island");
        assert!(crossing.iter().all(|(a, b)| b.x <= 4.0 + 1e-9 || a.x >= 6.0 - 1e-9));
        assert!(pattern_lines(&polys, HatchPattern::Line, 0.001, 0.0, Point::ORIGIN, 1000).is_none(), "too dense");
        // Moved to start a quarter spacing up, the lines move with it.
        let moved = pattern_lines(&polys, HatchPattern::Line, 0.25, 0.0, Point::new(0.0, 0.0625), 1000).unwrap();
        assert!(moved.iter().any(|(a, _)| (a.y - 0.0625).abs() < 1e-9) && !moved.iter().any(|(a, _)| a.y.abs() < 1e-9));
    }

    #[test]
    fn solid_triangles_cover_the_area_minus_holes() {
        let polys = polygons(&[square(0.0, 0.0, 10.0), square(4.0, 4.0, 2.0)]);
        let area: f64 = triangles(&polys).iter().map(|t| signed_area(t).abs()).sum();
        assert!((area - 96.0).abs() < 1e-6);
    }

    #[test]
    fn pattern_names() {
        assert_eq!(HatchPattern::from_name("ansi31"), Some(HatchPattern::Ansi31));
        assert_eq!(HatchPattern::from_name("bogus"), None);
    }
}
