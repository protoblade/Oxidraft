//! What AutoCAD 2018 and later add to the end of a text as an "Embedded
//! Object" (code 101): an MTEXT's place, size and columns, or the MTEXT a
//! multi-line attribute shows. Its codes mean something else there than in
//! the text itself, and the dxf crate, which doesn't know it, takes them for
//! the text's own.

use std::borrow::Cow;

use crate::acad_table::{Pair, code, value};

const EMBEDDED: &[u8] = b"Embedded Object";

/// The file with each embedded object put in codes the dxf crate knows.
pub(crate) fn unpacked(dxf: &[u8]) -> Cow<'_, [u8]> {
    if dxf.starts_with(b"AutoCAD Binary DXF") || !dxf.windows(EMBEDDED.len()).any(|w| w == EMBEDDED) {
        return Cow::Borrowed(dxf);
    }
    let lines: Vec<&[u8]> = dxf.split_inclusive(|b| *b == b'\n').collect();
    let pairs: Vec<Pair> = lines.chunks(2).collect();
    let mut out = Vec::with_capacity(dxf.len());
    let (mut kind, mut i): (&[u8], usize) = (b"", 0);
    while let Some(&pair) = pairs.get(i) {
        i += 1;
        if code(pair) == b"0" {
            kind = value(pair);
        }
        if code(pair) != b"101" || value(pair) != EMBEDDED {
            pair.iter().for_each(|l| out.extend_from_slice(l));
            continue;
        }
        // Up to the next object, or its text's XDATA.
        let end = |p: &Pair| code(p) == b"0" || (code(p).len() == 4 && code(p).starts_with(b"1"));
        let object = &pairs[i..i + pairs[i..].iter().position(end).unwrap_or(pairs.len() - i)];
        i += object.len();
        let codes = match kind {
            b"MTEXT" => columns(object),
            b"ATTRIB" | b"ATTDEF" => multiline(object),
            _ => Vec::new(),
        };
        let eol: &[u8] = if pair[0].ends_with(b"\r\n") { b"\r\n" } else { b"\n" };
        for (code, value) in codes {
            out.extend([format!("{code:>3}").as_bytes(), eol, &value, eol].concat());
        }
    }
    Cow::Owned(out)
}

type Codes = Vec<(u16, Vec<u8>)>;

fn number(object: &[Pair], c: &str) -> Option<f64> {
    let p = object.iter().find(|p| code(p) == c.as_bytes())?;
    std::str::from_utf8(value(p)).ok()?.parse().ok()
}

fn real(v: f64) -> Vec<u8> {
    format!("{v:?}").into_bytes()
}

fn whole(v: usize) -> Vec<u8> {
    v.to_string().into_bytes()
}

/// An MTEXT's columns, as the codes AutoCAD's reference gives them.
fn columns(object: &[Pair]) -> Codes {
    let get = |c| number(object, c).unwrap_or(0.0);
    let (kind, width, gutter) = (get("71"), get("44"), get("45"));
    if kind < 1.0 {
        return Vec::new();
    }
    // Columns as many as the text needs aren't counted: they are as many as
    // fit in its whole width.
    let count = match get("72") {
        n if n >= 1.0 => n as usize,
        _ if width + gutter > 0.0 => ((get("42") + gutter) / (width + gutter)).round() as usize,
        _ => 0,
    };
    let count = count.min(1000);
    // Each one's own height, or the one they all have.
    let own = object.iter().filter(|p| code(p) == b"46").map(|p| value(p).to_vec());
    let mut heights: Vec<Vec<u8>> = own.collect();
    if heights.is_empty() && get("41") > 0.0 {
        heights = vec![real(get("41")); count];
    }
    let mut codes = vec![
        (75, whole(kind as usize)),
        (76, whole(count)),
        (79, whole(get("73") as usize)),
        (48, real(width)),
        (49, real(gutter)),
        (50, real(count as f64)),
    ];
    codes.extend(heights.into_iter().map(|h| (50, h)));
    codes
}

/// The MTEXT a multi-line attribute shows, as its own text, placed and
/// attached as that is. (The attribute itself may have its first line, or
/// nothing.)
fn multiline(object: &[Pair]) -> Codes {
    let mut codes = Codes::new();
    let text = object.iter().filter(|p| matches!(code(p), b"1" | b"3"));
    // Its pieces may end with a space.
    let text: Vec<u8> = text.flat_map(|p| p[1..].concat()).filter(|b| !matches!(b, b'\r' | b'\n')).collect();
    if !text.is_empty() {
        codes.push((1, text));
    }
    let get = |c| number(object, c);
    let (Some(x), Some(y), Some(attached)) = (get("10"), get("20"), get("71")) else { return codes };
    let attached = (attached as usize).clamp(1, 9) - 1;
    codes.extend([(10, real(x)), (20, real(y)), (11, real(x)), (21, real(y))]);
    codes.extend([(72, whole(attached % 3)), (74, whole(3 - attached / 3))]);
    codes.extend(get("40").map(|h| (40, real(h))));
    let turned = match (get("11"), get("21")) {
        (Some(x), Some(y)) if x != 0.0 || y != 0.0 => Some(y.atan2(x).to_degrees()),
        _ => get("50"),
    };
    codes.extend(turned.map(|degrees| (50, real(degrees))));
    codes
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxidraft_geom::Point;
    use oxidraft_model::annotation::Columns;
    use oxidraft_model::{Attach, Geometry};

    /// The objects of a drawing with these in its ENTITIES section, one
    /// `code value` a line.
    fn read(entities: &str) -> Vec<Geometry> {
        let pairs = |s: &str| -> String {
            let pair = |l: &str| l.trim_start().split_once(' ').map(|(c, v)| format!("{c:>3}\r\n{v}\r\n"));
            s.lines().filter_map(pair).collect()
        };
        let head = "0 SECTION\n2 HEADER\n9 $ACADVER\n1 AC1032\n0 ENDSEC\n0 SECTION\n2 ENTITIES\n";
        let file = pairs(&format!("{head}{entities}\n0 ENDSEC\n0 EOF"));
        let doc = crate::read(&mut file.as_bytes()).unwrap().document;
        doc.entities().map(|e| e.geometry.clone()).collect()
    }

    /// An MTEXT as AutoCAD 2018 saves it, turned a quarter, with `columns`
    /// (codes 41 on) at the end of its embedded object, and an object after.
    fn mtext(columns: &str) -> Vec<Geometry> {
        let own = "0 MTEXT\n5 2A\n100 AcDbEntity\n8 0\n100 AcDbMText\n10 300.0\n20 400.0\n30 0.0\n40 3.0\n41 60.0\n\
            46 0.0\n71 3\n72 5\n1 Notes\n11 0.0\n21 1.0\n31 0.0\n73 1\n44 1.5\n";
        let embedded = "101 Embedded Object\n70 1\n10 0.0\n20 1.0\n30 0.0\n11 300.0\n21 400.0\n31 0.0\n40 60.0\n";
        let after =
            "1001 PE_URL\n1000 https://example.com\n0 POINT\n5 2B\n100 AcDbEntity\n8 0\n100 AcDbPoint\n10 7.0\n20 8.0";
        read(&format!("{own}{embedded}{columns}\n{after}"))
    }

    fn columns_of(codes: &str) -> Option<Columns> {
        let Geometry::Text { look, .. } = &mtext(codes)[0] else { panic!() };
        look.columns.clone()
    }

    #[test]
    fn a_text_keeps_its_own_place_and_size() {
        // One column, as AutoCAD gives any new MTEXT.
        let got = mtext("41 0.0\n42 50.0\n43 4.0\n71 2\n72 1\n44 60.0\n45 12.5\n73 0\n74 0\n46 0.0");
        assert_eq!(got.len(), 2);
        let Geometry::Text { position, height, rotation, width, attach, look, content } = &got[0] else { panic!() };
        assert_eq!((*position, *height, *width), (Point::new(300.0, 400.0), 3.0, 60.0));
        assert!((rotation - 90.0).abs() < 1e-9, "{rotation}");
        assert_eq!((*attach, content.as_str()), (Attach::TopRight, "Notes"));
        assert_eq!((look.line_spacing, look.columns.clone()), (1.5, None));
        assert_eq!(got[1], Geometry::Point { position: Point::new(7.0, 8.0) });
    }

    #[test]
    fn a_texts_columns_are_read() {
        let columns =
            |count, heights: &[f64]| Some(Columns { count, width: 60.0, gutter: 10.0, heights: heights.into() });
        // Each its own height.
        let own = "41 0.0\n42 130.0\n43 9.0\n71 2\n72 2\n44 60.0\n45 10.0\n73 0\n74 0\n46 30.0\n46 0.0";
        assert_eq!(columns_of(own), columns(2, &[30.0, 0.0]));
        // Static ones, all as high.
        let same = "41 25.0\n42 200.0\n43 9.0\n71 1\n72 3\n44 60.0\n45 10.0\n73 0\n74 0";
        assert_eq!(columns_of(same), columns(3, &[25.0; 3]));
        // As many as the text needs: AutoCAD leaves the count at none.
        let needed = "41 25.0\n42 130.0\n43 9.0\n71 2\n72 0\n44 60.0\n45 10.0\n73 1\n74 0";
        assert_eq!(columns_of(needed), columns(2, &[25.0; 2]));
        // A damaged file's don't keep it from opening.
        let damaged = "42 1e300\n71 2\n72 0\n44 0.0\n45 1e-9\n73 1";
        assert!(columns_of(damaged).is_some_and(|c| c.count == 1000));
    }

    /// As in ACadSharp's sample, saved by AutoCAD: the attribute itself
    /// empty, justified for the second time (72, 11) after its flags.
    #[test]
    fn a_multiline_attribute_shows_its_embedded_text() {
        let attribute = "0 ATTRIB\n5 2B\n100 AcDbEntity\n8 0\n100 AcDbText\n10 977.0\n20 27.0\n30 0.0\n40 1.7\n1 \n\
            50 0.0\n41 0.8\n72 1\n11 977.0\n21 28.7\n31 0.0\n100 AcDbAttribute\n280 0\n2 NOTE\n70 0\n74 3\n280 1\n\
            71 2\n72 0\n11 977.0\n21 28.7\n31 0.0\n101 Embedded Object\n10 978.0\n20 29.0\n30 0.0\n40 1.75\n\
            41 0.0\n46 0.0\n71 5\n72 5\n3 my multi \n1 line\\Ptext\n11 0.0\n21 1.0\n31 0.0\n73 1\n44 1.0\n";
        let insert = "0 INSERT\n5 2A\n100 AcDbEntity\n8 0\n100 AcDbBlockReference\n66 1\n2 B\n10 1.0\n20 2.0\n";
        let got = read(&format!("{insert}{attribute}0 SEQEND\n5 2C\n100 AcDbEntity\n8 0"));
        let Geometry::Insert { attributes, .. } = &got[0] else { panic!() };
        let a = &attributes[0];
        assert_eq!((a.tag.as_str(), a.value.as_str()), ("NOTE", "my multi line\\Ptext"));
        assert_eq!((a.position, a.attach, a.height), (Point::new(978.0, 29.0), Attach::MiddleCenter, 1.75));
        assert!((a.rotation - 90.0).abs() < 1e-9, "{}", a.rotation);
        assert_eq!(a.look.width_factor, 0.8);
    }

    #[test]
    fn other_files_stay_as_they_are() {
        for file in
            ["0\nLINE\n", "0\nMTEXT\n1\nEmbedded Object\n", "0\nACDSSCHEMA\n101\nACDSRECORD\n1\nEmbedded Object\n"]
        {
            assert_eq!(&*unpacked(file.as_bytes()), file.as_bytes());
        }
    }
}
