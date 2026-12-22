//! DIMEDIT, DIMTEDIT and DIMBREAK: a linear dimension's text put back,
//! replaced, turned or moved, its extension lines slanted, and gaps cut
//! where other objects cross it.

use oxidraft_geom::{Point, Segment, curve::Seg};
use oxidraft_model::{
    EntityId, Geometry,
    annotation::{DEFAULT_DIM_STYLE, DimExtra, DimStyle, DropZeros, Inspection, InspectionShape, TextPlace},
};

use crate::{Command, Ctx, Input, Prompt, Step};

/// DIMBREAK's gap at scale 1 (AutoCAD's DIMBREAK size for ISO drawings).
const BREAK_SIZE: f64 = 3.75;

/// Changes a linear dimension's extras (and text); false for other objects.
fn change(ctx: &mut Ctx, id: EntityId, f: &dyn Fn(&mut DimExtra, &mut Option<String>)) -> bool {
    let mut changed = false;
    ctx.doc.update(id, |e| {
        if let Geometry::Dimension { extra, text, .. } = &mut e.geometry {
            f(extra, text);
            changed = true;
        }
    });
    changed
}

#[derive(Clone, PartialEq)]
enum EditStage {
    Option,
    NewText,
    Angle,
    Select(EditKind),
    ObliqueAngle,
}

#[derive(Clone, PartialEq)]
enum EditKind {
    Home,
    New(Option<String>),
    Rotate(f64),
    Oblique,
}

/// DIMEDIT (DED): Home, New text, Rotate the text, or Oblique extension lines.
pub struct DimEdit {
    stage: EditStage,
    ids: Vec<EntityId>,
}

impl Default for DimEdit {
    fn default() -> Self {
        Self { stage: EditStage::Option, ids: Vec::new() }
    }
}

impl Command for DimEdit {
    fn prompt(&self) -> Prompt {
        match self.stage {
            EditStage::Option => Prompt::new("Enter type of dimension editing")
                .with_keywords(&["Home", "New", "Rotate", "Oblique"])
                .with_default("Home"),
            EditStage::NewText => Prompt::new("Enter new dimension text (<> for the measurement)"),
            EditStage::Angle => Prompt::new("Specify angle for dimension text"),
            EditStage::Select(_) => Prompt::new("Select objects"),
            EditStage::ObliqueAngle => Prompt::new("Enter obliquing angle (press ENTER for none)"),
        }
    }

    fn input(&mut self, input: Input, ctx: &mut Ctx) -> Result<Step, String> {
        match (self.stage.clone(), input) {
            (EditStage::Option, Input::Keyword("New")) => self.stage = EditStage::NewText,
            (EditStage::Option, Input::Keyword("Rotate")) => self.stage = EditStage::Angle,
            (EditStage::Option, Input::Keyword("Oblique")) => self.stage = EditStage::Select(EditKind::Oblique),
            (EditStage::Option, Input::Keyword(_) | Input::Enter) => self.stage = EditStage::Select(EditKind::Home),
            (EditStage::NewText, Input::Text(t)) => {
                let text = (t.trim() != "<>").then_some(t);
                self.stage = EditStage::Select(EditKind::New(text));
            }
            (EditStage::Angle, Input::Value(a)) => self.stage = EditStage::Select(EditKind::Rotate(a)),
            (EditStage::Select(EditKind::Oblique), Input::Selection(s)) => {
                self.ids = s.ids;
                self.stage = EditStage::ObliqueAngle;
            }
            (EditStage::ObliqueAngle, input @ (Input::Value(_) | Input::Enter)) => {
                let angle = if let Input::Value(a) = input { Some(a) } else { None };
                let n = self.ids.iter().filter(|id| change(ctx, **id, &|x, _| x.oblique = angle)).count();
                ctx.messages.push(format!("{n} dimension(s) changed."));
                return Ok(Step::Done);
            }
            (EditStage::Select(kind), Input::Selection(s)) => {
                let n = s
                    .ids
                    .iter()
                    .filter(|id| {
                        change(ctx, **id, &|x, text| match &kind {
                            EditKind::Home => (x.text_at, x.text_angle) = (None, None),
                            EditKind::New(t) => *text = t.clone(),
                            EditKind::Rotate(a) => x.text_angle = Some(*a),
                            EditKind::Oblique => {}
                        })
                    })
                    .count();
                ctx.messages.push(format!("{n} dimension(s) changed."));
                return Ok(Step::Done);
            }
            (_, Input::Enter) => return Ok(Step::Done),
            _ => return Err("Invalid input.".into()),
        }
        Ok(Step::Continue)
    }

    fn wants_selection(&self) -> bool {
        matches!(self.stage, EditStage::Select(_))
    }

    fn wants_text(&self) -> bool {
        self.stage == EditStage::NewText
    }

    fn text_with_spaces(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TextStage {
    Select,
    Location(EntityId),
    Angle(EntityId),
}

/// DIMTEDIT (DIMTED): moves a linear dimension's text (its line follows),
/// or sets it Left, Right, Center, Home, or at an Angle.
pub struct DimTEdit {
    stage: TextStage,
}

impl Default for DimTEdit {
    fn default() -> Self {
        Self { stage: TextStage::Select }
    }
}

impl DimTEdit {
    /// The dimension with its text at `at`, its line through it.
    fn moved(g: &Geometry, at: Point) -> Geometry {
        let mut g = g.clone();
        if let Geometry::Dimension { line, extra, .. } = &mut g {
            *line = at;
            extra.text_at = Some(at);
        }
        g
    }

    /// Where the dimension line meets each extension line, left first as
    /// the text reads.
    fn ends(g: &Geometry) -> Option<(Point, Point)> {
        let Geometry::Dimension { p1, p2, line, rotation, aligned, .. } = *g else { return None };
        let r = if aligned { p1.angle_to(p2) } else { rotation };
        let u = Point::ORIGIN.polar(1.0, r);
        let (d1, d2) = (line + u * (p1 - line).dot(u), line + u * (p2 - line).dot(u));
        let reads = Point::ORIGIN.polar(1.0, oxidraft_model::annotation::readable(r));
        Some(if (d2 - d1).dot(reads) >= 0.0 { (d1, d2) } else { (d2, d1) })
    }
}

impl Command for DimTEdit {
    fn prompt(&self) -> Prompt {
        match self.stage {
            TextStage::Select => Prompt::new("Select dimension"),
            TextStage::Location(_) => Prompt::new("Specify new location for dimension text")
                .with_keywords(&["Left", "Right", "Center", "Home", "Angle"]),
            TextStage::Angle(_) => Prompt::new("Specify angle for dimension text"),
        }
    }

    fn input(&mut self, input: Input, ctx: &mut Ctx) -> Result<Step, String> {
        match (self.stage, input) {
            (TextStage::Select, Input::Pick { at, .. }) => {
                let id = ctx.pick(at).ok_or("No object found.")?;
                if !matches!(ctx.doc.entity(id).map(|e| &e.geometry), Some(Geometry::Dimension { .. })) {
                    return Err("Select a linear dimension.".into());
                }
                self.stage = TextStage::Location(id);
            }
            (TextStage::Location(id), Input::Point(p)) => {
                let g = ctx.doc.entity(id).map(|e| e.geometry.clone()).ok_or("The dimension is gone.")?;
                ctx.doc.modify(id, Self::moved(&g, p));
                return Ok(Step::Done);
            }
            (TextStage::Location(id), Input::Keyword("Angle")) => self.stage = TextStage::Angle(id),
            (TextStage::Location(id), Input::Keyword(k)) => {
                let g = ctx.doc.entity(id).map(|e| e.geometry.clone()).ok_or("The dimension is gone.")?;
                let (left, right) = Self::ends(&g).ok_or("Select a linear dimension.")?;
                let at = match k {
                    "Left" => Some(left.lerp(right, 0.2)),
                    "Right" => Some(left.lerp(right, 0.8)),
                    _ => None,
                };
                let home = k == "Home";
                change(ctx, id, &|x, _| {
                    x.text_at = at;
                    if home {
                        x.text_angle = None;
                    }
                });
                return Ok(Step::Done);
            }
            (TextStage::Angle(id), Input::Value(a)) => {
                change(ctx, id, &|x, _| x.text_angle = Some(a));
                return Ok(Step::Done);
            }
            (_, Input::Enter) => return Ok(Step::Done),
            _ => return Err("Invalid input.".into()),
        }
        Ok(Step::Continue)
    }

    fn wants_pick(&self) -> bool {
        self.stage == TextStage::Select
    }

    fn highlighted(&self) -> Vec<EntityId> {
        match self.stage {
            TextStage::Location(id) | TextStage::Angle(id) => vec![id],
            TextStage::Select => Vec::new(),
        }
    }
}

/// The gaps other objects make crossing a dimension's lines (all of them,
/// or only `only`'s).
fn auto_breaks(ctx: &Ctx, id: EntityId, only: Option<EntityId>) -> Vec<(Point, Point)> {
    let Some(e) = ctx.doc.entity(id) else { return Vec::new() };
    let Geometry::Dimension { p1, p2, line, rotation, aligned, text, scale, extra } = &e.geometry else {
        return Vec::new();
    };
    let plain = DimExtra { breaks: Vec::new(), ..(**extra).clone() };
    let prims = e.geometry.in_dim_style(|| {
        oxidraft_model::annotation::dimension_primitives(
            *p1,
            *p2,
            *line,
            *rotation,
            *aligned,
            text.as_deref(),
            *scale,
            &plain,
        )
    });
    let lines: Vec<Segment> = prims
        .iter()
        .filter_map(|g| if let Geometry::Line { start, end } = g { Some(Segment::new(*start, *end)) } else { None })
        .collect();
    let half = BREAK_SIZE * scale / 2.0;
    let space = e.space;
    let mut out = Vec::new();
    for other in ctx.doc.all_entities().filter(|o| o.id != id && o.space == space) {
        if only.is_some_and(|o| o != other.id) {
            continue;
        }
        for s in other.geometry.segments() {
            for l in &lines {
                let seg = Seg::Line(*l);
                for (t, _) in seg.intersections(&s) {
                    let x = l.start.lerp(l.end, t);
                    let u = (l.end - l.start) * (1.0 / l.length().max(1e-12));
                    out.push((x - u * half, x + u * half));
                }
            }
        }
    }
    out
}

#[derive(Clone, PartialEq)]
enum BreakStage {
    Select,
    Multiple,
    Option(Vec<EntityId>),
    First(EntityId),
    Second(EntityId, Point),
}

/// DIMBREAK: gaps in a dimension where objects cross it — all of them
/// (Auto), one picked, or between two points (Manual); Remove takes them out.
pub struct DimBreak {
    stage: BreakStage,
}

impl Default for DimBreak {
    fn default() -> Self {
        Self { stage: BreakStage::Select }
    }
}

impl Command for DimBreak {
    fn prompt(&self) -> Prompt {
        match &self.stage {
            BreakStage::Select => Prompt::new("Select dimension to add/remove break").with_keywords(&["Multiple"]),
            BreakStage::Multiple => Prompt::new("Select dimensions to add/remove break"),
            BreakStage::Option(ids) if ids.len() > 1 => {
                Prompt::new("Enter an option").with_keywords(&["Break", "Remove"]).with_default("Break")
            }
            BreakStage::Option(_) => Prompt::new("Select object to break dimension")
                .with_keywords(&["Auto", "Manual", "Remove"])
                .with_default("Auto"),
            BreakStage::First(_) => Prompt::new("Specify first break point"),
            BreakStage::Second(..) => Prompt::new("Specify second break point"),
        }
    }

    fn input(&mut self, input: Input, ctx: &mut Ctx) -> Result<Step, String> {
        let dimension = |ctx: &Ctx, id: EntityId| {
            matches!(ctx.doc.entity(id).map(|e| &e.geometry), Some(Geometry::Dimension { .. }))
        };
        let add = |ctx: &mut Ctx, id: EntityId, gaps: Vec<(Point, Point)>| {
            change(ctx, id, &|x, _| x.breaks.extend(gaps.iter().copied()));
        };
        match (self.stage.clone(), input) {
            (BreakStage::Select, Input::Keyword(_)) => self.stage = BreakStage::Multiple,
            (BreakStage::Select, Input::Pick { at, .. }) => {
                let id = ctx.pick(at).filter(|id| dimension(ctx, *id)).ok_or("Select a linear dimension.")?;
                self.stage = BreakStage::Option(vec![id]);
            }
            (BreakStage::Multiple, Input::Selection(s)) => {
                let ids: Vec<EntityId> = s.ids.into_iter().filter(|id| dimension(ctx, *id)).collect();
                if ids.is_empty() {
                    return Ok(Step::Done);
                }
                self.stage = BreakStage::Option(ids);
            }
            (BreakStage::Option(ids), Input::Keyword("Remove")) => {
                for id in ids {
                    change(ctx, id, &|x, _| x.breaks.clear());
                }
                return Ok(Step::Done);
            }
            (BreakStage::Option(ids), Input::Keyword("Manual")) if ids.len() == 1 => {
                self.stage = BreakStage::First(ids[0]);
            }
            (BreakStage::Option(ids), Input::Keyword(_) | Input::Enter) => {
                let mut count = 0;
                for id in ids {
                    let gaps = auto_breaks(ctx, id, None);
                    count += gaps.len();
                    change(ctx, id, &|x, _| x.breaks.clear());
                    add(ctx, id, gaps);
                }
                ctx.messages.push(format!("{count} break(s) made."));
                return Ok(Step::Done);
            }
            (BreakStage::Option(ids), Input::Pick { at, .. }) if ids.len() == 1 => {
                let object =
                    ctx.pick(at).filter(|o| *o != ids[0]).ok_or("Select an object that crosses the dimension.")?;
                let gaps = auto_breaks(ctx, ids[0], Some(object));
                if gaps.is_empty() {
                    return Err("That object doesn't cross the dimension.".into());
                }
                add(ctx, ids[0], gaps);
            }
            (BreakStage::First(id), Input::Point(p)) => self.stage = BreakStage::Second(id, p),
            (BreakStage::Second(id, a), Input::Point(b)) => {
                add(ctx, id, vec![(a, b)]);
                return Ok(Step::Done);
            }
            (_, Input::Enter) => return Ok(Step::Done),
            _ => return Err("Invalid input.".into()),
        }
        Ok(Step::Continue)
    }

    fn wants_pick(&self) -> bool {
        matches!(&self.stage, BreakStage::Select) || matches!(&self.stage, BreakStage::Option(ids) if ids.len() == 1)
    }

    fn wants_selection(&self) -> bool {
        self.stage == BreakStage::Multiple
    }

    fn base_point(&self) -> Option<Point> {
        match self.stage {
            BreakStage::Second(_, p) => Some(p),
            _ => None,
        }
    }

    fn highlighted(&self) -> Vec<EntityId> {
        match &self.stage {
            BreakStage::Option(ids) => ids.clone(),
            BreakStage::First(id) | BreakStage::Second(id, _) => vec![*id],
            _ => Vec::new(),
        }
    }
}

/// TOLERANCE (TOL): a feature control frame placed where picked. Its
/// content comes typed as AutoCAD writes it, or from the app's Geometric
/// Tolerance dialog.
#[derive(Default)]
pub struct Tolerance {
    content: Option<String>,
    height: f64,
}

impl Command for Tolerance {
    fn start(&mut self, vars: &crate::Vars) -> Option<String> {
        self.height = oxidraft_model::annotation::dim_style().text_height * vars.dim_scale;
        None
    }

    fn prompt(&self) -> Prompt {
        match self.content {
            None => Prompt::new("Enter tolerance (as {\\Fgdt;j}%%v0.1%%vA, rows split by ^J)"),
            Some(_) => Prompt::new("Enter tolerance location"),
        }
    }

    fn input(&mut self, input: Input, ctx: &mut Ctx) -> Result<Step, String> {
        match (&self.content, input) {
            (None, Input::Text(t)) if !t.trim().is_empty() => self.content = Some(t),
            (Some(content), Input::Point(p)) => {
                ctx.doc.add(Geometry::Tolerance {
                    position: p,
                    height: self.height,
                    rotation: 0.0,
                    content: content.clone(),
                });
                return Ok(Step::Done);
            }
            (_, Input::Enter) => return Ok(Step::Done),
            _ => return Err("Enter the tolerance, then its location.".into()),
        }
        Ok(Step::Continue)
    }

    fn preview(&self, cursor: Point) -> Vec<Geometry> {
        match &self.content {
            Some(c) => {
                vec![Geometry::Tolerance { position: cursor, height: self.height, rotation: 0.0, content: c.clone() }]
            }
            None => Vec::new(),
        }
    }

    fn wants_text(&self) -> bool {
        self.content.is_none()
    }

    fn text_with_spaces(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, PartialEq)]
enum JogStage {
    Select,
    Remove,
    Location(EntityId),
}

/// DIMJOGLINE (DJL): a jog in a linear dimension's line, where picked (or
/// halfway); Remove takes it out.
pub struct DimJogLine {
    stage: JogStage,
}

impl Default for DimJogLine {
    fn default() -> Self {
        Self { stage: JogStage::Select }
    }
}

impl Command for DimJogLine {
    fn prompt(&self) -> Prompt {
        match self.stage {
            JogStage::Select => Prompt::new("Select dimension to add jog").with_keywords(&["Remove"]),
            JogStage::Remove => Prompt::new("Select jog to remove"),
            JogStage::Location(_) => Prompt::new("Specify jog location (or press ENTER)"),
        }
    }

    fn input(&mut self, input: Input, ctx: &mut Ctx) -> Result<Step, String> {
        let dimension = |ctx: &Ctx, at: Point| {
            ctx.pick(at)
                .filter(|id| matches!(ctx.doc.entity(*id).map(|e| &e.geometry), Some(Geometry::Dimension { .. })))
        };
        match (self.stage, input) {
            (JogStage::Select, Input::Keyword(_)) => self.stage = JogStage::Remove,
            (JogStage::Select, Input::Pick { at, .. }) => {
                self.stage = JogStage::Location(dimension(ctx, at).ok_or("Select a linear dimension.")?);
            }
            (JogStage::Remove, Input::Pick { at, .. }) => {
                let id = dimension(ctx, at).ok_or("Select a jogged dimension.")?;
                change(ctx, id, &|x, _| x.jog = None);
                return Ok(Step::Done);
            }
            (JogStage::Location(id), input @ (Input::Point(_) | Input::Enter)) => {
                let at = match input {
                    Input::Point(p) => p,
                    _ => match ctx.doc.entity(id).map(|e| &e.geometry) {
                        Some(Geometry::Dimension { p1, p2, line, rotation, aligned, .. }) => {
                            let r = if *aligned { p1.angle_to(*p2) } else { *rotation };
                            let u = Point::ORIGIN.polar(1.0, r);
                            let (d1, d2) = (*line + u * (*p1 - *line).dot(u), *line + u * (*p2 - *line).dot(u));
                            d1.lerp(d2, 0.25)
                        }
                        _ => return Ok(Step::Done),
                    },
                };
                change(ctx, id, &|x, _| x.jog = Some(at));
                return Ok(Step::Done);
            }
            (_, Input::Enter) => return Ok(Step::Done),
            _ => return Err("Select a dimension.".into()),
        }
        Ok(Step::Continue)
    }

    fn wants_pick(&self) -> bool {
        matches!(self.stage, JogStage::Select | JogStage::Remove)
    }

    fn highlighted(&self) -> Vec<EntityId> {
        match self.stage {
            JogStage::Location(id) => vec![id],
            _ => Vec::new(),
        }
    }
}

/// The dimension variables DIMOVERRIDE can set on a dimension.
const OVERRIDABLE: &[&str] = &[
    "DIMTXT", "DIMASZ", "DIMEXO", "DIMEXE", "DIMGAP", "DIMDEC", "DIMLFAC", "DIMRND", "DIMZIN", "DIMTAD", "DIMTIH",
    "DIMSE1", "DIMSE2", "DIMSD1", "DIMSD2",
];

fn set_variable(style: &mut DimStyle, name: &str, v: f64) -> Result<(), String> {
    let whole = |most: f64| (0.0..=most).contains(&v) && v.fract() == 0.0;
    match name {
        "DIMTXT" if v > 0.0 => style.text_height = v,
        "DIMASZ" if v >= 0.0 => style.arrow_size = v,
        "DIMEXO" if v >= 0.0 => style.ext_offset = v,
        "DIMEXE" if v >= 0.0 => style.ext_beyond = v,
        "DIMGAP" => style.gap = v,
        "DIMDEC" if whole(8.0) => style.decimals = v as usize,
        "DIMLFAC" if v > 0.0 => style.linear_factor = v,
        "DIMRND" if v >= 0.0 => style.rounding = v,
        // 4 for the zero before the point, 8 for those at the end.
        "DIMZIN" if whole(15.0) => {
            style.zeros = DropZeros { leading: v as u8 & 4 != 0, trailing: v as u8 & 8 != 0 };
        }
        // The text in the line, above it or below it.
        "DIMTAD" if v == 0.0 => style.place = TextPlace::Centered,
        "DIMTAD" if v == 1.0 => style.place = TextPlace::Above,
        "DIMTAD" if v == 4.0 => style.place = TextPlace::Below,
        // On (1) or off (0): the text level, and an extension line or a
        // half of the dimension line left out.
        "DIMTIH" if whole(1.0) => style.level = v != 0.0,
        "DIMSE1" if whole(1.0) => style.no_ext[0] = v != 0.0,
        "DIMSE2" if whole(1.0) => style.no_ext[1] = v != 0.0,
        "DIMSD1" if whole(1.0) => style.no_line[0] = v != 0.0,
        "DIMSD2" if whole(1.0) => style.no_line[1] = v != 0.0,
        _ => return Err(format!("Invalid value for {name}.")),
    }
    Ok(())
}

fn variable(style: &DimStyle, name: &str) -> String {
    match name {
        "DIMTXT" => format!("{:.4}", style.text_height),
        "DIMASZ" => format!("{:.4}", style.arrow_size),
        "DIMEXO" => format!("{:.4}", style.ext_offset),
        "DIMEXE" => format!("{:.4}", style.ext_beyond),
        "DIMGAP" => format!("{:.4}", style.gap),
        "DIMLFAC" => format!("{:.4}", style.linear_factor),
        "DIMRND" => format!("{:.4}", style.rounding),
        "DIMZIN" => (u8::from(style.zeros.leading) * 4 + u8::from(style.zeros.trailing) * 8).to_string(),
        "DIMTAD" => match style.place {
            TextPlace::Centered => "0".into(),
            TextPlace::Above => "1".into(),
            TextPlace::Below => "4".into(),
        },
        "DIMTIH" => u8::from(style.level).to_string(),
        "DIMSE1" => u8::from(style.no_ext[0]).to_string(),
        "DIMSE2" => u8::from(style.no_ext[1]).to_string(),
        "DIMSD1" => u8::from(style.no_line[0]).to_string(),
        "DIMSD2" => u8::from(style.no_line[1]).to_string(),
        _ => style.decimals.to_string(),
    }
}

#[derive(Clone, PartialEq)]
enum OverrideStage {
    Name,
    Value(String),
    Select,
    Clear,
}

/// DIMOVERRIDE (DOV): dimension variables set on the selected dimensions
/// alone ([`OVERRIDABLE`]), or Cleared.
pub struct DimOverride {
    stage: OverrideStage,
    /// The drawing's style with the new values, to show.
    style: DimStyle,
    changed: Vec<(String, f64)>,
}

impl Default for DimOverride {
    fn default() -> Self {
        Self { stage: OverrideStage::Name, style: DEFAULT_DIM_STYLE, changed: Vec::new() }
    }
}

/// Gives the dimensions among `ids` the style `f` makes of their own (or
/// the drawing's), and says how many there were.
fn restyle(ctx: &mut Ctx, ids: &[EntityId], f: &dyn Fn(DimStyle) -> DimStyle) -> usize {
    let drawing = ctx.doc.dim_style();
    let mut count = 0;
    for id in ids {
        ctx.doc.update(*id, |e| {
            let style = f(e.geometry.own_dim_style().unwrap_or(drawing));
            count += usize::from(e.geometry.set_own_dim_style((style != drawing).then_some(style)));
        });
    }
    count
}

impl Command for DimOverride {
    fn prepare(&mut self, doc: &oxidraft_model::Document) -> Option<String> {
        self.style = doc.dim_style();
        None
    }

    fn prompt(&self) -> Prompt {
        match &self.stage {
            OverrideStage::Name if !self.changed.is_empty() => Prompt::new("Enter dimension variable name to override"),
            OverrideStage::Name => {
                Prompt::new("Enter dimension variable name to override").with_keywords(&["Clear overrides"])
            }
            OverrideStage::Value(name) => {
                Prompt::new("Enter new value for dimension variable").with_default(variable(&self.style, name))
            }
            OverrideStage::Select | OverrideStage::Clear => Prompt::new("Select objects"),
        }
    }

    fn input(&mut self, input: Input, ctx: &mut Ctx) -> Result<Step, String> {
        match (self.stage.clone(), input) {
            (OverrideStage::Name, Input::Keyword(_)) => self.stage = OverrideStage::Clear,
            (OverrideStage::Name, Input::Text(t)) => {
                let name = t.trim().to_ascii_uppercase();
                // Text is wanted here, so the option comes as such.
                if self.changed.is_empty() && !name.is_empty() && "CLEAR OVERRIDES".starts_with(&name) {
                    self.stage = OverrideStage::Clear;
                    return Ok(Step::Continue);
                }
                if !OVERRIDABLE.contains(&name.as_str()) {
                    return Err(format!("Can override {}.", OVERRIDABLE.join(", ")));
                }
                self.stage = OverrideStage::Value(name);
            }
            (OverrideStage::Name, Input::Enter) if !self.changed.is_empty() => self.stage = OverrideStage::Select,
            (OverrideStage::Value(name), Input::Value(v)) => {
                set_variable(&mut self.style, &name, v)?;
                self.changed.push((name, v));
                self.stage = OverrideStage::Name;
            }
            (OverrideStage::Value(_), Input::Enter) => self.stage = OverrideStage::Name,
            (OverrideStage::Select, Input::Selection(s)) => {
                // The rest stays as each dimension has it.
                let n = restyle(ctx, &s.ids, &|mut style| {
                    self.changed.iter().for_each(|(name, v)| set_variable(&mut style, name, *v).unwrap_or_default());
                    style
                });
                ctx.messages.push(format!("{n} dimension(s) overridden."));
                return Ok(Step::Done);
            }
            (OverrideStage::Clear, Input::Selection(s)) => {
                // Its length factor belongs to what it measures: without it,
                // a detail's dimensions would state wrong lengths.
                let drawing = ctx.doc.dim_style();
                let n = restyle(ctx, &s.ids, &|own| DimStyle { linear_factor: own.linear_factor, ..drawing });
                ctx.messages.push(format!("{n} dimension(s) cleared."));
                return Ok(Step::Done);
            }
            (_, Input::Enter) => return Ok(Step::Done),
            _ => return Err("Invalid input.".into()),
        }
        Ok(Step::Continue)
    }

    fn wants_selection(&self) -> bool {
        matches!(self.stage, OverrideStage::Select | OverrideStage::Clear)
    }

    fn wants_text(&self) -> bool {
        self.stage == OverrideStage::Name
    }
}

/// DIMUPDATE (-DIMSTYLE Apply): the selected dimensions back to the
/// drawing's dimension style, their overrides cleared.
#[derive(Default)]
pub struct DimUpdate;

impl Command for DimUpdate {
    fn prompt(&self) -> Prompt {
        Prompt::new("Select objects")
    }

    fn input(&mut self, input: Input, ctx: &mut Ctx) -> Result<Step, String> {
        let Input::Selection(s) = input else { return Ok(Step::Done) };
        let drawing = ctx.doc.dim_style();
        let n = restyle(ctx, &s.ids, &|_| drawing);
        ctx.messages.push(format!("{n} dimension(s) updated to the current style."));
        Ok(Step::Done)
    }

    fn wants_selection(&self) -> bool {
        true
    }
}

/// DIMREASSOCIATE and DIMDISASSOCIATE: dimensions made to follow the
/// objects their points lie on, or made to stop (DIMREGEN brings them all
/// up to date).
#[derive(Clone, Copy, PartialEq)]
pub enum AssocAction {
    Reassociate,
    Disassociate,
}

pub struct DimAssocCmd {
    action: AssocAction,
}

impl DimAssocCmd {
    pub fn new(action: AssocAction) -> Self {
        Self { action }
    }
}

impl Command for DimAssocCmd {
    fn prompt(&self) -> Prompt {
        Prompt::new("Select dimensions")
    }

    fn input(&mut self, input: Input, ctx: &mut Ctx) -> Result<Step, String> {
        let Input::Selection(s) = input else { return Ok(Step::Done) };
        let dims: Vec<EntityId> = s
            .ids
            .into_iter()
            .filter(|id| ctx.doc.entity(*id).is_some_and(|e| !e.geometry.dim_def_points().is_empty()))
            .collect();
        match self.action {
            AssocAction::Reassociate => {
                let points: usize = dims.iter().map(|id| ctx.doc.associate_dimension(*id)).sum();
                ctx.messages.push(format!("{} dimension(s): {points} point(s) associated.", dims.len()));
            }
            AssocAction::Disassociate => {
                let n = dims.iter().filter(|id| ctx.doc.dim_assoc(**id).is_some()).count();
                for id in &dims {
                    ctx.doc.set_dim_assoc(*id, None);
                }
                ctx.messages.push(format!("{n} disassociated."));
            }
        }
        Ok(Step::Done)
    }

    fn wants_selection(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, PartialEq)]
enum InspectStage {
    Mode,
    Select { remove: bool },
    Shape,
    Label,
    Rate,
}

/// -DIMINSPECT: inspection data (a shape, a label and an inspection rate)
/// around the selected dimensions' text, or Removed.
pub struct DimInspect {
    stage: InspectStage,
    ids: Vec<EntityId>,
    inspection: Inspection,
}

impl Default for DimInspect {
    fn default() -> Self {
        Self {
            stage: InspectStage::Mode,
            ids: Vec::new(),
            inspection: Inspection { rate: "100%".into(), ..Default::default() },
        }
    }
}

impl Command for DimInspect {
    fn prompt(&self) -> Prompt {
        match self.stage {
            InspectStage::Mode => {
                Prompt::new("Add inspection data or").with_keywords(&["Add", "Remove"]).with_default("Add")
            }
            InspectStage::Select { .. } => Prompt::new("Select dimensions"),
            InspectStage::Shape => {
                Prompt::new("Enter shape").with_keywords(&["Round", "Angular", "None"]).with_default("Round")
            }
            InspectStage::Label => Prompt::new("Enter label value or <None>"),
            InspectStage::Rate => Prompt::new("Enter inspection rate").with_default(&self.inspection.rate),
        }
    }

    fn input(&mut self, input: Input, ctx: &mut Ctx) -> Result<Step, String> {
        match (self.stage, input) {
            (InspectStage::Mode, Input::Keyword("Remove")) => self.stage = InspectStage::Select { remove: true },
            (InspectStage::Mode, Input::Keyword(_) | Input::Enter) => {
                self.stage = InspectStage::Select { remove: false }
            }
            (InspectStage::Select { remove }, Input::Selection(s)) => {
                if remove {
                    let n = s.ids.iter().filter(|id| change(ctx, **id, &|x, _| x.inspection = None)).count();
                    ctx.messages.push(format!("{n} dimension(s) without inspection data."));
                    return Ok(Step::Done);
                }
                self.ids = s.ids;
                self.stage = InspectStage::Shape;
            }
            (InspectStage::Shape, input @ (Input::Keyword(_) | Input::Enter)) => {
                self.inspection.shape = match input {
                    Input::Keyword("Angular") => InspectionShape::Angular,
                    Input::Keyword("None") => InspectionShape::None,
                    _ => InspectionShape::Round,
                };
                self.stage = InspectStage::Label;
            }
            (InspectStage::Label, Input::Text(t)) => {
                self.inspection.label = t.trim().to_string();
                self.stage = InspectStage::Rate;
            }
            (InspectStage::Label, Input::Enter) => self.stage = InspectStage::Rate,
            (InspectStage::Rate, input @ (Input::Text(_) | Input::Value(_) | Input::Enter)) => {
                match input {
                    Input::Text(t) => self.inspection.rate = t.trim().to_string(),
                    Input::Value(v) => self.inspection.rate = format!("{v}%"),
                    _ => {}
                }
                let i = self.inspection.clone();
                let n = self.ids.iter().filter(|id| change(ctx, **id, &|x, _| x.inspection = Some(i.clone()))).count();
                ctx.messages.push(format!("{n} dimension(s) with inspection data."));
                return Ok(Step::Done);
            }
            (_, Input::Enter) => return Ok(Step::Done),
            _ => return Err("Invalid input.".into()),
        }
        Ok(Step::Continue)
    }

    fn wants_selection(&self) -> bool {
        matches!(self.stage, InspectStage::Select { .. })
    }

    fn wants_text(&self) -> bool {
        matches!(self.stage, InspectStage::Label | InspectStage::Rate)
    }

    fn text_with_spaces(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::Engine;
    use oxidraft_geom::Point;
    use oxidraft_model::{
        Document, Geometry,
        annotation::{DimExtra, DimStyle, TextPlace},
    };

    fn run(e: &mut Engine, d: &mut Document, inputs: &[&str]) {
        e.dynamic_input = false;
        for t in inputs {
            e.submit(t, d, Point::ORIGIN, 0.5);
        }
    }

    fn click(e: &mut Engine, d: &mut Document, x: f64, y: f64) {
        let p = Point::new(x, y);
        e.click(p, p, false, d, 0.5);
    }

    fn extra(d: &Document) -> (DimExtra, Option<String>, Point) {
        d.entities()
            .find_map(|e| match &e.geometry {
                Geometry::Dimension { extra, text, line, .. } => Some(((**extra).clone(), text.clone(), *line)),
                _ => None,
            })
            .unwrap()
    }

    fn doc() -> Document {
        let mut d = Document::new();
        d.add(Geometry::Dimension {
            p1: Point::new(0.0, 0.0),
            p2: Point::new(40.0, 0.0),
            line: Point::new(20.0, 10.0),
            rotation: 0.0,
            aligned: false,
            text: None,
            scale: 1.0,
            extra: Box::default(),
        });
        d
    }

    #[test]
    fn dimedit_and_dimtedit() {
        let (mut e, mut d) = (Engine::new(), doc());
        run(&mut e, &mut d, &["dimedit", "n", "WIDTH", "all", ""]);
        assert_eq!(extra(&d).1.as_deref(), Some("WIDTH"));
        run(&mut e, &mut d, &["dimedit", "r", "30", "all", ""]);
        assert_eq!(extra(&d).0.text_angle, Some(30.0));
        run(&mut e, &mut d, &["dimedit", "o", "all", "", "60"]);
        assert_eq!(extra(&d).0.oblique, Some(60.0));
        run(&mut e, &mut d, &["dimedit", "h", "all", ""]);
        assert_eq!(extra(&d).0.text_angle, None);
        // DIMTEDIT: the text, and the line with it, to a new place.
        run(&mut e, &mut d, &["dimtedit"]);
        click(&mut e, &mut d, 20.0, 10.0);
        run(&mut e, &mut d, &["30,15"]);
        let (x, _, line) = extra(&d);
        assert_eq!((x.text_at, line), (Some(Point::new(30.0, 15.0)), Point::new(30.0, 15.0)));
        run(&mut e, &mut d, &["dimtedit"]);
        click(&mut e, &mut d, 25.0, 15.0);
        run(&mut e, &mut d, &["h"]);
        assert_eq!(extra(&d).0.text_at, None);
    }

    #[test]
    fn tolerance_jog_and_overrides() {
        let (mut e, mut d) = (Engine::new(), doc());
        run(&mut e, &mut d, &["tolerance", "{\\Fgdt;j}%%v{\\Fgdt;n}0.1{\\Fgdt;m}%%vA%%vB", "50,50"]);
        let frame = d.entities().find_map(|x| match &x.geometry {
            g @ Geometry::Tolerance { .. } => Some(g.clone()),
            _ => None,
        });
        let prims = frame.expect("a frame").primitives().unwrap();
        let boxes = prims.iter().filter(|p| matches!(p, Geometry::Polyline { closed: true, .. })).count();
        assert_eq!(boxes, 4, "symbol, tolerance and two datums");
        assert!(prims.iter().any(|p| matches!(p, Geometry::Text { content, .. } if content == "0.1")));
        // DIMJOGLINE, then Remove.
        run(&mut e, &mut d, &["dimjogline"]);
        click(&mut e, &mut d, 25.0, 10.0);
        run(&mut e, &mut d, &["10,10"]);
        assert_eq!(extra(&d).0.jog, Some(Point::new(10.0, 10.0)));
        run(&mut e, &mut d, &["dimjogline", "r"]);
        click(&mut e, &mut d, 25.0, 10.0);
        assert_eq!(extra(&d).0.jog, None);
        // DIMOVERRIDE: bigger text on this one; DIMUPDATE puts it back.
        run(&mut e, &mut d, &["dimoverride", "dimtxt", "5", "", "all", ""]);
        assert_eq!(extra(&d).0.style.map(|s| s.text_height), Some(5.0));
        run(&mut e, &mut d, &["dimupdate", "all", ""]);
        assert_eq!(extra(&d).0.style, None);
        // The text in the line and level, and no first extension line.
        let lines = |d: &Document| {
            let g = &d.entities().find(|x| matches!(x.geometry, Geometry::Dimension { .. })).unwrap().geometry;
            g.primitives().unwrap().iter().filter(|g| matches!(g, Geometry::Line { .. })).count()
        };
        let before = lines(&d);
        run(&mut e, &mut d, &["dimoverride", "dimtad", "0", "dimtih", "1", "dimse1", "1", "", "all", ""]);
        let own = extra(&d).0.style.unwrap();
        assert_eq!((own.place, own.level, own.no_ext), (TextPlace::Centered, true, [true, false]));
        assert_eq!(lines(&d), before, "an extension line less, and the dimension line in two");
        run(&mut e, &mut d, &["dimoverride", "dimtad", "3"]);
        assert!(e.history().iter().any(|l| l.contains("Invalid value for DIMTAD")));
    }

    #[test]
    fn a_details_dimensions_keep_their_length_factor() {
        let (mut e, mut d) = (Engine::new(), doc());
        let drawing = d.dim_style();
        let detail = DimStyle { linear_factor: 0.1, decimals: 0, ..drawing };
        let circle = d.add(Geometry::RadialDimension {
            center: Point::new(100.0, 0.0),
            point: Point::new(150.0, 0.0),
            text_at: Point::new(160.0, 0.0),
            diameter: false,
            text: None,
            scale: 1.0,
            own: Some(Box::new(detail.into())),
        });
        let linear = d.entities().find(|x| matches!(x.geometry, Geometry::Dimension { .. })).unwrap().id;
        d.begin("X");
        d.update(linear, |x| assert!(x.geometry.set_own_dim_style(Some(detail))));
        d.commit();
        let own = |d: &Document, id| d.entity(id).unwrap().geometry.own_dim_style();
        // Overriding one variable leaves the rest, on every kind.
        run(&mut e, &mut d, &["dimoverride", "dimtxt", "5", "", "all", ""]);
        let bigger = DimStyle { text_height: 5.0, ..detail };
        assert_eq!((own(&d, linear), own(&d, circle)), (Some(bigger), Some(bigger)));
        // A continued dimension is of the same detail.
        run(&mut e, &mut d, &["dimcontinue", "s"]);
        click(&mut e, &mut d, 25.0, 10.0);
        run(&mut e, &mut d, &["60,0", ""]);
        let last = d.entities().last().unwrap().id;
        assert_ne!(last, circle);
        assert_eq!(own(&d, last), Some(bigger));
        assert!(e.history().iter().any(|m| m == "Dimension text = 2"), "20 * 0.1");
        // Cleared of overrides it still says how long the thing is.
        run(&mut e, &mut d, &["dimoverride", "c", "all", ""]);
        assert_eq!(own(&d, linear), Some(DimStyle { linear_factor: 0.1, ..drawing }));
        // DIMUPDATE gives it the drawing's style, all of it.
        run(&mut e, &mut d, &["dimupdate", "all", ""]);
        assert_eq!((own(&d, linear), own(&d, circle)), (None, None));
    }

    #[test]
    fn dimensions_associate_as_they_are_made() {
        let (mut e, mut d) = (Engine::new(), Document::new());
        e.dynamic_input = false;
        let line = d.add(Geometry::Line { start: Point::new(0.0, 0.0), end: Point::new(30.0, 0.0) });
        run(&mut e, &mut d, &["dimlinear", "0,0", "30,0", "15,10"]);
        let dim = d.entities().find(|x| matches!(x.geometry, Geometry::Dimension { .. })).unwrap().id;
        assert!(d.dim_assoc(dim).is_some(), "associated as made");
        d.begin("STRETCH");
        d.update(line, |x| x.geometry = Geometry::Line { start: Point::new(0.0, 0.0), end: Point::new(45.0, 0.0) });
        d.commit();
        assert!(
            matches!(d.entity(dim).unwrap().geometry, Geometry::Dimension { p2, .. } if p2 == Point::new(45.0, 0.0))
        );
        run(&mut e, &mut d, &["dimdisassociate", "all", ""]);
        assert!(d.dim_assoc(dim).is_none());
        run(&mut e, &mut d, &["dimreassociate", "all", ""]);
        assert!(d.dim_assoc(dim).is_some());
    }

    #[test]
    fn diminspect_frames_the_text() {
        let (mut e, mut d) = (Engine::new(), doc());
        run(&mut e, &mut d, &["diminspect", "", "all", "", "a", "Key", "25%"]);
        let i = extra(&d).0.inspection.expect("inspection data");
        assert_eq!((i.shape, i.label.as_str(), i.rate.as_str()), (super::InspectionShape::Angular, "Key", "25%"));
        let g = d.entities().find(|x| matches!(x.geometry, Geometry::Dimension { .. })).unwrap().geometry.clone();
        let prims = g.primitives().unwrap();
        let texts: Vec<&str> = prims
            .iter()
            .filter_map(|p| match p {
                Geometry::Text { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["Key", "25%", "40.00"]);
        run(&mut e, &mut d, &["-diminspect", "r", "all", ""]);
        assert_eq!(extra(&d).0.inspection, None);
    }

    #[test]
    fn dimbreak_cuts_where_objects_cross() {
        let (mut e, mut d) = (Engine::new(), doc());
        // A line across the dimension line and the first extension line.
        d.add(Geometry::Line { start: Point::new(-12.0, 0.0), end: Point::new(36.0, 20.0) });
        run(&mut e, &mut d, &["dimbreak"]);
        click(&mut e, &mut d, 25.0, 10.0);
        run(&mut e, &mut d, &[""]);
        let breaks = extra(&d).0.breaks;
        assert_eq!(breaks.len(), 2, "{breaks:?}");
        // The dimension line now has a gap: two pieces where it crosses.
        let g = d.entities().find(|x| matches!(x.geometry, Geometry::Dimension { .. })).unwrap().geometry.clone();
        let lines = g.primitives().unwrap().into_iter().filter(|p| matches!(p, Geometry::Line { start, end } if (start.y - 10.0).abs() < 1e-9 && (end.y - 10.0).abs() < 1e-9)).count();
        assert_eq!(lines, 2);
        run(&mut e, &mut d, &["dimbreak"]);
        click(&mut e, &mut d, 25.0, 10.0);
        run(&mut e, &mut d, &["r"]);
        assert!(extra(&d).0.breaks.is_empty());
    }
}
