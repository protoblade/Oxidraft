//! MTEXT that changes its look inline (fonts, heights, colors, width
//! factor, obliquing, tracking, underline and the like), laid out piece by
//! piece in the drawing's coordinates, so the drawing area and plots put
//! every piece in the same place. Pieces in an SHX font are drawn as its
//! strokes, the rest as text.

use oxidraft_geom::Point;
use oxidraft_model::Geometry;
use oxidraft_model::annotation::{LINE_SPACING, RunFormat, break_lines, mtext_runs};

use crate::font;
use crate::shx::{self, ShxFont};

/// One piece of a line in one format.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub text: String,
    /// The start of its baseline, in the drawing.
    pub at: Point,
    /// Degrees, counterclockwise.
    pub rotation: f64,
    /// How high its capitals stand, in the drawing.
    pub height: f64,
    /// Its font: a TrueType face's name or an SHX file.
    pub font: String,
    /// The style's big font, for an SHX piece.
    pub big_font: String,
    /// An AutoCAD color index; `None` for the object's color.
    pub color: Option<u8>,
    pub width_factor: f64,
    pub oblique: f64,
    /// How long it runs along the baseline, in the drawing.
    pub width: f64,
    pub underline: bool,
    pub overline: bool,
    pub strike: bool,
}

impl Piece {
    pub fn shx(&self) -> Option<&'static ShxFont> {
        shx::shx_font(&self.font)
    }

    /// Its strokes, when its font is an SHX one.
    pub fn strokes(&self) -> Vec<Vec<Point>> {
        let Some(font) = self.shx() else { return Vec::new() };
        let big = shx::shx_font(&self.big_font);
        let slant = self.oblique.to_radians().tan();
        font.line_with(big, &self.text)
            .into_iter()
            .map(|s| s.into_iter().map(|p| self.place(p.x * self.width_factor + p.y * slant, p.y)).collect())
            .collect()
    }

    /// A point `x` along and `y` up from the start of its baseline, in
    /// multiples of its height.
    pub fn place(&self, x: f64, y: f64) -> Point {
        self.at + (Point::new(x, y) * self.height).rotated_about(Point::ORIGIN, self.rotation)
    }

    /// The lines it's underlined, overlined and struck through with.
    pub fn rules(&self) -> Vec<(Point, Point)> {
        let along = self.width / self.height;
        [(self.underline, -0.2), (self.overline, 1.15), (self.strike, 0.45)]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, y)| (self.place(0.0, y), self.place(along, y)))
            .collect()
    }
}

/// The font a run shows in: its bold or italic face, its family, or the
/// style's font; and whether that's an SHX font.
fn run_font(f: &RunFormat, style_font: &str) -> String {
    let found = |n: &String| shx::shx_font(n).is_some() || !font::typeface(n).is_default();
    f.font_name().filter(found).or_else(|| f.font.clone().filter(found)).unwrap_or_else(|| style_font.to_string())
}

/// How big a stacked fraction's parts are, as AutoCAD's TSTACKSIZE: 70%.
const STACK: f64 = 0.7;

/// The space tracking adds after each character: AutoCAD's 2 opens the
/// gaps between letters by about a quarter of their height.
fn gap(tracking: f64, height: f64) -> f64 {
    (tracking - 1.0) * 0.25 * height
}

/// How wide `text` is in `font`, in multiples of the height.
fn text_width(font_name: &str, big: Option<&ShxFont>, text: &str) -> f64 {
    match shx::shx_font(font_name) {
        Some(s) => s.width_with(big, text),
        None => font::typeface(font_name).width(text) / 0.7,
    }
}

/// Text `g` (formatted MTEXT) as pieces; `style_font` and `big_font` are
/// its style's.
pub fn formatted_pieces(g: &Geometry, style_font: &str, big_font: &str) -> Vec<Piece> {
    let Geometry::Text { position, height, rotation, width, attach, content, look } = g else { return Vec::new() };
    let wf = if look.width_factor > 0.0 { look.width_factor } else { 1.0 };
    let big = shx::shx_font(big_font);
    let runs = mtext_runs(content, *height);
    let fonts: Vec<String> = runs.iter().map(|r| run_font(&r.format, style_font)).collect();
    // Each character with its run, in the order plain_text has them.
    let chars: Vec<(char, usize)> =
        runs.iter().enumerate().flat_map(|(i, r)| r.text.chars().map(move |c| (c, i))).collect();
    let run_wf = |r: usize| runs[r].format.width_factor.unwrap_or(1.0) * wf;
    // A stacked fraction's parts' widths (at STACK of the height), and the
    // slash's for a diagonal one.
    let stack_widths = |r: usize| {
        let (top, bottom, _) = runs[r].stack.as_ref()?;
        let h = height * runs[r].format.height * run_wf(r);
        let w = |s: &str| text_width(&fonts[r], big, s) * h;
        Some((w(top) * STACK, w(bottom) * STACK, w("/")))
    };
    // A piece's width in the drawing, its characters spaced by its tracking.
    let piece_width = |text: &str, r: usize| {
        let f = &runs[r].format;
        if let (Some((wt, wb, ws)), Some((_, _, kind))) = (stack_widths(r), &runs[r].stack) {
            return if *kind == '#' { wt + ws + wb } else { wt.max(wb) };
        }
        let n = text.chars().count() as f64;
        text_width(&fonts[r], big, text) * height * f.height * run_wf(r) + n * gap(f.tracking, height * f.height)
    };
    // The pieces some characters make: one a run, a tab one of its own, to
    // go to the next stop.
    let pieces = |chars: &[(char, usize)]| {
        let mut out: Vec<(String, usize)> = Vec::new();
        for (c, run) in chars {
            match out.last_mut() {
                Some((text, r)) if r == run && *c != '\t' && text != "\t" => text.push(*c),
                _ => out.push((c.to_string(), *run)),
            }
        }
        out
    };
    // How long they are to a line's end: as AutoCAD draws their fonts.
    let rooms: Vec<f64> =
        fonts.iter().map(|f| if shx::shx_font(f).is_some() { shx::ROOM } else { font::ROOM }).collect();
    let fitted =
        |chars: &[(char, usize)]| -> f64 { pieces(chars).iter().map(|(t, r)| piece_width(t, *r) / rooms[*r]).sum() };
    // Each paragraph wrapped between its words in its own width: the
    // text's, less its indents (and its first line's). A line's pieces,
    // whether it starts a paragraph (for its indent), and how high its
    // largest characters are, times the text's height: a line all in smaller
    // ones is closer to the one above. (An empty line is as high as what
    // ends it.)
    let is_space = |(c, r): &(char, usize)| *c == ' ' && runs[*r].stack.is_none();
    let mut lines: Vec<Vec<(String, usize)>> = Vec::new();
    let mut starts: Vec<bool> = Vec::new();
    let mut tallest: Vec<f64> = Vec::new();
    let mut end = 0;
    for (p, paragraph) in chars.split(|c| c.0 == '\n').enumerate() {
        end += paragraph.len() + usize::from(p > 0);
        let mut add = |line: Vec<(String, usize)>, first: bool| {
            let ending = chars.get(end).or(chars.last()).map(|(_, r)| runs[*r].format.height);
            let height = line.iter().map(|(_, r)| runs[*r].format.height).reduce(f64::max).or(ending);
            lines.push(line);
            starts.push(first);
            tallest.push(height.filter(|h| *h > 0.0).unwrap_or(1.0));
        };
        if *width <= 0.0 {
            add(pieces(paragraph), true);
            continue;
        }
        // The words, as where each starts and ends.
        let mut words: Vec<(usize, usize)> = Vec::new();
        let mut from = 0;
        for word in paragraph.split(is_space) {
            words.push((from, from + word.len()));
            from += word.len() + 1;
        }
        let measured: Vec<(f64, f64)> = words
            .iter()
            .map(|(from, to)| {
                (from.checked_sub(1).map_or(0.0, |s| fitted(&paragraph[s..*from])), fitted(&paragraph[*from..*to]))
            })
            .collect();
        let f = paragraph.first().map(|(_, r)| &runs[*r].format);
        let ((first, left), right) = f.map_or(((0.0, 0.0), 0.0), |f| (f.indent, f.right_indent));
        let limit = |line: usize| (width - (left + right + if line == 0 { first } else { 0.0 }) * height).max(1e-6);
        for (i, line) in break_lines(&measured, limit).into_iter().enumerate() {
            add(pieces(&paragraph[words[line.start].0..words[line.end - 1].1]), i == 0);
        }
    }
    // A line's indent: its paragraph's left one, and the first line's too.
    // (In multiples of the height, as are tab stops.)
    let indent = |i: usize, line: &[(String, usize)]| {
        let (first, left) = line.first().map_or((0.0, 0.0), |(_, r)| runs[*r].format.indent);
        height * (left + if starts.get(i).copied().unwrap_or(false) { first } else { 0.0 })
    };
    // Where a line's pieces start (a tab going to the next stop: its own,
    // else every 4 heights; what follows it, up to the next tab, centered
    // on a `c` stop and ending at an `r` one), and how long it is.
    let layout_line = |i: usize, line: &[(String, usize)]| {
        let mut x = indent(i, line);
        let mut starts = Vec::with_capacity(line.len());
        for (j, (t, r)) in line.iter().enumerate() {
            starts.push(x);
            if t == "\t" {
                let every = 4.0 * height;
                let stop = runs[*r].format.tabs.iter().map(|(s, k)| (s * height, *k)).find(|(s, _)| *s > x + 1e-9);
                let (at, kind) = stop.unwrap_or((((x / every).floor() + 1.0) * every, 'l'));
                let segment = line[j + 1..].iter().take_while(|(t, _)| t != "\t");
                let follows: f64 = segment.clone().map(|(t, r)| piece_width(t, *r)).sum();
                // Up to its decimal point, for a `d` stop.
                let mut whole = 0.0;
                for (t, r) in segment {
                    match t.find('.') {
                        Some(i) => {
                            whole += piece_width(&t[..i], *r);
                            break;
                        }
                        None => whole += piece_width(t, *r),
                    }
                }
                x = match kind {
                    'c' => at - follows / 2.0,
                    'r' => at - follows,
                    'd' => at - whole,
                    _ => at,
                }
                .max(x);
            } else {
                x += piece_width(t, *r);
            }
        }
        // The spaces a line of several ends with stick out of it.
        let mut hang = 0.0;
        if *width > 0.0 || lines.len() > 1 {
            for (t, r) in line.iter().rev() {
                let spaces = &t[t.trim_end_matches(' ').len()..];
                if spaces.is_empty() || runs[*r].stack.is_some() {
                    break;
                }
                hang += piece_width(spaces, *r);
                if spaces.len() < t.len() {
                    break;
                }
            }
        }
        (starts, x - hang)
    };
    // A line's paragraph's right indent.
    let right = |line: &[(String, usize)]| line.first().map_or(0.0, |(_, r)| runs[*r].format.right_indent * height);
    let widest = lines.iter().enumerate().map(|(i, l)| layout_line(i, l).1 + right(l)).fold(0.0, f64::max);
    // Baselines below the top, the text's line spacing between them: a tall
    // line pushes those under it down. In columns, each column's lines
    // start at the top again: as many as its height holds (static
    // columns), or the lines shared out evenly.
    let step = LINE_SPACING * look.line_spacing;
    let columns = look.columns.as_ref().filter(|c| c.count > 1);
    let per_column = columns.map_or(lines.len(), |c| lines.len().div_ceil(c.count).max(1));
    let mut baselines = Vec::with_capacity(lines.len());
    let mut column_of = Vec::with_capacity(lines.len());
    let (mut y, mut column, mut in_column) = (0.0, 0usize, 0usize);
    // The space after the paragraph above, to add to the next one's
    // space before.
    let mut after = 0.0;
    for (i, line) in lines.iter().enumerate() {
        let f = line.first().map(|(_, r)| &runs[*r].format);
        let new_paragraph = starts.get(i).copied().unwrap_or(false);
        let gap = if new_paragraph { after + f.map_or(0.0, |f| f.spacing.0) } else { 0.0 };
        if new_paragraph || f.is_some() {
            after = f.map_or(0.0, |f| f.spacing.1);
        }
        let below = match f.and_then(|f| f.line_spacing) {
            Some(('e', exact)) => height * exact,
            Some((_, times)) => height * LINE_SPACING * times * tallest[i],
            None => height * step * tallest[i],
        };
        let next = if in_column == 0 { height * tallest[i] } else { y + below + height * gap };
        let full = match columns {
            Some(c) if !c.heights.is_empty() => {
                let limit = c.heights.get(column).copied().unwrap_or(f64::INFINITY);
                in_column > 0 && next > limit && column + 1 < c.count
            }
            Some(c) => in_column >= per_column && column + 1 < c.count,
            None => false,
        };
        if full {
            (column, in_column) = (column + 1, 0);
            y = height * tallest[i];
        } else {
            y = next;
        }
        in_column += 1;
        baselines.push(y);
        column_of.push(column);
    }
    let span = baselines.iter().copied().fold(0.0, f64::max);
    let column_step = columns.map_or(0.0, |c| c.width + c.gutter);
    let (fx, fy) = attach.fractions();
    // What the lines are aligned in: the text's own width when it has one,
    // or its column's, else its widest line; and all of it.
    let (across, whole) = match columns {
        Some(c) => (c.width, c.width * c.count as f64 + c.gutter * (c.count - 1) as f64),
        None if *width > 0.0 => (*width, *width),
        None => (widest, widest),
    };
    let mut out = Vec::new();
    for (i, (line, base)) in lines.iter().zip(&baselines).enumerate() {
        let (xs, length) = layout_line(i, line);
        let column_x = column_step * column_of[i] as f64;
        // Set left, centered or right in what its indents leave of that.
        let share = line.first().map_or(0.0, |(_, r)| runs[*r].format.aligned(*attach));
        let aligned = share * (across - right(line) - length);
        for ((text, r), at) in line.iter().zip(&xs) {
            if text == "\t" {
                continue;
            }
            let x = -fx * whole + aligned + at + column_x;
            let f = &runs[*r].format;
            let w = piece_width(text, *r);
            let start = *position + Point::new(x, fy * span - base).rotated_about(Point::ORIGIN, *rotation);
            // A stacked fraction: its parts small, over a bar, across a
            // slash, or (tolerances) one over the other.
            if let (Some((wt, wb, ws)), Some((top, bottom, kind))) = (stack_widths(*r), &runs[*r].stack) {
                let h = height * f.height;
                let part = |text: &str, dx: f64, dy: f64, scale: f64, width: f64, underline: bool| Piece {
                    text: text.to_string(),
                    at: start + Point::new(dx, dy).rotated_about(Point::ORIGIN, *rotation),
                    rotation: *rotation,
                    height: h * scale,
                    font: fonts[*r].clone(),
                    big_font: big_font.to_string(),
                    color: f.color,
                    width_factor: run_wf(*r),
                    oblique: f.oblique.unwrap_or(look.oblique),
                    width,
                    underline,
                    overline: false,
                    strike: false,
                };
                match kind {
                    '#' => out.extend([
                        part(top, 0.0, 0.45 * h, STACK, wt, false),
                        part("/", wt, 0.0, 1.0, ws, false),
                        part(bottom, wt + ws, -0.15 * h, STACK, wb, false),
                    ]),
                    '^' => out.extend([
                        part(top, 0.0, 0.55 * h, STACK, wt, false),
                        part(bottom, 0.0, -0.25 * h, STACK, wb, false),
                    ]),
                    // The bar at 0.4 of the height: an underline across.
                    _ => out.extend([
                        part(top, (w - wt) / 2.0, 0.55 * h, STACK, wt, false),
                        part(bottom, (w - wb) / 2.0, -0.25 * h, STACK, wb, false),
                        part("", 0.0, 0.6 * h, 1.0, w, true),
                    ]),
                }
                continue;
            }
            let piece = Piece {
                text: text.clone(),
                at: start,
                rotation: *rotation,
                height: height * f.height,
                font: fonts[*r].clone(),
                big_font: big_font.to_string(),
                color: f.color,
                width_factor: run_wf(*r),
                oblique: f.oblique.unwrap_or(look.oblique),
                width: w,
                underline: f.underline,
                overline: f.overline,
                strike: f.strike,
            };
            if (f.tracking - 1.0).abs() < 1e-9 {
                out.push(piece);
            } else {
                // Tracked: each character on its own, spaced out.
                let mut cx = 0.0;
                for c in text.chars() {
                    let one = c.to_string();
                    let cw = text_width(&piece.font, big, &one) * piece.height * piece.width_factor
                        + gap(f.tracking, piece.height);
                    let at = start + Point::new(cx, 0.0).rotated_about(Point::ORIGIN, *rotation);
                    let rules = c != ' ';
                    out.push(Piece {
                        text: one,
                        at,
                        width: cw,
                        underline: piece.underline && rules,
                        overline: piece.overline && rules,
                        strike: piece.strike && rules,
                        ..piece.clone()
                    });
                    cx += cw;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxidraft_model::Attach;

    fn text(content: &str) -> Geometry {
        Geometry::Text {
            look: Default::default(),
            position: Point::new(0.0, 0.0),
            height: 2.0,
            rotation: 0.0,
            width: 0.0,
            attach: Attach::BottomLeft,
            content: content.into(),
        }
    }

    #[test]
    fn pieces_follow_width_factor_obliquing_and_tracking() {
        let narrow = formatted_pieces(&text("AB{\\W0.5;CD}"), "", "");
        assert_eq!(narrow.len(), 2);
        let (full, half) = (formatted_pieces(&text("{\\H1x;CD}"), "", "")[0].width, narrow[1].width);
        assert!((half - full / 2.0).abs() < 1e-9, "{half} {full}");
        assert!(narrow[1].at.x > narrow[0].at.x && narrow[1].at.y == 0.0);
        let slanted = formatted_pieces(&text("{\\Q20;X}"), "", "");
        assert_eq!(slanted[0].oblique, 20.0);
        // Tracked: one piece a character, spread wider than untracked.
        let tracked = formatted_pieces(&text("{\\T2;ABC}"), "", "");
        assert_eq!(tracked.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
        let untracked = formatted_pieces(&text("{\\T1;ABC}\\L"), "", "");
        assert!(tracked[2].at.x > untracked[0].width * 0.6, "{tracked:?}");
    }

    #[test]
    fn stacked_fractions_and_indents() {
        let pieces = formatted_pieces(&text("A\\S1/2;B"), "", "");
        let texts: Vec<&str> = pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["A", "1", "2", "", "B"]);
        let (one, two, bar) = (&pieces[1], &pieces[2], &pieces[3]);
        assert!(one.at.y > 0.0 && two.at.y < 0.0, "one over the other");
        assert!((one.height - 1.4).abs() < 1e-9, "70% of 2");
        assert!(bar.underline && bar.rules()[0].0.y > two.at.y && bar.rules()[0].0.y < one.at.y);
        assert!(pieces[4].at.x > one.at.x, "B after it");
        let diagonal = formatted_pieces(&text("\\S3#4;"), "", "");
        assert_eq!(diagonal.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["3", "/", "4"]);
        // Indents, in heights (2): the first line 4 heights in.
        let indented = formatted_pieces(&text("\\pi2,l2;First\\PSecond"), "", "");
        assert!((indented[0].at.x - 8.0).abs() < 1e-9, "{indented:?}");
        let second = indented.iter().find(|p| p.text == "Second").unwrap();
        assert!((second.at.x - 8.0).abs() < 1e-9, "a new paragraph's first line, indented too");
    }

    #[test]
    fn right_indents_wrap_their_paragraphs_narrower() {
        let probe = formatted_pieces(&text("WALL WALL"), "", "")[0].width;
        let lines = |content: &str| {
            let mut g = text(content);
            if let Geometry::Text { width, .. } = &mut g {
                *width = probe + 0.5;
            }
            formatted_pieces(&g, "", "").len()
        };
        assert_eq!(lines("WALL WALL WALL WALL"), 2);
        // In heights (2): room for one word a line.
        let r = probe * 0.4 / 2.0;
        assert_eq!(lines(&format!("\\pxr{r};WALL WALL WALL WALL")), 4);
        // A first line's indent narrows that line alone.
        assert_eq!(lines(&format!("\\pxi{r};WALL WALL WALL WALL")), 3);
        // Right aligned: the right indent kept clear.
        let pieces = formatted_pieces(&text("\\pxr3,qr;WALL\\PWALL WALL"), "", "");
        assert!((pieces[0].at.x + pieces[0].width - (pieces[1].at.x + pieces[1].width)).abs() < 1e-9);
    }

    #[test]
    fn tab_stops_and_centered_paragraphs() {
        // A stop at 15 heights (30): the second column starts there; with
        // none, every 4 heights (8).
        let pieces = formatted_pieces(&text("\\pxt15,r20;A^IB\\PC^ID"), "", "");
        let at = |t: &str| pieces.iter().find(|p| p.text == t).unwrap().at.x;
        assert!((at("B") - 30.0).abs() < 1e-9, "{pieces:?}");
        assert!((at("D") - 30.0).abs() < 1e-9, "the stop holds for the paragraph after");
        // Right-aligned and centered stops: what follows ends at 10 heights
        // (20), or is centered on them.
        let right = formatted_pieces(&text("\\pxtr10;A^IBB"), "", "");
        let bb = right.iter().find(|p| p.text == "BB").unwrap();
        assert!((bb.at.x + bb.width - 20.0).abs() < 1e-9, "{right:?}");
        let centered = formatted_pieces(&text("\\pxtc10;A^IBB"), "", "");
        let bb = centered.iter().find(|p| p.text == "BB").unwrap();
        assert!((bb.at.x + bb.width / 2.0 - 20.0).abs() < 1e-9, "{centered:?}");
        let plain = formatted_pieces(&text("\\pqc;A^IB"), "", "");
        assert!((plain.iter().find(|p| p.text == "B").unwrap().at.x - 8.0).abs() < 1e-9);
        // Centered: a short line between the ends of a longer one.
        let centered = formatted_pieces(&text("\\pqc;WWWWWW\\Pi"), "", "");
        let (wide, short) = (&centered[0], &centered[1]);
        assert!(short.at.x > wide.at.x && short.at.x + short.width < wide.at.x + wide.width, "{centered:?}");
    }

    #[test]
    fn lines_are_aligned_as_the_text_is_attached() {
        // Where each piece starts and ends, on lines 20 wide.
        let ends = |content: &str, at: Attach| -> Vec<(f64, f64)> {
            let mut g = text(content);
            if let Geometry::Text { attach, width, .. } = &mut g {
                (*attach, *width) = (at, 20.0);
            }
            formatted_pieces(&g, "", "").iter().map(|p| (p.at.x, p.at.x + p.width)).collect()
        };
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let two = "{\\C1;WWW}\\Pi";
        let right = ends(two, Attach::TopRight);
        assert!(right.iter().all(|e| near(e.1, 0.0)) && right[0].0 < right[1].0, "{right:?}");
        let center = ends(two, Attach::MiddleCenter);
        assert!(center.iter().all(|e| near(e.0, -e.1)) && center[0].0 < center[1].0, "{center:?}");
        assert!(ends(two, Attach::BottomLeft).iter().all(|e| near(e.0, 0.0)));
        // A paragraph's own alignment wins, in the text's width.
        assert!(near(ends("\\pxqr;WWW", Attach::TopLeft)[0].1, 20.0));
        assert!(near(ends("\\pxql;WWW", Attach::TopRight)[0].0, -20.0));
        let middle = ends("\\pxqc;WWW", Attach::TopLeft)[0];
        assert!(near(middle.0 + middle.1, 20.0), "{middle:?}");
        // The spaces at a line's end don't push it in.
        let spaced = ends("{\\C1;WWW}\\Pi ", Attach::TopRight);
        assert!(near(spaced[1].0, right[1].0), "{spaced:?}");
    }

    #[test]
    fn smaller_lines_are_measured_and_spaced_by_their_own_height() {
        // As a company's logo has it: a small line under a large one.
        let mut g = text("WALL\\P\\H0.5x;WALL WALL ");
        let large = formatted_pieces(&text("{\\C1;WALL}"), "", "")[0].width;
        if let Geometry::Text { attach, width, .. } = &mut g {
            (*attach, *width) = (Attach::TopRight, large * 1.2);
        }
        let pieces = formatted_pieces(&g, "", "");
        assert_eq!(pieces.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["WALL", "WALL WALL "]);
        // The large line's baseline is a height (2) down; the small one's
        // as far below it as lines 1 high are spaced.
        assert!((pieces[0].at.y + 2.0).abs() < 1e-9);
        assert!((pieces[1].at.y + 2.0 + LINE_SPACING).abs() < 1e-9, "{pieces:?}");
        // Alone, small text is as high as it is.
        let mut small = text("\\H0.5x;WALL");
        if let Geometry::Text { attach, .. } = &mut small {
            *attach = Attach::TopLeft;
        }
        assert!((formatted_pieces(&small, "", "")[0].at.y + 1.0).abs() < 1e-9);
        // The spaces a wrapped paragraph starts with stay.
        let mut spaced = text("{\\C1;  WALL}");
        if let Geometry::Text { width, .. } = &mut spaced {
            *width = 100.0;
        }
        assert_eq!(formatted_pieces(&spaced, "", "")[0].text, "  WALL");
    }

    #[test]
    fn paragraph_spacing_and_decimal_tabs() {
        let y = |content: &str, t: &str| {
            let pieces = formatted_pieces(&text(content), "", "");
            pieces.iter().find(|p| p.text == t).unwrap().at.y
        };
        let plain = y("a\\Pb", "a") - y("a\\Pb", "b");
        // A height (2) after the first and two before the second: 6 more.
        let spaced = y("{\\pxa1;a}\\P{\\pxb2;b}", "a") - y("{\\pxa1;a}\\P{\\pxb2;b}", "b");
        assert!((spaced - plain - 6.0).abs() < 1e-9, "{spaced} {plain}");
        // Lines of a paragraph: no space between them.
        let mut wrapped = text("\\pxb3;WALL WALL");
        if let Geometry::Text { width, .. } = &mut wrapped {
            *width = 2.0;
        }
        let pieces = formatted_pieces(&wrapped, "", "");
        assert!((pieces[0].at.y - pieces[1].at.y - plain).abs() < 1e-9, "{pieces:?}");
        // Its own line spacing: twice, or exactly 3 heights (6).
        let double = y("\\pxsm2;a\\Pb", "a") - y("\\pxsm2;a\\Pb", "b");
        assert!((double - 2.0 * plain).abs() < 1e-9);
        let exact = y("\\pxse3;a\\Pb", "a") - y("\\pxse3;a\\Pb", "b");
        assert!((exact - 6.0).abs() < 1e-9);
        // A decimal stop at 10 heights (20): the point there.
        let pieces = formatted_pieces(&text("\\pxtd10;A^I12.5"), "", "");
        let n = pieces.iter().find(|p| p.text == "12.5").unwrap();
        let whole = formatted_pieces(&text("12"), "", "")[0].width;
        assert!((n.at.x + whole - 20.0).abs() < 1e-9, "{pieces:?}");
    }

    #[test]
    fn columns_and_line_spacing() {
        let mut g = text("one\\Ptwo\\Pthree\\Pfour");
        let Geometry::Text { look, width, .. } = &mut g else { unreachable!() };
        *width = 20.0;
        look.columns =
            Some(oxidraft_model::annotation::Columns { count: 2, width: 20.0, gutter: 5.0, heights: Vec::new() });
        let pieces = formatted_pieces(&g, "", "");
        let at = |t: &str| pieces.iter().find(|p| p.text == t).unwrap().at;
        assert_eq!(at("three").x, 25.0, "the second column, a width and a gutter over");
        assert!((at("three").y - at("one").y).abs() < 1e-9, "at the top again");
        // Twice the line spacing: the lines twice as far apart.
        let single = formatted_pieces(&text("\\pqc;a\\Pb"), "", "");
        let mut double = text("\\pqc;a\\Pb");
        if let Geometry::Text { look, .. } = &mut double {
            look.line_spacing = 2.0;
        }
        let double = formatted_pieces(&double, "", "");
        let gap = |p: &[Piece]| p[0].at.y - p[1].at.y;
        assert!((gap(&double) - 2.0 * gap(&single)).abs() < 1e-9);
    }
}
