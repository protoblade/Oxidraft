//! Dimension styles: the DIMSTYLE table's records and the header's
//! variables, read from the file's text (the dxf crate takes DIMZIN for
//! one of four values, which is seldom what's there). Oxidraft draws in
//! one style, the header's, so a dimension of another has that one as its
//! own; they're saved as overrides of STANDARD, the header's style.

use std::collections::HashMap;

use oxidraft_model::annotation::{DEFAULT_DIM_STYLE, DimStyle, DropZeros};

/// What AutoCAD leaves out of a record: its own defaults, in inches.
const LEFT_OUT: DimStyle = DimStyle {
    text_height: 0.18,
    arrow_size: 0.18,
    ext_offset: 0.0625,
    ext_beyond: 0.18,
    gap: 0.09,
    decimals: 4,
    ..DEFAULT_DIM_STYLE
};

/// A style, with the scale of what's drawn in it (DIMSCALE).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Style {
    pub style: DimStyle,
    pub scale: f64,
    /// Its leaders' arrowhead (DIMLDRBLK), as its block record's handle.
    pub leader_arrow: Option<u64>,
}

/// The variables used, by their codes in a DIMSTYLE record and in an
/// override, with their names in the header.
const VARIABLES: [(i16, &str); 12] = [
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
];
const DIMSCALE: i16 = 40;
const DIMADEC: i16 = 179;
pub(crate) const DIMLDRBLK: i16 = 341;

impl Style {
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
pub(crate) fn values(s: &DimStyle) -> [(i16, f64); 12] {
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
    ]
}

/// Whether a variable is a whole number.
pub(crate) fn is_int(code: i16) -> bool {
    matches!(code, 78 | 79 | DIMADEC | 271 | 278)
}

/// A file's styles.
#[derive(Default)]
pub(crate) struct Styles {
    /// What the header sets.
    header: Vec<(i16, f64)>,
    /// The table's records, by name in capitals.
    named: HashMap<String, Style>,
}

impl Styles {
    pub fn read(dxf: &[u8]) -> Styles {
        let mut out = Styles::default();
        if dxf.starts_with(b"AutoCAD Binary DXF") {
            return out;
        }
        let text = String::from_utf8_lossy(dxf);
        let mut lines = text.lines();
        let (mut section, mut variable, mut in_record) = ("", "", false);
        let (mut name, mut record): (Option<&str>, Vec<(i16, f64)>) = (None, Vec::new());
        let (mut current, mut leader_arrow) = ("", None);
        while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
            let (Ok(code), value) = (code.trim().parse::<i16>(), value.trim()) else { continue };
            if code == 0 {
                if let Some(name) = name.take() {
                    let mut s = Style { style: LEFT_OUT, scale: 1.0, leader_arrow };
                    // The dxf crate's filler, which Oxidraft up to 0.11.5
                    // saved: AutoCAD has no more than 8 decimals.
                    let filler = record.iter().any(|(code, v)| *code == DIMADEC && *v > 8.0);
                    // Of the current one the header says more than nothing.
                    let known = s.set_all(&record) || !(current.is_empty() || name.eq_ignore_ascii_case(current));
                    if known && !filler {
                        out.named.insert(name.to_uppercase(), s);
                    }
                }
                record.clear();
                leader_arrow = None;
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
                    DIMLDRBLK => leader_arrow = u64::from_str_radix(value, 16).ok().filter(|h| *h != 0),
                    _ => record.extend(value.parse().ok().map(|v| (code, v))),
                }
            } else if section == "HEADER" {
                if code == 9 {
                    variable = value;
                } else if variable == "$DIMSTYLE" {
                    current = value;
                } else if let Some((code, _)) = VARIABLES.iter().find(|(_, n)| *n == variable) {
                    out.header.extend(value.parse().ok().map(|v| (*code, v)));
                }
            }
        }
        out
    }

    /// The drawing's style: the header's.
    pub fn drawing(&self, base: DimStyle) -> DimStyle {
        let mut s = Style { style: base, scale: 1.0, leader_arrow: None };
        s.set_all(&self.header);
        s.style
    }

    pub fn named(&self, name: &str) -> Option<Style> {
        self.named.get(&name.to_uppercase()).copied()
    }
}

/// Puts the drawing's style in the header and the STANDARD record.
pub(crate) fn write(dxf: &[u8], style: &DimStyle) -> Vec<u8> {
    let values = values(style);
    let text = String::from_utf8_lossy(dxf);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len() + 256);
    let (mut variable, mut record, mut standard) = (String::new(), false, false);
    for pair in lines.chunks(2) {
        let (code, value) = (pair[0].trim(), pair.get(1).map_or("", |v| v.trim()));
        match code {
            "0" => (record, standard, variable) = (value == "DIMSTYLE", false, String::new()),
            "2" if record => standard = value.eq_ignore_ascii_case("STANDARD"),
            "9" => variable = value.to_string(),
            _ => {}
        }
        let set = match code {
            "0" | "2" | "9" => None,
            _ if standard => values.iter().find(|(c, _)| code.parse() == Ok(*c)),
            _ => VARIABLES
                .iter()
                .find(|(_, name)| *name == variable)
                .and_then(|(code, _)| values.iter().find(|(c, _)| c == code)),
        };
        match set {
            Some((c, v)) => {
                let v = if is_int(*c) { format!("{:>6}", *v as i64) } else { crate::hatch_dxf::num(*v) };
                out.push_str(pair[0]);
                out.push_str(&v);
                out.push_str(crate::eol(pair[0]));
            }
            None => pair.iter().for_each(|l| out.push_str(l)),
        }
    }
    out.into_bytes()
}
