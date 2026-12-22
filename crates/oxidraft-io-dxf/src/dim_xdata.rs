//! What Oxidraft adds to a dimension, in its XDATA: its own style as
//! overrides, as AutoCAD keeps DIMOVERRIDE's (ACAD DSTYLE), and to a linear
//! one a jog as AutoCAD
//! keeps DIMJOGLINE's (ACAD_DSTYLE_DIMJAG_POSITION: 387, 3, 389 and the
//! jog's point, as Autodesk's developer guide gives it), and its breaks,
//! jog and inspection data (OXIDRAFT_DIM). AutoCAD's inspection data
//! (ACAD_DSTYLE_DIMINSPECT) is read too, and wins over Oxidraft's.

use std::collections::HashMap;

use dxf::{XData, XDataItem};
use oxidraft_geom::Point;
use oxidraft_model::annotation::{DimExtra, Inspection, InspectionShape, leader_style};
use oxidraft_model::{DimArrow, Geometry};

use crate::dimstyle_dxf;

pub(crate) const APP: &str = "OXIDRAFT_DIM";

/// AutoCAD's application for a linear dimension's jog.
pub(crate) const JAG_APP: &str = "ACAD_DSTYLE_DIMJAG_POSITION";

/// AutoCAD's application for DIMINSPECT's data: (1070 code, value) pairs,
/// as its other dimension overrides — 393 shown (1) or taken off (0), 394
/// its shape and parts (1 round, 2 angular, 4 none; 16 with the label, 32
/// with the rate), 395 the label, 396 the rate.
pub(crate) const INSPECT_APP: &str = "ACAD_DSTYLE_DIMINSPECT";

/// The scale's code in an override.
const DIMSCALE: i16 = 40;
/// The arrowheads' size's.
const DIMASZ: i16 = 41;

fn point(p: Point) -> XDataItem {
    XDataItem::WorldSpacePosition(dxf::Point::new(p.x, p.y, 0.0))
}

/// `g`'s own style, scale and extras as XDATA, if it's a dimension that
/// has any, or its arrowhead's size if it's a leader.
pub(crate) fn xdata(g: &Geometry) -> Vec<XData> {
    let mut out = Vec::new();
    let mut vars = Vec::new();
    if let Geometry::Leader { scale, .. } = g {
        vars.extend([XDataItem::Integer(DIMASZ), XDataItem::Real(leader_style().arrow_size * scale)]);
    }
    if let Some(scale) = g.dim_scale().filter(|s| (s - 1.0).abs() > 1e-12) {
        vars.extend([XDataItem::Integer(DIMSCALE), XDataItem::Real(scale)]);
    }
    for (code, v) in g.own_dim_style().iter().flat_map(dimstyle_dxf::values) {
        let value = if dimstyle_dxf::is_int(code) { XDataItem::Integer(v as i16) } else { XDataItem::Real(v) };
        vars.extend([XDataItem::Integer(code), value]);
    }
    if let Some(own) = g.own_dim_style() {
        let post = own.post.unwrap_or_default().to_string();
        vars.extend([XDataItem::Integer(dimstyle_dxf::DIMPOST), XDataItem::Str(post)]);
        for (code, arrow) in dimstyle_dxf::arrows(&own) {
            let block = dxf::Handle(dimstyle_dxf::stand_in(arrow));
            vars.extend([XDataItem::Integer(code), XDataItem::Handle(block)]);
        }
    }
    if !vars.is_empty() {
        let items = vec![XDataItem::Str("DSTYLE".into()), XDataItem::ControlGroup(vars)];
        out.push(XData { application_name: "ACAD".into(), items });
    }
    let Geometry::Dimension { extra, .. } = g else { return out };
    if let Some(j) = extra.jog {
        let items = vec![
            XDataItem::Integer(387),
            XDataItem::Integer(3),
            XDataItem::Integer(389),
            XDataItem::ThreeReals(j.x, j.y, 0.0),
        ];
        out.push(XData { application_name: JAG_APP.into(), items });
    }
    let mut items = Vec::new();
    for (a, b) in &extra.breaks {
        items.extend([XDataItem::Str("BREAK".into()), point(*a), point(*b)]);
    }
    if let Some(j) = extra.jog {
        items.extend([XDataItem::Str("JOG".into()), point(j)]);
    }
    if let Some(i) = &extra.inspection {
        let shape = match i.shape {
            InspectionShape::Round => 0,
            InspectionShape::Angular => 1,
            InspectionShape::None => 2,
        };
        items.extend([
            XDataItem::Str("INSPECT".into()),
            XDataItem::Integer(shape),
            XDataItem::Str(i.label.clone()),
            XDataItem::Str(i.rate.clone()),
        ]);
    }
    if !items.is_empty() {
        out.push(XData { application_name: APP.into(), items });
    }
    out
}

/// The variables a dimension or leader overrides, by their codes. A null
/// handle, which is the closed filled arrowhead's, may be left out (acadrust
/// does): it's one again.
fn overridden(x_data: &[XData]) -> impl Iterator<Item = (i16, &XDataItem)> {
    const NULL: &XDataItem = &XDataItem::Handle(dxf::Handle(0));
    let groups = x_data.iter().filter(|x| x.application_name == "ACAD").flat_map(|x| &x.items);
    let vars = groups.filter_map(|i| match i {
        XDataItem::ControlGroup(v) => Some(v),
        _ => None,
    });
    vars.flat_map(|v| {
        let mut items = v.iter().peekable();
        std::iter::from_fn(move || {
            loop {
                let XDataItem::Integer(code) = items.next()? else { continue };
                let left_out = dimstyle_dxf::is_block(*code) && !matches!(items.peek(), Some(XDataItem::Handle(_)));
                return Some((*code, if left_out { NULL } else { items.next()? }));
            }
        })
    })
}

/// Puts the null handles acadrust leaves out of a DXF's overrides back:
/// a variable's code has to have its value after it.
pub fn with_null_arrowheads(dxf: Vec<u8>) -> Vec<u8> {
    let lines: Vec<&[u8]> = dxf.split_inclusive(|b| *b == b'\n').collect();
    let mut out = Vec::new();
    // Up to where it's copied, and whether a variable's code or value is
    // next, once inside the overrides.
    let (mut copied, mut at, mut inside, mut is_value) = (0, 0, false, false);
    for (i, pair) in lines.as_chunks::<2>().0.iter().enumerate() {
        let (code, value) = (pair[0].trim_ascii(), pair[1].trim_ascii());
        match code {
            b"1000" if value == b"DSTYLE" => (inside, is_value) = (true, false),
            b"1002" if value == b"}" => inside = false,
            b"1002" => {}
            _ if !code.starts_with(b"10") || code.len() != 4 => inside = false,
            b"1070" if inside && !is_value => {
                let code = std::str::from_utf8(value).ok().and_then(|v| v.parse().ok());
                let next = lines.get(i * 2 + 2).map(|l| l.trim_ascii());
                is_value = true;
                if code.is_some_and(dimstyle_dxf::is_block) && next != Some(b"1005") {
                    let to = at + pair[0].len() + pair[1].len();
                    out.extend_from_slice(&dxf[copied..to]);
                    let end: &[u8] = if pair[0].ends_with(b"\r\n") { b"\r\n" } else { b"\n" };
                    out.extend_from_slice(&[b"1005", end, b"0", end].concat());
                    (copied, is_value) = (to, false);
                }
            }
            _ => is_value = false,
        }
        at += pair[0].len() + pair[1].len();
    }
    if out.is_empty() {
        return dxf;
    }
    out.extend_from_slice(&dxf[copied..]);
    out
}

/// Puts what a dimension overrides into the style it names; `blocks` are
/// the block records' names, by handle.
pub(crate) fn override_style(style: &mut dimstyle_dxf::Style, x_data: &[XData], blocks: &HashMap<u64, String>) {
    style.set_all(&overrides(x_data));
    for (code, value) in overridden(x_data) {
        match value {
            XDataItem::Str(post) if code == dimstyle_dxf::DIMPOST => style.set_post(post),
            XDataItem::Handle(h) => {
                let arrow = blocks.get(&h.0).map(|b| DimArrow::from_block_name(b)).unwrap_or_default();
                style.set_arrow(code, arrow);
            }
            _ => {}
        }
    }
}

/// Those that are numbers.
pub(crate) fn overrides(x_data: &[XData]) -> Vec<(i16, f64)> {
    overridden(x_data)
        .filter_map(|(code, value)| match value {
            XDataItem::Real(v) | XDataItem::Distance(v) | XDataItem::ScaleFactor(v) => Some((code, *v)),
            XDataItem::Integer(v) => Some((code, f64::from(*v))),
            _ => None,
        })
        .collect()
}

/// The arrowhead a leader overrides its style's with, as its block
/// record's handle.
pub(crate) fn leader_arrow(x_data: &[XData]) -> Option<u64> {
    overridden(x_data).find_map(|(code, value)| match value {
        XDataItem::Handle(h) if code == dimstyle_dxf::DIMLDRBLK => Some(h.0),
        _ => None,
    })
}

/// A linear dimension's extras from its XDATA.
pub(crate) fn read(x_data: &[XData], extra: &mut DimExtra) {
    let mut acad_inspection = None;
    for x in x_data {
        match x.application_name.as_str() {
            // AutoCAD's jog: its point.
            JAG_APP => {
                if let Some(p) = x.items.iter().find_map(|i| match i {
                    XDataItem::ThreeReals(x, y, _) => Some(Point::new(*x, *y)),
                    XDataItem::WorldSpacePosition(p) => Some(Point::new(p.x, p.y)),
                    _ => None,
                }) {
                    extra.jog = Some(p);
                }
            }
            APP => {
                let pos = |i: Option<&XDataItem>| match i {
                    Some(XDataItem::WorldSpacePosition(p)) => Some(Point::new(p.x, p.y)),
                    _ => None,
                };
                let text = |i: Option<&XDataItem>| match i {
                    Some(XDataItem::Str(s)) => s.clone(),
                    _ => String::new(),
                };
                let mut items = x.items.iter();
                while let Some(item) = items.next() {
                    let XDataItem::Str(tag) = item else { continue };
                    match tag.as_str() {
                        "BREAK" => {
                            if let (Some(a), Some(b)) = (pos(items.next()), pos(items.next())) {
                                extra.breaks.push((a, b));
                            }
                        }
                        "JOG" => extra.jog = pos(items.next()),
                        "INSPECT" => {
                            let shape = match items.next() {
                                Some(XDataItem::Integer(1)) => InspectionShape::Angular,
                                Some(XDataItem::Integer(2)) => InspectionShape::None,
                                _ => InspectionShape::Round,
                            };
                            let (label, rate) = (text(items.next()), text(items.next()));
                            extra.inspection = Some(Inspection { shape, label, rate });
                        }
                        _ => {}
                    }
                }
            }
            INSPECT_APP => acad_inspection = Some(inspection(&x.items)),
            _ => {}
        }
    }
    if let Some(i) = acad_inspection {
        extra.inspection = i;
    }
}

/// The inspection data AutoCAD's record shows, if it's shown.
fn inspection(items: &[XDataItem]) -> Option<Inspection> {
    let value = |code: i16| {
        items.chunks(2).find_map(|pair| match pair {
            [XDataItem::Integer(c), v] if *c == code => Some(v),
            _ => None,
        })
    };
    let int = |code| match value(code) {
        Some(XDataItem::Integer(n)) => Some(*n),
        _ => None,
    };
    let text = |code| match value(code) {
        Some(XDataItem::Str(s)) => s.clone(),
        _ => String::new(),
    };
    if int(393) != Some(1) {
        return None;
    }
    let flags = int(394).unwrap_or(1);
    let shape = if flags & 2 != 0 {
        InspectionShape::Angular
    } else if flags & 4 != 0 {
        InspectionShape::None
    } else {
        InspectionShape::Round
    };
    let label = if flags & 16 != 0 { text(395) } else { String::new() };
    let rate = if flags & 32 != 0 { text(396) } else { String::new() };
    Some(Inspection { shape, label, rate })
}
