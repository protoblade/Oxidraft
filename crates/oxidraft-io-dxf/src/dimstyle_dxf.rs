//! Dimension styles: the DIMSTYLE table's records and the header's
//! variables, read from the file's text (the dxf crate takes DIMZIN for
//! one of four values, which is seldom what's there). Oxidraft draws in
//! one style, the header's, so a dimension of another has that one as its
//! own; they're saved as overrides of STANDARD, the header's style.

use std::collections::HashMap;

use oxidraft_model::DimArrow;
use oxidraft_model::annotation::{DEFAULT_DIM_STYLE, DimStyle, DropZeros, TextPlace, affix};

/// What AutoCAD leaves out of a record: its own defaults, in inches.
const LEFT_OUT: DimStyle = DimStyle {
    text_height: 0.18,
    arrow_size: 0.18,
    ext_offset: 0.0625,
    ext_beyond: 0.18,
    gap: 0.09,
    decimals: 4,
    place: TextPlace::Centered,
    level: true,
    ..DEFAULT_DIM_STYLE
};

/// A style, with the scale of what's drawn in it (DIMSCALE).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Style {
    pub style: DimStyle,
    pub scale: f64,
    /// Its leaders' arrowhead (DIMLDRBLK), as its block record's handle.
    pub leader_arrow: Option<u64>,
    /// DIMBLK, DIMBLK1 and DIMBLK2; the last two count if DIMSAH is on.
    arrows: [DimArrow; 3],
    separate: bool,
    /// DIMTSZ: strokes across the ends in place of arrowheads, unless 0.
    tick: f64,
}

/// The variables used, by their codes in a DIMSTYLE record and in an
/// override, with their names in the header.
const VARIABLES: [(i16, &str); 20] = [
    (41, "$DIMASZ"),
    (42, "$DIMEXO"),
    (44, "$DIMEXE"),
    (45, "$DIMRND"),
    (78, "$DIMZIN"),
    (79, "$DIMAZIN"),
    (140, "$DIMTXT"),
    (144, "$DIMLFAC"),
    (147, "$DIMGAP"),
    (179, "$DIMADEC"),
    (271, "$DIMDEC"),
    (278, "$DIMDSEP"),
    (73, "$DIMTIH"),
    (75, "$DIMSE1"),
    (76, "$DIMSE2"),
    (77, "$DIMTAD"),
    (142, "$DIMTSZ"),
    (173, "$DIMSAH"),
    (281, "$DIMSD1"),
    (282, "$DIMSD2"),
];
/// Those that aren't numbers: a text, and arrowheads' blocks.
const NAMES: [(i16, &str); 4] =
    [(DIMPOST, "$DIMPOST"), (DIMBLK, "$DIMBLK"), (DIMBLK + 1, "$DIMBLK1"), (DIMBLK + 2, "$DIMBLK2")];
const DIMSCALE: i16 = 40;
const DIMADEC: i16 = 179;
const DIMFRAC: i16 = 276;
pub(crate) const DIMPOST: i16 = 3;
pub(crate) const DIMLDRBLK: i16 = 341;
/// Then DIMBLK1 and DIMBLK2.
pub(crate) const DIMBLK: i16 = 342;

/// What Oxidraft up to 0.11.7 didn't know, and saved as the dxf crate has it.
fn is_new(code: i16) -> bool {
    matches!(code, DIMPOST | 73 | 75..=77 | 142 | 173 | 281 | 282) || (DIMBLK..DIMBLK + 3).contains(&code)
}

impl Style {
    pub fn new(style: DimStyle) -> Self {
        let [a, b] = style.arrows;
        Self { style, scale: 1.0, leader_arrow: None, arrows: [a, a, b], separate: a != b, tick: 0.0 }
    }

    /// The style, once everything's set.
    pub fn settled(&self) -> DimStyle {
        let [both, one, two] = self.arrows;
        let mut s = self.style;
        if self.tick > 0.0 {
            (s.arrows, s.arrow_size) = ([DimArrow::Oblique; 2], self.tick * 2.0);
        } else {
            s.arrows = if self.separate { [one, two] } else { [both; 2] };
        }
        s
    }

    /// Sets DIMBLK, DIMBLK1 or DIMBLK2 by its code. `false` for another.
    pub fn set_arrow(&mut self, code: i16, arrow: DimArrow) -> bool {
        let Some(own) = usize::try_from(code - DIMBLK).ok().and_then(|i| self.arrows.get_mut(i)) else { return false };
        *own = arrow;
        true
    }

    pub fn set_post(&mut self, post: &str) {
        self.style.post = affix(post);
    }

    /// Sets a variable by its code. `false` if it isn't one used.
    pub fn set(&mut self, code: i16, v: f64) -> bool {
        let s = &mut self.style;
        let places = |v: f64| v.clamp(0.0, 8.0) as usize;
        let int = v as i64;
        match code {
            _ if !v.is_finite() => return false,
            DIMSCALE if v > 0.0 => self.scale = v,
            41 => s.arrow_size = v.max(0.0),
            42 => s.ext_offset = v.max(0.0),
            44 => s.ext_beyond = v.max(0.0),
            45 => s.rounding = v.max(0.0),
            // Below 4 it's about feet and inches.
            78 => s.zeros = DropZeros { leading: int & 4 != 0, trailing: int & 8 != 0 },
            79 => s.angle_zeros = DropZeros { leading: int & 1 != 0, trailing: int & 2 != 0 },
            140 if v > 0.0 => s.text_height = v,
            144 if v != 0.0 => s.linear_factor = v,
            147 => s.gap = v.abs(),
            // -1: as many as lengths have.
            DIMADEC => s.angle_decimals = if v < 0.0 { s.decimals } else { places(v) },
            271 => s.decimals = places(v),
            278 => s.separator = u32::try_from(int).ok().and_then(char::from_u32).filter(|c| *c > ' ').unwrap_or('.'),
            73 => s.level = int != 0,
            75 | 76 => s.no_ext[usize::from(code == 76)] = int != 0,
            // 2 and 3 put it outside, which is above most of the time.
            77 => {
                s.place = match int {
                    0 => TextPlace::Centered,
                    4 => TextPlace::Below,
                    _ => TextPlace::Above,
                }
            }
            142 => self.tick = v.max(0.0),
            173 => self.separate = int != 0,
            281 | 282 => s.no_line[usize::from(code == 282)] = int != 0,
            _ => return false,
        }
        true
    }

    /// Sets several, DIMADEC last: it may go by DIMDEC.
    pub fn set_all(&mut self, values: &[(i16, f64)]) -> bool {
        let (last, first): (Vec<_>, Vec<_>) = values.iter().partition(|(code, _)| *code == DIMADEC);
        first.into_iter().chain(last).fold(false, |any, (code, v)| self.set(code, v) | any)
    }
}

/// A style's variables by their codes. Whole numbers are 16-bit ones in
/// the file, the rest reals.
pub(crate) fn values(s: &DimStyle) -> [(i16, f64); 20] {
    let on = |on: bool| if on { 1.0 } else { 0.0 };
    let place = match s.place {
        TextPlace::Centered => 0.0,
        TextPlace::Above => 1.0,
        TextPlace::Below => 4.0,
    };
    let flags = |z: DropZeros, leading: u8, trailing: u8| {
        f64::from(if z.leading { leading } else { 0 } + if z.trailing { trailing } else { 0 })
    };
    [
        (41, s.arrow_size),
        (42, s.ext_offset),
        (44, s.ext_beyond),
        (45, s.rounding),
        (78, flags(s.zeros, 4, 8)),
        (79, flags(s.angle_zeros, 1, 2)),
        (140, s.text_height),
        (144, s.linear_factor),
        (147, s.gap),
        (DIMADEC, s.angle_decimals as f64),
        (271, s.decimals as f64),
        (278, f64::from(u32::from(s.separator).min(0x7fff))),
        (73, on(s.level)),
        (75, on(s.no_ext[0])),
        (76, on(s.no_ext[1])),
        (77, place),
        (142, 0.0),
        (173, on(s.arrows[0] != s.arrows[1])),
        (281, on(s.no_line[0])),
        (282, on(s.no_line[1])),
    ]
}

/// DIMBLK, DIMBLK1 and DIMBLK2.
pub(crate) fn arrows(s: &DimStyle) -> [(i16, DimArrow); 3] {
    let [a, b] = s.arrows;
    [(DIMBLK, a), (DIMBLK + 1, a), (DIMBLK + 2, b)]
}

/// Stands for an arrowhead's block record until the file has its handle:
/// [`write`] puts that there. 0 is the closed filled one, which has none.
pub(crate) fn stand_in(arrow: DimArrow) -> u64 {
    match DimArrow::ALL.iter().position(|a| *a == arrow) {
        Some(i) if arrow != DimArrow::ClosedFilled => u64::MAX - i as u64,
        _ => 0,
    }
}

/// Whether a variable is an arrowhead's block, by its record's handle.
pub fn is_block(code: i16) -> bool {
    (DIMLDRBLK..DIMBLK + 3).contains(&code)
}

/// Whether a variable is a whole number.
pub(crate) fn is_int(code: i16) -> bool {
    matches!(code, 73 | 75..=79 | 173 | DIMADEC | 271 | 278 | 281 | 282)
}

/// A file's styles.
#[derive(Default)]
pub(crate) struct Styles {
    /// What the header sets.
    header: Vec<(i16, f64)>,
    header_names: Vec<(i16, String)>,
    /// What the current style's record has, for what the header leaves out
    /// (DIMAZIN does, of a DWG's).
    current: Vec<(i16, f64)>,
    /// The table's records, by name in capitals.
    named: HashMap<String, Style>,
    /// Saved by Oxidraft up to 0.11.7, which knew less, and made every
    /// MTEXT black.
    pub old: bool,
}

impl Styles {
    /// `blocks` are the block records' names, by handle.
    pub fn read(dxf: &[u8], blocks: &HashMap<u64, String>) -> Styles {
        let mut out = Styles::default();
        if dxf.starts_with(b"AutoCAD Binary DXF") {
            return out;
        }
        let text = String::from_utf8_lossy(dxf);
        let mut lines = text.lines();
        let (mut section, mut variable, mut in_record) = ("", "", false);
        let (mut name, mut record): (Option<&str>, Vec<(i16, f64)>) = (None, Vec::new());
        let (mut current, mut leader_arrow, mut post) = ("", None, "");
        let mut arrows: Vec<(i16, DimArrow)> = Vec::new();
        while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
            let (Ok(code), value) = (code.trim().parse::<i16>(), value.trim()) else { continue };
            if code == 0 {
                if let Some(name) = name.take() {
                    // The dxf crate's filler, too: AutoCAD's is up to 2.
                    let of_old = record.iter().any(|(code, v)| *code == DIMFRAC && *v > 2.0);
                    out.old |= of_old;
                    let mut s = Style { leader_arrow, ..Style::new(LEFT_OUT) };
                    if of_old {
                        record.retain(|(code, _)| !is_new(*code));
                        (s.style.place, s.style.level) = (DEFAULT_DIM_STYLE.place, DEFAULT_DIM_STYLE.level);
                    } else {
                        s.set_post(post);
                        for (code, arrow) in &arrows {
                            s.set_arrow(*code, *arrow);
                        }
                    }
                    // The dxf crate's filler, which Oxidraft up to 0.11.5
                    // saved: AutoCAD has no more than 8 decimals.
                    let filler = record.iter().any(|(code, v)| *code == DIMADEC && *v > 8.0);
                    // Of the current one the header says more than nothing.
                    let is_current = name.eq_ignore_ascii_case(current);
                    let known = s.set_all(&record) || !(current.is_empty() || is_current);
                    if is_current && !filler {
                        out.current.clone_from(&record);
                    }
                    if known && !filler {
                        out.named.insert(name.to_uppercase(), s);
                    }
                }
                record.clear();
                arrows.clear();
                (leader_arrow, post) = (None, "");
                in_record = section == "TABLES" && value == "DIMSTYLE";
                // Nothing past the tables.
                if value == "ENDSEC" && section == "TABLES" {
                    break;
                }
                section = if value == "SECTION" { "?" } else { section };
            } else if section == "?" {
                section = value;
            } else if in_record {
                match code {
                    2 => name = Some(value),
                    DIMPOST => post = value,
                    DIMLDRBLK => leader_arrow = u64::from_str_radix(value, 16).ok().filter(|h| *h != 0),
                    // By name before AutoCAD 2000.
                    5..=7 => arrows.push((DIMBLK + code - 5, DimArrow::from_block_name(value))),
                    _ if (DIMBLK..DIMBLK + 3).contains(&code) => {
                        let block = u64::from_str_radix(value, 16).ok().and_then(|h| blocks.get(&h));
                        arrows.push((code, block.map(|b| DimArrow::from_block_name(b)).unwrap_or_default()));
                    }
                    _ => record.extend(value.parse().ok().map(|v| (code, v))),
                }
            } else if section == "HEADER" {
                if code == 9 {
                    variable = value;
                } else if variable == "$DIMSTYLE" {
                    current = value;
                } else if let Some((code, _)) = VARIABLES.iter().find(|(_, n)| *n == variable) {
                    out.header.extend(value.parse().ok().map(|v| (*code, v)));
                } else if let Some((code, _)) = NAMES.iter().find(|(_, n)| *n == variable) {
                    out.header_names.push((*code, value.to_string()));
                }
            }
        }
        if out.old {
            out.header.retain(|(code, _)| !is_new(*code));
            out.header_names.clear();
        }
        out
    }

    /// The drawing's style: the header's.
    pub fn drawing(&self, base: DimStyle) -> DimStyle {
        let mut s = Style::new(base);
        s.set_all(&self.current);
        s.set_all(&self.header);
        for (code, value) in &self.header_names {
            if *code == DIMPOST {
                s.set_post(value);
            } else {
                s.set_arrow(*code, DimArrow::from_block_name(value));
            }
        }
        s.settled()
    }

    pub fn named(&self, name: &str) -> Option<Style> {
        self.named.get(&name.to_uppercase()).copied()
    }
}

/// Puts the drawing's style in the header and the STANDARD record, and the
/// arrowheads' handles where they're needed (see [`stand_in`]).
pub(crate) fn write(dxf: &[u8], style: &DimStyle) -> Vec<u8> {
    let text = String::from_utf8_lossy(dxf);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let handles = block_records(&lines);
    let handle = |a: DimArrow| handles.get(&a.block_name().to_uppercase()).map_or("0", |h| *h);
    // What each code is in the record, and in the header.
    let mut set: Vec<(i16, String, String)> = Vec::new();
    for (code, v) in values(style) {
        let v = if is_int(code) { format!("{:>6}", v as i64) } else { crate::hatch_dxf::num(v) };
        set.push((code, v.clone(), v));
    }
    let post = style.post.unwrap_or_default();
    set.push((DIMPOST, post.into(), post.into()));
    set.extend(arrows(style).map(|(code, a)| (code, handle(a).to_string(), a.block_name().to_string())));
    let stand_ins = DimArrow::ALL.map(|a| (format!("{:X}", stand_in(a)), handle(a)));

    let mut out = String::with_capacity(text.len() + 512);
    let (mut variable, mut record, mut standard) = ("", false, false);
    // The codes the record hasn't had.
    let mut left: Vec<usize> = Vec::new();
    for pair in lines.chunks(2) {
        let (code, value) = (pair[0].trim(), pair.get(1).map_or("", |v| v.trim()));
        let end = crate::eol(pair[0]);
        match code {
            "0" => {
                for i in left.drain(..) {
                    out.push_str(&format!("{:>3}{end}{}{end}", set[i].0, set[i].1));
                }
                (record, standard, variable) = (value == "DIMSTYLE", false, "");
            }
            "2" if record => {
                standard = value.eq_ignore_ascii_case("STANDARD");
                left = if standard { (0..set.len()).collect() } else { Vec::new() };
            }
            "9" => variable = value,
            _ => {}
        }
        let number = code.parse::<i16>();
        let new = match code {
            "0" | "2" | "9" => None,
            "1005" => stand_ins.iter().find(|(s, _)| s == value && s != "0").map(|(_, h)| (*h).to_string()),
            _ if record && number == Ok(DIMFRAC) => Some("     0".into()),
            _ if standard => set.iter().position(|(c, ..)| number == Ok(*c)).map(|i| {
                left.retain(|l| *l != i);
                set[i].1.clone()
            }),
            _ => {
                let named = VARIABLES.iter().chain(&NAMES).find(|(_, name)| *name == variable);
                named.and_then(|(code, _)| set.iter().find(|(c, ..)| c == code)).map(|(.., v)| v.clone())
            }
        };
        match new {
            Some(v) => {
                out.push_str(pair[0]);
                out.push_str(&v);
                out.push_str(end);
            }
            None => pair.iter().for_each(|l| out.push_str(l)),
        }
    }
    out.into_bytes()
}

/// The block records' handles, by name in capitals.
fn block_records<'a>(lines: &[&'a str]) -> HashMap<String, &'a str> {
    let mut out = HashMap::new();
    let (mut record, mut handle) = (false, "0");
    for pair in lines.chunks(2) {
        let (code, value) = (pair[0].trim(), pair.get(1).map_or("", |v| v.trim()));
        match code {
            "0" if value == "BLOCK" => break,
            "0" => record = value == "BLOCK_RECORD",
            "5" if record => handle = value,
            "2" if record => {
                out.insert(value.to_uppercase(), handle);
            }
            _ => {}
        }
    }
    out
}
