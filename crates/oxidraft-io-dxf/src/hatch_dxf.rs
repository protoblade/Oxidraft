//! HATCH entities, which the dxf crate doesn't know: read from the file's
//! text, and written by swapping placeholder POINTs (which the crate gives
//! handles and owners) for HATCH data.

use oxidraft_geom::{EPSILON, Point, spline::Spline};
use oxidraft_model::hatch::{CustomPattern, GradientKind, PatternDef, PatternKind, PatternLine};
use oxidraft_model::{Color, Geometry, HatchPattern, Lineweight, Vertex, linetype};

use crate::{color_from_raw, eol, linetype_from_dxf, lineweight_from_dxf};

/// A HATCH read from the file, with where it belongs.
pub(crate) struct RawHatch {
    /// Its handle, which orders it among the other objects, and how many
    /// objects come before it in its section.
    pub handle: u64,
    pub position: usize,
    /// The block it's in, or `None` for the drawing itself.
    pub block: Option<String>,
    pub paper_space: bool,
    pub layer: String,
    pub color: Color,
    pub linetype: String,
    pub lineweight: Lineweight,
    pub geometry: Geometry,
}

/// Steps through one entity's (code, value) pairs.
struct Cursor<'a> {
    pairs: &'a [(i32, &'a str)],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<i32> {
        self.pairs.get(self.at).map(|p| p.0)
    }

    /// The value if the next pair has `code`.
    fn take(&mut self, code: i32) -> Option<&'a str> {
        let (c, v) = *self.pairs.get(self.at)?;
        (c == code).then(|| {
            self.at += 1;
            v
        })
    }

    fn num(&mut self, code: i32) -> Option<f64> {
        self.take(code)?.parse().ok()
    }

    fn int(&mut self, code: i32) -> Option<i64> {
        self.take(code)?.parse().ok()
    }

    /// Skips to the next pair with `code` and takes it.
    fn find(&mut self, code: i32) -> Option<&'a str> {
        while let Some(c) = self.peek() {
            if c == code {
                return self.take(code);
            }
            self.at += 1;
        }
        None
    }

    fn point(&mut self, x: i32) -> Option<Point> {
        Some(Point::new(self.num(x)?, self.num(x + 10)?))
    }
}

/// One edge of an edge-defined boundary path, as polyline vertices, and
/// where the last one's segment ends.
#[derive(Clone)]
struct Edge {
    vertices: Vec<Vertex>,
    end: Point,
}

impl Edge {
    fn backwards(&self) -> Edge {
        let ends = self.vertices.iter().skip(1).map(|v| v.point).chain([self.end]);
        let mut vertices: Vec<Vertex> =
            ends.zip(&self.vertices).map(|(p, v)| Vertex { bulge: -v.bulge, ..Vertex::at(p) }).collect();
        vertices.reverse();
        Edge { vertices, end: self.vertices[0].point }
    }

    /// How far its end is from its start.
    fn gap(&self) -> f64 {
        self.end.distance(self.vertices[0].point)
    }

    /// `next` after it, with a straight line to it unless they meet.
    fn append(&mut self, next: Edge, same: f64) {
        if self.end.distance(next.vertices[0].point) > same {
            self.vertices.push(Vertex::at(self.end));
        }
        self.vertices.extend(next.vertices);
        self.end = next.end;
    }
}

/// A path's edges joined end to end into closed rings. AutoCAD keeps them
/// in no order, either way round, and several rings may share a path.
fn rings(edges: &[Edge]) -> Vec<Vec<Vertex>> {
    // Both ends of every edge, by x.
    let mut ends: Vec<(Point, usize, bool)> = Vec::new();
    let (mut lo, mut hi) = (Point::new(f64::INFINITY, f64::INFINITY), Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    for (i, e) in edges.iter().enumerate() {
        ends.extend([(e.vertices[0].point, i, false), (e.end, i, true)]);
        for p in e.vertices.iter().map(|v| v.point).chain([e.end]) {
            (lo, hi) = (Point::new(lo.x.min(p.x), lo.y.min(p.y)), Point::new(hi.x.max(p.x), hi.y.max(p.y)));
        }
    }
    ends.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    // Ends this close are the same point.
    let same = lo.distance(hi) * 1e-6;
    let meeting = |p: Point| {
        let from = ends.partition_point(|e| e.0.x < p.x - same);
        ends[from..].iter().take_while(move |e| e.0.x <= p.x + same).filter(move |e| e.0.distance(p) <= same)
    };
    let mut used = vec![false; edges.len()];
    let mut follow = |first: usize, backwards: bool| -> Option<Edge> {
        if std::mem::replace(&mut used[first], true) {
            return None;
        }
        let mut chain = if backwards { edges[first].backwards() } else { edges[first].clone() };
        // On to the nearest edge, until back at the start.
        while let Some(&(_, i, backwards)) = meeting(chain.end)
            .filter(|e| !used[e.1] && e.0.distance(chain.end) < chain.gap())
            .min_by(|a, b| a.0.distance(chain.end).total_cmp(&b.0.distance(chain.end)))
        {
            used[i] = true;
            chain.append(if backwards { edges[i].backwards() } else { edges[i].clone() }, same);
        }
        Some(chain)
    };
    // From the ends that meet no other first: those chains stay open.
    let mut loose: Vec<(usize, bool)> =
        ends.iter().filter(|e| meeting(e.0).count() < 2).map(|&(_, i, at_end)| (i, at_end)).collect();
    loose.sort_unstable();
    let starts = loose.into_iter().chain((0..edges.len()).map(|i| (i, false)));
    let chains: Vec<Edge> = starts.filter_map(|(i, at_end)| follow(i, at_end)).collect();
    let (closed, open): (Vec<Edge>, Vec<Edge>) = chains.into_iter().partition(|c| c.gap() <= same);
    let mut out: Vec<Vec<Vertex>> = closed.into_iter().map(|c| c.vertices).collect();
    out.extend(bridged(open, same));
    out
}

/// Open chains closed into rings with straight lines, the narrowest gaps
/// first, between chains or a chain's own ends.
fn bridged(mut open: Vec<Edge>, same: f64) -> Vec<Vec<Vertex>> {
    let mut out = Vec::new();
    let close = |mut chain: Edge| {
        chain.vertices.push(Vertex::at(chain.end));
        chain.vertices
    };
    // With no sense to be made of so many, each on its own.
    if open.len() > 200 {
        return open.into_iter().map(close).collect();
    }
    while !open.is_empty() {
        // (gap, chain, the end it's at, the other chain, the end there)
        let mut best: Option<(f64, usize, bool, usize, bool)> = None;
        let mut consider = |gap: f64, i, i_end, j, j_end| {
            if best.is_none_or(|b| gap < b.0) {
                best = Some((gap, i, i_end, j, j_end));
            }
        };
        for (i, a) in open.iter().enumerate() {
            // A straight line has nothing to close by itself.
            if a.vertices.len() > 1 || a.vertices[0].bulge != 0.0 {
                consider(a.gap(), i, true, i, false);
            }
            for (j, b) in open.iter().enumerate().skip(i + 1) {
                for (i_end, p) in [(true, a.end), (false, a.vertices[0].point)] {
                    for (j_end, q) in [(false, b.vertices[0].point), (true, b.end)] {
                        consider(p.distance(q), i, i_end, j, j_end);
                    }
                }
            }
        }
        match best {
            None => break,
            Some((_, i, _, j, _)) if i == j => out.push(close(open.swap_remove(i))),
            Some((_, i, i_end, j, j_end)) => {
                // `j` is after `i`, so `i` stays where it is.
                let next = open.swap_remove(j);
                let chain = if i_end { open[i].clone() } else { open[i].backwards() };
                open[i] = chain;
                open[i].append(if j_end { next.backwards() } else { next }, same);
            }
        }
    }
    out
}

/// An arc of a circle of any sweep, as bulges of half a circle at most.
fn arc_edge(center: Point, radius: f64, start: f64, sweep: f64) -> Edge {
    let parts = if sweep.abs() > 180.0 + 1e-9 { 2 } else { 1 };
    let part = sweep / f64::from(parts);
    let bulge = (part.to_radians() / 4.0).tan();
    Edge {
        vertices: (0..parts).map(|i| Vertex::new(center.polar(radius, start + part * f64::from(i)), bulge)).collect(),
        end: center.polar(radius, start + sweep),
    }
}

/// Points strung together by straight lines.
fn chords(mut points: Vec<Point>) -> Option<Edge> {
    let end = points.pop()?;
    (!points.is_empty()).then(|| Edge { vertices: points.into_iter().map(Vertex::at).collect(), end })
}

/// Reads one edge. `None` if it isn't one; an edge without a length comes
/// as `Some(None)`.
fn edge(c: &mut Cursor) -> Option<Option<Edge>> {
    match c.int(72)? {
        1 => {
            let start = c.point(10)?;
            let end = c.point(11)?;
            Some(Some(Edge { vertices: vec![Vertex::at(start)], end }))
        }
        2 => {
            let (center, radius) = (c.point(10)?, c.num(40)?);
            let (s, e) = (c.num(50)?, c.num(51)?);
            let ccw = c.int(73).unwrap_or(1) != 0;
            // Clockwise arcs store their angles negated.
            let mut span = (e - s).rem_euclid(360.0);
            if span <= EPSILON {
                span = 360.0;
            }
            let (start, sweep) = if ccw { (s, span) } else { (-s, -span) };
            Some(Some(arc_edge(center, radius, start, sweep)))
        }
        3 => {
            let (center, major) = (c.point(10)?, c.point(11)?);
            let (ratio, s, e) = (c.num(40)?, c.num(50)?, c.num(51)?);
            let ccw = c.int(73).unwrap_or(1) != 0;
            let minor = Point::new(-major.y, major.x) * ratio;
            // The angles are as seen from the center: from them, how far
            // round the ellipse's own parameter is.
            let parameter = |angle: f64| {
                let a = angle.to_radians();
                let t = (a.sin() / ratio).atan2(a.cos());
                (t + ((a - t) / std::f64::consts::TAU).round() * std::f64::consts::TAU).to_degrees()
            };
            let (s, e) = if ratio > 0.0 { (parameter(s), parameter(e)) } else { (s, e) };
            let mut span = (e - s).rem_euclid(360.0);
            if span <= EPSILON {
                span = 360.0;
            }
            let (start, sweep) = if ccw { (s, span) } else { (-s, -span) };
            let steps = 32;
            let points = (0..=steps).map(|i| {
                let t = (start + sweep * f64::from(i) / f64::from(steps)).to_radians();
                center + major * t.cos() + minor * t.sin()
            });
            Some(chords(points.collect()))
        }
        4 => {
            let degree = c.int(94)?;
            c.int(73)?;
            c.int(74)?;
            let count = c.int(95)?;
            c.int(96)?;
            let mut knots = Vec::new();
            for _ in 0..count {
                knots.push(c.num(40)?);
            }
            let (mut control, mut weights) = (Vec::new(), Vec::new());
            while let Some(code) = c.peek().filter(|code| [10, 42].contains(code)) {
                if code == 10 {
                    control.push(c.point(10)?);
                } else {
                    weights.extend(c.num(42));
                }
            }
            let mut fit = Vec::new();
            // Without fit points (before AutoCAD 2010) this 97 is the path's.
            let before = c.at;
            if let Some(n) = c.int(97) {
                if n > 0 && c.peek() != Some(11) {
                    c.at = before;
                } else {
                    for _ in 0..n {
                        fit.push(c.point(11)?);
                    }
                    c.point(12);
                    c.point(13);
                }
            }
            Some(chords(spline_points(degree, control, knots, weights, fit)))
        }
        _ => None,
    }
}

/// Points along a spline edge: eight to each of its pieces.
fn spline_points(degree: i64, control: Vec<Point>, knots: Vec<f64>, weights: Vec<f64>, fit: Vec<Point>) -> Vec<Point> {
    let fallback = if fit.len() >= 2 { fit.clone() } else { control.clone() };
    let curve = usize::try_from(degree)
        .ok()
        .and_then(|degree| Spline::new(degree, control, knots, weights, false))
        .or_else(|| Spline::through(&fit, false));
    let Some(curve) = curve else { return fallback };
    let (from, to) = curve.domain();
    let mut at: Vec<f64> = curve.knots().iter().copied().filter(|k| (from..=to).contains(k)).collect();
    at.dedup();
    let mut steps = if curve.degree() == 1 { 1 } else { 8 };
    if at.len() < 5 && steps > 1 {
        steps = 32;
    }
    let mut points = vec![curve.point_at(from)];
    for w in at.windows(2) {
        points.extend((1..=steps).map(|i| curve.point_at(w[0] + (w[1] - w[0]) * f64::from(i) / f64::from(steps))));
    }
    points
}

/// The boundary loops, pattern, scale and angle of one HATCH's AcDbHatch data.
fn hatch_geometry(c: &mut Cursor, name: &str, solid: bool) -> Option<Geometry> {
    let paths = c.find(91)?.parse::<usize>().ok()?;
    let mut loops = Vec::new();
    for _ in 0..paths {
        let flags = c.find(92)?.parse::<i64>().ok()?;
        let mut vertices = Vec::new();
        if flags & 2 != 0 {
            let bulges = c.int(72)? != 0;
            c.int(73)?;
            for _ in 0..c.int(93)? {
                let p = c.point(10)?;
                let bulge = if bulges { c.num(42).unwrap_or(0.0) } else { 0.0 };
                vertices.push(Vertex::new(p, bulge));
            }
        } else {
            let mut edges = Vec::new();
            for _ in 0..c.int(93)? {
                edges.extend(edge(c)?);
            }
            loops.extend(rings(&edges).into_iter().filter(|r| r.len() >= 2));
        }
        if let Some(n) = c.int(97) {
            for _ in 0..n {
                c.take(330);
            }
        }
        if vertices.len() >= 2 {
            loops.push(vertices);
        }
    }
    if loops.is_empty() {
        return None;
    }
    let (mut scale, mut angle) = (1.0, 0.0);
    // The pattern's lines as they lie in the drawing.
    let (mut kind, mut double) = (1, false);
    let mut lines: Vec<PatternLine> = Vec::new();
    let (mut gradient, mut gradient_angle, mut colors, mut gradient_name) = (false, 0.0, Vec::new(), "LINEAR");
    while let Some(code) = c.peek() {
        match code {
            52 => angle = c.num(52).unwrap_or(0.0),
            41 => scale = c.num(41).unwrap_or(1.0),
            450 => gradient = c.int(450) == Some(1),
            460 => gradient_angle = c.num(460).unwrap_or(0.0).to_degrees(),
            63 => colors.extend(c.int(63).map(|i| i.clamp(1, 255) as u8)),
            470 => gradient_name = c.take(470).unwrap_or("LINEAR"),
            76 => kind = c.int(76).unwrap_or(1),
            77 => double = c.int(77) == Some(1),
            53 => lines.push(pattern_line(c)),
            _ => c.at += 1,
        }
    }
    if gradient {
        let kind = GradientKind::from_name(gradient_name).unwrap_or(GradientKind::Linear);
        let (from, to) = (colors.first().copied().unwrap_or(5), colors.get(1).copied().unwrap_or(2));
        let pattern = HatchPattern::Gradient { kind, from, to };
        return Some(Geometry::Hatch { origin: Default::default(), loops, pattern, scale: 1.0, angle: gradient_angle });
    }
    let scale = if scale > 0.0 { scale } else { 1.0 };
    if solid {
        return Some(Geometry::Hatch { origin: Default::default(), loops, pattern: HatchPattern::Solid, scale, angle });
    }
    // Where the pattern starts: its first line's base point.
    let origin = lines.first().map_or(Point::ORIGIN, |l| l.base);
    let kind = match kind {
        0 => PatternKind::User { double },
        1 => PatternKind::Predefined,
        _ => PatternKind::Custom,
    };
    let (pattern, scale) = pattern_of(name, kind, lines, (origin, scale, angle));
    Some(Geometry::Hatch { origin, loops, pattern, scale, angle })
}

/// One line of a pattern's definition, as it lies in the drawing.
fn pattern_line(c: &mut Cursor) -> PatternLine {
    let angle = c.num(53).unwrap_or(0.0);
    let mut pair = |x: i32| {
        let at = c.num(x).unwrap_or(0.0);
        Point::new(at, c.num(x + 1).unwrap_or(0.0))
    };
    let (base, offset) = (pair(43), pair(45));
    let mut dashes = Vec::new();
    for _ in 0..c.int(79).unwrap_or(0) {
        dashes.extend(c.num(49));
    }
    PatternLine { angle, base, offset, dashes }
}

/// The pattern called `name` whose `lines` lie so in the drawing, and its
/// scale, in a hatch from `origin` at `scale` and `angle`: one Oxidraft
/// has, if it draws the same, or the drawing's own.
fn pattern_of(
    name: &str,
    kind: PatternKind,
    lines: Vec<PatternLine>,
    (origin, scale, angle): (Point, f64, f64),
) -> (HatchPattern, f64) {
    let across = |l: &PatternLine| Point::ORIGIN.polar(1.0, l.angle).cross(l.offset);
    if lines.is_empty() || lines.iter().any(|l| across(l).abs() < 1e-12) {
        // Nothing to draw it by: patterns not known show as ANSI31.
        return (HatchPattern::from_name(name).unwrap_or_default(), scale);
    }
    let lines: Vec<PatternLine> = lines
        .iter()
        .map(|l| PatternLine {
            angle: l.angle - angle,
            base: (l.base - origin).rotated_about(Point::ORIGIN, -angle) * (1.0 / scale),
            offset: Point::new(l.offset.dot(Point::ORIGIN.polar(1.0, l.angle)), across(l)) * (1.0 / scale),
            dashes: l.dashes.iter().map(|d| d / scale).collect(),
        })
        .collect();
    // The lines are as far apart as they say, whatever the scale does: it
    // may be of another pattern of that name, or left at 1.
    if let Some((pattern, apart)) = HatchPattern::matching(name, &lines) {
        return (pattern, if (apart - 1.0).abs() > 1e-6 { apart * scale } else { scale });
    }
    (HatchPattern::Custom(CustomPattern::new(PatternDef { name: name.into(), kind, lines })), scale)
}

/// Every HATCH in a text DXF file.
pub(crate) fn read_hatches(dxf: &[u8]) -> Vec<RawHatch> {
    if dxf.starts_with(b"AutoCAD Binary DXF") {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(dxf);
    let lines: Vec<&str> = text.lines().collect();
    let pairs: Vec<(i32, &str)> =
        lines.chunks(2).filter_map(|p| Some((p[0].trim().parse().ok()?, p.get(1)?.trim()))).collect();
    let mut out = Vec::new();
    let (mut section, mut block): (&str, Option<String>) = ("", None);
    let mut position = 0;
    let mut i = 0;
    while i < pairs.len() {
        let (code, value) = pairs[i];
        i += 1;
        if code != 0 {
            continue;
        }
        let end = pairs[i..].iter().position(|p| p.0 == 0).map_or(pairs.len(), |n| i + n);
        let body = &pairs[i..end];
        match value {
            "SECTION" => {
                section = body.iter().find(|p| p.0 == 2).map_or("", |p| p.1);
                position = 0;
            }
            "BLOCK" => block = body.iter().find(|p| p.0 == 2).map(|p| p.1.to_string()),
            "ENDBLK" => block = None,
            "HATCH" if section == "ENTITIES" || section == "BLOCKS" => {
                let mut h = RawHatch {
                    handle: 0,
                    position,
                    block: if section == "BLOCKS" { block.clone() } else { None },
                    paper_space: false,
                    layer: "0".into(),
                    color: Color::ByLayer,
                    linetype: linetype::BYLAYER.into(),
                    lineweight: Lineweight::ByLayer,
                    geometry: Geometry::Hatch {
                        origin: Default::default(),
                        loops: Vec::new(),
                        pattern: HatchPattern::Solid,
                        scale: 1.0,
                        angle: 0.0,
                    },
                };
                let (mut name, mut solid) = ("", false);
                // Common entity data and the pattern name come before the boundary.
                for &(c, v) in body.iter().take_while(|p| p.0 != 91) {
                    match c {
                        5 => h.handle = u64::from_str_radix(v, 16).unwrap_or(0),
                        8 => h.layer = v.to_string(),
                        6 => h.linetype = linetype_from_dxf(v),
                        62 => h.color = color_from_raw(v.parse().unwrap_or(256)),
                        370 => h.lineweight = lineweight_from_dxf(v.parse().unwrap_or(0)),
                        67 => h.paper_space = v == "1",
                        2 => name = v,
                        70 => solid = v == "1",
                        _ => {}
                    }
                }
                if let Some(g) = hatch_geometry(&mut Cursor { pairs: body, at: 0 }, name, solid) {
                    h.geometry = g;
                    out.push(h);
                }
            }
            "ENDSEC" | "SEQEND" | "VERTEX" | "ATTRIB" => {}
            _ if section == "ENTITIES" => position += 1,
            _ => {}
        }
        if value == "HATCH" && section == "ENTITIES" {
            position += 1;
        }
        i = end;
    }
    out
}

/// A float as DXF text.
pub(crate) fn num(v: f64) -> String {
    let s = format!("{v}");
    if s.contains(['.', 'e', 'E']) { s } else { format!("{s}.0") }
}

/// The AcDbHatch data of a hatch: polyline boundary paths and, for line
/// patterns, the pattern lines scaled and rotated into drawing units.
pub(crate) fn hatch_data(g: &Geometry) -> Vec<(i32, String)> {
    let Geometry::Hatch { loops, pattern, scale, angle, origin } = g else { return Vec::new() };
    let solid = pattern.is_fill();
    // A gradient is a solid fill with its colors after the seed points.
    let name = if solid { "SOLID" } else { pattern.name() };
    let mut out: Vec<(i32, String)> = vec![
        (100, "AcDbHatch".into()),
        (10, num(0.0)),
        (20, num(0.0)),
        (30, num(0.0)),
        (210, num(0.0)),
        (220, num(0.0)),
        (230, num(1.0)),
        (2, name.into()),
        (70, i32::from(solid).to_string()),
        (71, "0".into()),
        (91, loops.len().to_string()),
    ];
    for l in loops {
        let bulges = l.iter().any(|v| v.bulge.abs() > 1e-12);
        out.extend([
            (92, "2".into()),
            (72, i32::from(bulges).to_string()),
            (73, "1".into()),
            (93, l.len().to_string()),
        ]);
        for v in l {
            out.extend([(10, num(v.point.x)), (20, num(v.point.y))]);
            if bulges {
                out.push((42, num(v.bulge)));
            }
        }
        out.push((97, "0".into()));
    }
    let (kind, double) = match pattern {
        HatchPattern::Custom(p) => match p.kind {
            PatternKind::User { double } => (0, double),
            PatternKind::Predefined => (1, false),
            PatternKind::Custom => (2, false),
        },
        _ => (1, false),
    };
    out.extend([(75, "0".into()), (76, kind.to_string())]);
    if !solid {
        out.extend([(52, num(*angle)), (41, num(*scale)), (77, i32::from(double).to_string())]);
        let lines = pattern.lines();
        out.push((78, lines.len().to_string()));
        for l in lines.iter() {
            let a = l.angle + angle;
            let base = *origin + (l.base * *scale).rotated_about(Point::ORIGIN, *angle);
            // From one line to the next.
            let offset = (l.offset * *scale).rotated_about(Point::ORIGIN, a);
            out.extend([
                (53, num(a)),
                (43, num(base.x)),
                (44, num(base.y)),
                (45, num(offset.x)),
                (46, num(offset.y)),
                (79, l.dashes.len().to_string()),
            ]);
            out.extend(l.dashes.iter().map(|d| (49, num(d * scale))));
        }
    }
    out.push((98, "0".into()));
    if let HatchPattern::Gradient { kind, from, to } = *pattern {
        out.extend([
            (450, "1".into()),
            (451, "0".into()),
            (452, "0".into()),
            (453, "2".into()),
            (460, num(angle.to_radians())),
            (461, num(0.0)),
            (462, num(0.0)),
        ]);
        for (value, color) in [(0.0, from), (1.0, to)] {
            let (r, g, b) = oxidraft_model::aci_rgb(color);
            let rgb = (i64::from(r) << 16) | (i64::from(g) << 8) | i64::from(b);
            out.extend([(463, num(value)), (63, color.to_string()), (421, rgb.to_string())]);
        }
        out.push((470, kind.name().into()));
    }
    out
}

/// The z of the POINT that stands in for a hatch until [`insert_hatches`]
/// swaps it; no 2D drawing puts a real point there.
pub(crate) const PLACEHOLDER_Z: f64 = -7.0e7;

/// Swaps each placeholder POINT for a HATCH. The crate writes the POINT's
/// handle, owner and common entity data; its X coordinate is the index into
/// `hatches` of the AcDbHatch data that replaces its own.
pub(crate) fn insert_hatches(dxf: &[u8], hatches: &[Vec<(i32, String)>]) -> Vec<u8> {
    if hatches.is_empty() {
        return dxf.to_vec();
    }
    let text = String::from_utf8_lossy(dxf);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let pairs: Vec<&[&str]> = lines.chunks(2).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < pairs.len() {
        let pair = pairs[i];
        let is_point = pair[0].trim() == "0" && pair.get(1).is_some_and(|v| v.trim() == "POINT");
        if !is_point {
            pair.iter().for_each(|l| out.push_str(l));
            i += 1;
            continue;
        }
        let end = (i + 1..pairs.len()).find(|&j| pairs[j][0].trim() == "0").unwrap_or(pairs.len());
        let entity = &pairs[i..end];
        let subclass =
            entity.iter().position(|p| p[0].trim() == "100" && p.get(1).is_some_and(|v| v.trim() == "AcDbPoint"));
        let value =
            |code: &str| entity.iter().find(|p| p[0].trim() == code).and_then(|p| p.get(1)?.trim().parse::<f64>().ok());
        let index = value("10").filter(|_| value("30") == Some(PLACEHOLDER_Z)).map(|x| x as usize);
        let (Some(subclass), Some(data)) = (subclass, index.and_then(|n| hatches.get(n))) else {
            entity.iter().for_each(|p| p.iter().for_each(|l| out.push_str(l)));
            i = end;
            continue;
        };
        let end_of_line = eol(pair[0]);
        out.push_str(pair[0]);
        out.push_str(&format!("HATCH{end_of_line}"));
        for p in &entity[1..subclass] {
            p.iter().for_each(|l| out.push_str(l));
        }
        for (code, value) in data {
            out.push_str(&format!("{code:>3}{end_of_line}{value}{end_of_line}"));
        }
        i = end;
    }
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_edge_boundaries_with_clockwise_arcs() {
        // A 10x10 square whose top edge is a clockwise half circle, stored with
        // negated angles: from 0° clockwise to -180°, dipping into the square.
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\nFill\n62\n3\n100\nAcDbHatch\n2\nSOLID\n70\n1\n91\n1\n92\n1\n93\n4\n\
72\n1\n10\n0\n20\n0\n11\n10\n21\n0\n\
72\n1\n10\n10\n20\n0\n11\n10\n21\n10\n\
72\n2\n10\n5\n20\n10\n40\n5\n50\n0\n51\n180\n73\n0\n\
72\n1\n10\n0\n20\n10\n11\n0\n21\n0\n\
97\n0\n75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n";
        let hatches = read_hatches(dxf.as_bytes());
        assert_eq!(hatches.len(), 1);
        let h = &hatches[0];
        assert_eq!((h.layer.as_str(), h.color, h.block.as_deref()), ("Fill", Color::Index(3), None));
        let Geometry::Hatch { loops, pattern: HatchPattern::Solid, .. } = &h.geometry else { panic!() };
        let l = &loops[0];
        assert_eq!(l.len(), 4);
        // The arc starts at (10,10) and turns clockwise: bulge -1.
        assert!(l[2].point.approx_eq(Point::new(10.0, 10.0)) && (l[2].bulge + 1.0).abs() < 1e-9, "{:?}", l[2]);
        let area = Geometry::Polyline { vertices: l.clone(), closed: true }.area().unwrap();
        assert!((area - (100.0 - std::f64::consts::PI * 12.5)).abs() < 1e-6, "{area}");
    }

    /// A DXF of one hatch: its name, boundary paths of edges, and what
    /// follows them.
    fn hatch_of(name: &str, paths: &[Vec<String>], after: &str) -> Geometry {
        let mut dxf =
            format!("0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n100\nAcDbHatch\n2\n{name}\n70\n0\n91\n{}\n", paths.len());
        for p in paths {
            dxf += &format!("92\n1\n93\n{}\n{}97\n0\n", p.len(), p.concat());
        }
        dxf += &format!("75\n0\n76\n1\n{after}98\n0\n0\nENDSEC\n0\nEOF\n");
        read_hatches(dxf.as_bytes()).remove(0).geometry
    }

    fn line_edge(a: (f64, f64), b: (f64, f64)) -> String {
        format!("72\n1\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a.0, a.1, b.0, b.1)
    }

    /// Each ring's area.
    fn areas(g: &Geometry) -> Vec<f64> {
        let Geometry::Hatch { loops, .. } = g else { panic!() };
        loops.iter().map(|l| Geometry::Polyline { vertices: l.clone(), closed: true }.area().unwrap().abs()).collect()
    }

    #[test]
    fn edges_in_any_order_and_direction_join_into_rings() {
        // A wall as AutoCAD keeps it: its sides neither in order nor all
        // the same way round.
        let wall = vec![
            line_edge((119.0, 3.0), (119.0, 0.0)),
            line_edge((0.0, 0.0), (119.0, 0.0)),
            line_edge((0.0, 3.0), (0.0, 0.0)),
            line_edge((0.0, 3.0), (119.0, 3.0)),
        ];
        let got = areas(&hatch_of("ANSI31", std::slice::from_ref(&wall), ""));
        assert!(got.len() == 1 && (got[0] - 357.0).abs() < 1e-9, "{got:?}");
        // Two of them in one path, sides mixed, are two rings.
        let other = [
            line_edge((200.0, 0.0), (210.0, 0.0)),
            line_edge((200.0, 10.0), (210.0, 10.0)),
            line_edge((200.0, 10.0), (200.0, 0.0)),
            line_edge((210.0, 0.0), (210.0, 10.0)),
        ];
        let mixed = wall.iter().zip(&other).flat_map(|(a, b)| [a.clone(), b.clone()]).collect();
        let got = areas(&hatch_of("ANSI31", &[mixed], ""));
        assert!(got.len() == 2 && (got[0] - 357.0).abs() < 1e-9 && (got[1] - 100.0).abs() < 1e-9, "{got:?}");
        // A side missing, and one short of its corner: closed straight across.
        let gaps = vec![
            line_edge((10.0, 10.0), (0.0, 10.0)),
            line_edge((0.0, 0.0), (10.0, 0.0)),
            line_edge((10.0, 9.9), (10.0, 0.0)),
        ];
        let got = areas(&hatch_of("ANSI31", &[gaps], ""));
        assert!(got.len() == 1 && (got[0] - 100.0).abs() < 1e-9, "{got:?}");
    }

    #[test]
    fn curved_edges_join_whichever_way_they_run() {
        // A half disc whose arc, clockwise in the file, is met backwards,
        // and a whole circle in a path of its own.
        let arc = "72\n2\n10\n5\n20\n0\n40\n5\n50\n180\n51\n360\n73\n0\n".to_string();
        let circle = "72\n2\n10\n50\n20\n0\n40\n2\n50\n0\n51\n360\n73\n1\n".to_string();
        let g = hatch_of("ANSI31", &[vec![line_edge((0.0, 0.0), (10.0, 0.0)), arc.clone()], vec![circle]], "");
        let (got, pi) = (areas(&g), std::f64::consts::PI);
        assert!((got[0] - 12.5 * pi).abs() < 1e-9 && (got[1] - 4.0 * pi).abs() < 1e-9, "{got:?}");
        let g = hatch_of("ANSI31", &[vec![arc, line_edge((0.0, 0.0), (10.0, 0.0))]], "");
        assert!((areas(&g)[0] - 12.5 * pi).abs() < 1e-9);
        let Geometry::Hatch { loops, .. } = &g else { panic!() };
        assert!(loops[0].iter().any(|v| v.point.approx_eq(Point::new(10.0, 0.0))), "{loops:?}");
        // An ellipse's angles are as seen from its center: at 45 degrees
        // this one is as far across as up.
        let ellipse = "72\n3\n10\n0\n20\n0\n11\n10\n21\n0\n40\n0.5\n50\n0\n51\n45\n73\n1\n".to_string();
        let g = hatch_of("ANSI31", &[vec![ellipse]], "");
        let Geometry::Hatch { loops, .. } = &g else { panic!() };
        let end = loops[0].last().unwrap().point;
        assert!((end.x - end.y).abs() < 1e-9 && (end.x - 20f64.sqrt()).abs() < 1e-9, "{end:?}");
        // A spline edge is the curve, not its control points: this one's
        // highest point is at three quarters of theirs.
        let spline = "72\n4\n94\n3\n73\n0\n74\n0\n95\n8\n96\n4\n".to_string()
            + &"40\n0\n".repeat(4)
            + &"40\n1\n".repeat(4)
            + "10\n0\n20\n0\n10\n0\n20\n4\n10\n10\n20\n4\n10\n10\n20\n0\n";
        let g = hatch_of("ANSI31", &[vec![line_edge((0.0, 0.0), (10.0, 0.0)), spline]], "");
        assert!((g.bounds().max.y - 3.0).abs() < 1e-9, "{:?}", g.bounds());
    }

    #[test]
    fn pattern_lines_say_how_far_apart_they_are() {
        let square = vec![
            line_edge((0.0, 0.0), (10.0, 0.0)),
            line_edge((10.0, 0.0), (10.0, 10.0)),
            line_edge((10.0, 10.0), (0.0, 10.0)),
            line_edge((0.0, 10.0), (0.0, 0.0)),
        ];
        let scale = |name: &str, after: &str| {
            let Geometry::Hatch { scale, .. } = hatch_of(name, std::slice::from_ref(&square), after) else { panic!() };
            scale
        };
        let lines = |turn: f64, dx: f64, dy: f64| {
            format!("52\n{turn}\n41\n1\n77\n0\n78\n1\n53\n{}\n43\n0\n44\n0\n45\n{dx}\n46\n{dy}\n79\n0\n", turn + 45.0)
        };
        // Lines 25.4 apart at a scale of 1, turned a right angle.
        let side = 25.4 / 2f64.sqrt();
        let got = scale("ANSI31", &lines(90.0, -side, -side));
        assert!((got - 8.0).abs() < 1e-9, "{got}");
        // As far apart as the scale makes them: it stays as it is.
        let side = 3.175 / 2f64.sqrt();
        assert_eq!(scale("ANSI31", &lines(0.0, -side, side)), 1.0);
        assert_eq!(scale("ANSI31", "52\n0\n41\n2.5\n77\n0\n78\n0\n"), 2.5);
    }

    #[test]
    fn a_pattern_oxidraft_lacks_is_drawn_and_kept_by_its_lines() {
        let square = vec![
            line_edge((0.0, 0.0), (96.0, 0.0)),
            line_edge((96.0, 0.0), (96.0, 96.0)),
            line_edge((96.0, 96.0), (0.0, 96.0)),
            line_edge((0.0, 96.0), (0.0, 0.0)),
        ];
        // The first two lines of AutoCAD's AR-PARQ1 as it writes them, then
        // turned 30°, twice the size and from (1, 2), as another's.
        let straight = "76\n1\n52\n0\n41\n1\n77\n0\n78\n2\n\
53\n90\n43\n0\n44\n0\n45\n-12\n46\n12\n79\n2\n49\n12\n49\n-12\n\
53\n90\n43\n2\n44\n0\n45\n-12\n46\n12\n79\n2\n49\n12\n49\n-12\n";
        let turn = |x: f64, y: f64| Point::new(x, y).rotated_about(Point::ORIGIN, 30.0) * 2.0;
        let (step, second) = (turn(-12.0, 12.0), Point::new(1.0, 2.0) + turn(2.0, 0.0));
        let turned = format!(
            "76\n2\n52\n30\n41\n2\n77\n0\n78\n2\n\
53\n120\n43\n1\n44\n2\n45\n{x}\n46\n{y}\n79\n2\n49\n24\n49\n-24\n\
53\n120\n43\n{}\n44\n{}\n45\n{x}\n46\n{y}\n79\n2\n49\n24\n49\n-24\n",
            second.x,
            second.y,
            x = step.x,
            y = step.y
        );
        for (name, after, kind) in
            [("AR-PARQ1", straight, PatternKind::Predefined), ("Паркет", turned.as_str(), PatternKind::Custom)]
        {
            let g = hatch_of(name, std::slice::from_ref(&square), after);
            let Geometry::Hatch { pattern: HatchPattern::Custom(p), scale, origin, angle, .. } = &g else {
                panic!("{name}: {g:?}")
            };
            assert_eq!((p.name.as_str(), p.kind, p.lines.len()), (name, kind, 2));
            assert!(p.lines[1].base.approx_eq(Point::new(2.0, 0.0)), "{:?}", p.lines[1]);
            assert!(p.lines[0].offset.approx_eq(Point::new(12.0, 12.0)), "{:?}", p.lines[0]);
            let polys = oxidraft_model::hatch::polygons(&[[(0.0, 0.0), (96.0, 0.0), (96.0, 96.0), (0.0, 96.0)]
                .map(|(x, y)| Vertex::at(Point::new(x, y)))
                .to_vec()]);
            let drawn = oxidraft_model::hatch::pattern_lines(
                &polys,
                HatchPattern::Custom(*p),
                *scale,
                *angle,
                *origin,
                None,
                1000,
            );
            let drawn = drawn.unwrap();
            let long = 12.0 * scale;
            assert!(drawn.iter().all(|(a, b)| a.distance(*b) < long + 1e-9), "{name}: dashes, not whole lines");
            let has = |x: f64, y: f64| {
                let at = |x: f64, y: f64| *origin + Point::new(x, y).rotated_about(Point::ORIGIN, *angle) * *scale;
                let (from, to) = (at(x, y), at(x, y + 12.0));
                drawn
                    .iter()
                    .any(|(a, b)| (a.approx_eq(from) && b.approx_eq(to)) || (a.approx_eq(to) && b.approx_eq(from)))
            };
            // A board, the next one of the row, and the next row's.
            assert!(has(36.0, 12.0) && has(38.0, 12.0) && !has(36.0, 0.0), "{name}: {drawn:?}");
            // Written and read again, it's the same pattern.
            let written = hatch_data(&g);
            let pairs: Vec<(i32, &str)> = written.iter().map(|(c, v)| (*c, v.as_str())).collect();
            let back = hatch_geometry(&mut Cursor { pairs: &pairs, at: 0 }, name, false).unwrap();
            let Geometry::Hatch { pattern, scale: s, angle: a, origin: o, .. } = back else { panic!() };
            assert_eq!((pattern, s, a), (HatchPattern::Custom(*p), *scale, *angle));
            assert!(o.approx_eq(*origin));
        }
        // A user's own crossed lines stay double.
        let user = "76\n0\n52\n0\n41\n5\n77\n1\n78\n2\n53\n0\n43\n0\n44\n0\n45\n0\n46\n5\n79\n0\n\
53\n90\n43\n0\n44\n0\n45\n-5\n46\n0\n79\n0\n";
        let written = hatch_data(&hatch_of("_USER", std::slice::from_ref(&square), user));
        assert!(written.contains(&(76, "0".into())) && written.contains(&(77, "1".into())), "{written:?}");
    }
}
