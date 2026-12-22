//! Hatch patterns and the geometry behind drawing them: point-in-area tests,
//! pattern lines clipped to the boundary, and triangles for solid fills.
//! Boundaries are filled even-odd, so islands inside islands alternate
//! (AutoCAD's "Normal" island style).

use std::borrow::Cow;
use std::sync::{Mutex, PoisonError};

use oxidraft_geom::{Aabb, Point, curve::Seg};

use crate::entity::Vertex;

/// The predefined patterns Oxidraft knows, and any other a drawing brings.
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
    /// One a drawing brings along (`AR-PARQ1`, an office's own, …).
    Custom(CustomPattern),
}

/// A pattern's line family, at scale 1 and angle 0, as a .pat file has it.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternLine {
    /// Degrees.
    pub angle: f64,
    /// Where its first line starts, from the pattern's origin.
    pub base: Point,
    /// From one line to the next: along them, and across.
    pub offset: Point,
    /// Dashes, gaps (below 0) and dots (0); none for a continuous line.
    pub dashes: Vec<f64>,
}

impl PatternLine {
    fn continuous(angle: f64, spacing: f64) -> Self {
        Self { angle, base: Point::ORIGIN, offset: Point::new(0.0, spacing), dashes: Vec::new() }
    }

    /// How long its dashes and gaps are together, or 0 for a continuous line.
    fn period(&self) -> f64 {
        self.dashes.iter().map(|d| d.abs()).sum()
    }

    /// How much of the area it's drawn on it covers, for each unit of the
    /// lines' width.
    fn cover(&self) -> f64 {
        let period = self.period();
        let drawn = if period > 0.0 { self.dashes.iter().filter(|d| **d > 0.0).sum::<f64>() / period } else { 1.0 };
        drawn / self.offset.y.abs().max(1e-12)
    }
}

/// A pattern as a drawing defines it.
#[derive(Debug)]
pub struct PatternDef {
    pub name: String,
    pub kind: PatternKind,
    pub lines: Vec<PatternLine>,
}

/// Where a pattern a drawing brings is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternKind {
    /// Lines at a spacing, crossed when double.
    User { double: bool },
    /// AutoCAD's own (acad.pat).
    Predefined,
    /// Another .pat file's.
    Custom,
}

impl PatternDef {
    /// Whether it draws the same as `other`: files round, each its own way.
    fn same(&self, other: &PatternDef) -> bool {
        let size = self.lines.iter().map(|l| l.offset.length()).fold(1e-12, f64::max);
        let near = |a: f64, b: f64| (a - b).abs() <= size * 1e-8;
        let near_points = |a: Point, b: Point| near(a.x, b.x) && near(a.y, b.y);
        (self.name.as_str(), self.kind, self.lines.len()) == (other.name.as_str(), other.kind, other.lines.len())
            && self.lines.iter().zip(&other.lines).all(|(a, b)| {
                (a.angle - b.angle).abs() < 1e-8
                    && near_points(a.base, b.base)
                    && near_points(a.offset, b.offset)
                    && a.dashes.len() == b.dashes.len()
                    && a.dashes.iter().zip(&b.dashes).all(|(a, b)| near(*a, *b))
            })
    }
}

/// A drawing's own pattern: each is kept once, for as long as Oxidraft
/// runs, so hatches (thousands may share one) only point to it.
#[derive(Debug, Clone, Copy)]
pub struct CustomPattern(&'static PatternDef);

static PATTERNS: Mutex<Vec<&'static PatternDef>> = Mutex::new(Vec::new());

impl CustomPattern {
    pub fn new(def: PatternDef) -> Self {
        let mut all = PATTERNS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(same) = all.iter().find(|p| p.same(&def)) {
            return Self(same);
        }
        let def: &'static PatternDef = Box::leak(Box::new(def));
        all.push(def);
        Self(def)
    }

    fn from_name(name: &str) -> Option<Self> {
        let all = PATTERNS.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| Self(p))
    }
}

impl std::ops::Deref for CustomPattern {
    type Target = PatternDef;

    fn deref(&self) -> &PatternDef {
        self.0
    }
}

impl PartialEq for CustomPattern {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl Eq for CustomPattern {}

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
            HatchPattern::Custom(p) => &p.0.name,
        }
    }

    /// Every pattern's name: the predefined, the gradients', and those the
    /// drawings opened so far brought.
    pub fn names() -> Vec<&'static str> {
        let own = Self::ALL.iter().map(|p| p.name()).chain(GradientKind::ALL.map(|k| k.name()));
        let mut names: Vec<&str> = own.collect();
        for p in PATTERNS.lock().unwrap_or_else(PoisonError::into_inner).iter() {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) {
                names.push(&p.name);
            }
        }
        names
    }

    /// A pattern by name; a gradient's (LINEAR, SPHERICAL, …) blue to
    /// yellow, one of a drawing's as it brought it.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(name.trim()))
            .or_else(|| GradientKind::from_name(name).map(|kind| HatchPattern::Gradient { kind, from: 5, to: 2 }))
            .or_else(|| CustomPattern::from_name(name.trim()).map(HatchPattern::Custom))
    }

    /// Its line families; none for a fill.
    pub fn lines(self) -> Cow<'static, [PatternLine]> {
        let at = |angles: &[f64]| angles.iter().map(|a| PatternLine::continuous(*a, SPACING)).collect();
        match self {
            HatchPattern::Solid | HatchPattern::Gradient { .. } => Cow::Borrowed(&[]),
            HatchPattern::Ansi31 => at(&[45.0]),
            HatchPattern::Ansi37 => at(&[45.0, 135.0]),
            HatchPattern::Line => at(&[0.0]),
            HatchPattern::Net => at(&[0.0, 90.0]),
            HatchPattern::Custom(p) => Cow::Borrowed(&p.0.lines),
        }
    }

    /// How far apart its lines are at scale 1, near enough to tell when
    /// they run together: as far as continuous ones covering as much.
    pub fn spacing(self) -> f64 {
        match self {
            HatchPattern::Custom(p) => 1.0 / p.lines.iter().map(PatternLine::cover).sum::<f64>().max(1e-12),
            _ if self.is_fill() => f64::INFINITY,
            _ => SPACING,
        }
    }

    /// The predefined pattern `name` if it's what `lines` draw, and at what
    /// scale: files name patterns of their own the same.
    pub fn matching(name: &str, lines: &[PatternLine]) -> Option<(Self, f64)> {
        let pattern = Self::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name.trim()) && !p.is_fill())?;
        let own = pattern.lines();
        let first = lines.first()?;
        let scale = first.offset.y.abs() / SPACING;
        let same = own.len() == lines.len()
            && scale > 1e-9
            && own.iter().zip(lines).all(|(own, l)| {
                let turned = (l.angle - own.angle).rem_euclid(180.0);
                // The predefined ones' lines all run through one point.
                let off = (l.base - first.base).cross(Point::ORIGIN.polar(1.0, l.angle)) / l.offset.y;
                l.dashes.is_empty()
                    && turned.min(180.0 - turned) < 1e-4
                    && (l.offset.y.abs() / SPACING / scale - 1.0).abs() < 1e-4
                    && (off - off.round()).abs() < 1e-3
            });
        same.then_some((pattern, scale))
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

/// The pattern's lines clipped to the boundary, a dot as one of no length,
/// or `None` when there would be more than `max_lines` of them (AutoCAD
/// refuses such dense hatches too). With a `window`, what's in it at least.
pub fn pattern_lines(
    polys: &[Vec<Point>],
    pattern: HatchPattern,
    scale: f64,
    angle: f64,
    origin: Point,
    window: Option<Aabb>,
    max_lines: usize,
) -> Option<Vec<(Point, Point)>> {
    let mut out = Vec::new();
    for family in pattern.lines().iter() {
        let a = family.angle + angle;
        let (along, across) = (family.offset.x * scale, family.offset.y * scale);
        if across.abs() <= 0.0 {
            return None;
        }
        // Rotate the boundary so this family's lines are horizontal.
        let level = |q: Point| q.rotated_about(Point::ORIGIN, -a);
        let rotated: Vec<Vec<Point>> = polys.iter().map(|p| p.iter().map(|q| level(*q)).collect()).collect();
        let Some(mut area) = rotated.iter().filter_map(|p| bounds(p)).reduce(Aabb::union) else {
            return Some(out);
        };
        if let Some(w) = window {
            let corners = [w.min, Point::new(w.max.x, w.min.y), w.max, Point::new(w.min.x, w.max.y)].map(level);
            let seen = bounds(&corners).unwrap_or(area);
            area.min = Point::new(area.min.x.max(seen.min.x), area.min.y.max(seen.min.y));
            area.max = Point::new(area.max.x.min(seen.max.x), area.max.y.min(seen.max.y));
        }
        // The pattern starts at the origin (HATCHSETORIGIN).
        let start = level(origin + (family.base * scale).rotated_about(Point::ORIGIN, angle));
        let (one, other) = ((area.min.y - start.y) / across, (area.max.y - start.y) / across);
        let (first, last) = (one.min(other).ceil() as i64, one.max(other).floor() as i64);
        if area.min.x > area.max.x || area.min.y > area.max.y || last < first {
            continue;
        }
        if (last - first) as usize >= max_lines.saturating_sub(out.len()) {
            return None;
        }
        let dashes: Vec<f64> = family.dashes.iter().map(|d| d * scale).collect();
        for k in first..=last {
            let y = start.y + k as f64 * across;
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
                let (x0, x1) = (x0.max(area.min.x), x1.min(area.max.x));
                let back = |x: f64| Point::new(x, y).rotated_about(Point::ORIGIN, a);
                if x0 < x1
                    && !dashed(x0, x1, start.x + k as f64 * along, &dashes, max_lines, |x0, x1| {
                        out.push((back(x0), back(x1)));
                        out.len()
                    })
                {
                    return None;
                }
            }
        }
    }
    Some(out)
}

/// The dashes from `x0` to `x1` of a line that starts at `start`, each
/// given to `add`, which tells how many there are by now. False once
/// that's more than `most`.
fn dashed(x0: f64, x1: f64, start: f64, dashes: &[f64], most: usize, mut add: impl FnMut(f64, f64) -> usize) -> bool {
    let period: f64 = dashes.iter().map(|d| d.abs()).sum();
    if period <= 0.0 {
        return add(x0, x1) <= most;
    }
    let mut n = ((x0 - start) / period).floor();
    if (x1 - x0) / period > most as f64 {
        return false;
    }
    loop {
        let mut x = start + n * period;
        if x > x1 {
            return true;
        }
        for d in dashes {
            let end = x + d.abs();
            let (from, to) = (x.max(x0), end.min(x1));
            if (*d > 0.0 && from < to || *d == 0.0 && (x0..=x1).contains(&x)) && add(from, to) > most {
                return false;
            }
            x = end;
        }
        n += 1.0;
    }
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
        let lines = pattern_lines(&polys, HatchPattern::Line, 0.25, 0.0, Point::ORIGIN, None, 1000).unwrap();
        assert!(lines.iter().all(|(a, b)| (a.y - b.y).abs() < 1e-9));
        let crossing: Vec<_> = lines.iter().filter(|(a, _)| a.y > 4.0 && a.y < 6.0).collect();
        assert_eq!(crossing.len(), 4, "two rows, each split in two by the island");
        assert!(crossing.iter().all(|(a, b)| b.x <= 4.0 + 1e-9 || a.x >= 6.0 - 1e-9));
        assert!(
            pattern_lines(&polys, HatchPattern::Line, 0.001, 0.0, Point::ORIGIN, None, 1000).is_none(),
            "too dense"
        );
        // Moved to start a quarter spacing up, the lines move with it.
        let moved = pattern_lines(&polys, HatchPattern::Line, 0.25, 0.0, Point::new(0.0, 0.0625), None, 1000).unwrap();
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

    /// Lines 2 apart, each shifted by 1 from the last: a dash of 3, a gap of
    /// 1, a dot and a gap of 1.
    fn dotted() -> PatternDef {
        let line = PatternLine {
            angle: 0.0,
            base: Point::ORIGIN,
            offset: Point::new(1.0, 2.0),
            dashes: vec![3.0, -1.0, 0.0, -1.0],
        };
        PatternDef { name: "Dotted".into(), kind: PatternKind::Custom, lines: vec![line] }
    }

    #[test]
    fn a_drawing_s_pattern_has_its_dashes_and_dots() {
        let pattern = HatchPattern::Custom(CustomPattern::new(dotted()));
        assert_eq!(HatchPattern::from_name("DOTTED"), Some(pattern));
        assert_eq!(HatchPattern::Custom(CustomPattern::new(dotted())), pattern, "kept once");
        let polys = polygons(&[square(0.0, -0.5, 10.0)]);
        let rows = |origin: Point, window: Option<Aabb>| -> Vec<(f64, f64, f64)> {
            let lines = pattern_lines(&polys, pattern, 1.0, 0.0, origin, window, 1000).unwrap();
            let mut rows: Vec<_> = lines.iter().map(|(a, b)| (a.y, a.x, b.x)).collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            rows
        };
        let all = rows(Point::ORIGIN, None);
        assert_eq!(all[..4], [(0.0, 0.0, 3.0), (0.0, 4.0, 4.0), (0.0, 5.0, 8.0), (0.0, 9.0, 9.0)]);
        // The next one starts 1 further on, so ends the last one's.
        assert_eq!(all[4..9], [(2.0, 0.0, 0.0), (2.0, 1.0, 4.0), (2.0, 5.0, 5.0), (2.0, 6.0, 9.0), (2.0, 10.0, 10.0)]);
        assert_eq!(rows(Point::new(0.5, 0.0), None)[..2], [(0.0, 0.5, 3.5), (0.0, 4.5, 4.5)]);
        // Only what's in view: the lines at 2, from 3 to 7.
        let seen = rows(Point::ORIGIN, Some(Aabb::from_points(Point::new(3.0, 1.0), Point::new(7.0, 3.0))));
        assert_eq!(seen, [(2.0, 3.0, 4.0), (2.0, 5.0, 5.0), (2.0, 6.0, 7.0)]);
        // Turned and twice the size.
        let lines = pattern_lines(&polys, pattern, 2.0, 90.0, Point::ORIGIN, None, 1000).unwrap();
        assert!(
            lines.iter().any(|(a, b)| a.approx_eq(Point::ORIGIN) && b.approx_eq(Point::new(0.0, 6.0))),
            "{lines:?}"
        );
        assert!(pattern_lines(&polys, pattern, 0.01, 0.0, Point::ORIGIN, None, 1000).is_none(), "too dense");
    }

    #[test]
    fn a_predefined_name_is_only_for_its_own_lines() {
        let lines = |angles: &[f64], spacing: f64| -> Vec<PatternLine> {
            angles.iter().map(|a| PatternLine::continuous(*a, spacing)).collect()
        };
        let (pattern, scale) = HatchPattern::matching("ansi37", &lines(&[45.0, 135.0], 6.35)).unwrap();
        assert!(pattern == HatchPattern::Ansi37 && (scale - 2.0).abs() < 1e-9);
        assert!(HatchPattern::matching("ANSI31", &lines(&[225.0], 3.175)).is_some(), "the other way round");
        assert_eq!(HatchPattern::matching("ANSI31", &lines(&[30.0], 3.175)), None);
        assert_eq!(HatchPattern::matching("ANSI31", &lines(&[45.0, 45.0], 3.175)), None);
        assert_eq!(HatchPattern::matching("ANSI32", &lines(&[45.0], 3.175)), None);
        let mut dashes = lines(&[45.0], 3.175);
        dashes[0].dashes = vec![1.0, -1.0];
        assert_eq!(HatchPattern::matching("ANSI31", &dashes), None);
        let mut moved = lines(&[45.0, 135.0], 3.175);
        moved[1].base = Point::new(1.0, 0.0);
        assert_eq!(HatchPattern::matching("ANSI37", &moved), None);
    }

    #[test]
    fn a_strip_between_two_lines_has_none_of_them() {
        let polys = polygons(&[square(0.1, 0.1, 1.0)]);
        assert_eq!(pattern_lines(&polys, HatchPattern::Line, 1.0, 0.0, Point::ORIGIN, None, 1000), Some(Vec::new()));
        let net = pattern_lines(&polys, HatchPattern::Net, 1.0, 0.0, Point::new(0.5, 0.0), None, 1000).unwrap();
        assert_eq!(net.len(), 1, "one down, none across");
    }
}
