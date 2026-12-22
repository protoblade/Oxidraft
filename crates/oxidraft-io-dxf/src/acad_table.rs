//! AutoCAD's tables (ACAD_TABLE). Beside its cells, each names the block
//! it's drawn as (`*T12`), so it comes in as a reference to that: the table
//! as AutoCAD drew it. The dxf crate passes over the type without a word.

use std::borrow::Cow;
use std::collections::HashSet;

pub(crate) type Pair<'a> = &'a [&'a [u8]];

pub(crate) fn code<'a>(pair: Pair<'a>) -> &'a [u8] {
    pair[0].trim_ascii()
}

pub(crate) fn value<'a>(pair: Pair<'a>) -> &'a [u8] {
    pair.get(1).map_or(&b""[..], |v| v.trim_ascii())
}

/// The file with its tables made INSERTs of their blocks. One without a
/// block in the file stays as it is.
pub(crate) fn as_references(dxf: &[u8]) -> Cow<'_, [u8]> {
    const TABLE: &[u8] = b"ACAD_TABLE";
    if dxf.starts_with(b"AutoCAD Binary DXF") || !dxf.windows(TABLE.len()).any(|w| w == TABLE) {
        return Cow::Borrowed(dxf);
    }
    let lines: Vec<&[u8]> = dxf.split_inclusive(|b| *b == b'\n').collect();
    let pairs: Vec<Pair> = lines.chunks(2).collect();
    let starts: Vec<usize> =
        (0..pairs.len()).filter(|&i| code(pairs[i]) == b"0").chain(std::iter::once(pairs.len())).collect();
    let records = || starts.windows(2).map(|w| &pairs[w[0]..w[1]]);
    let blocks: HashSet<Vec<u8>> = records()
        .filter(|r| value(r[0]) == b"BLOCK")
        .filter_map(|r| r.iter().find(|p| code(p) == b"2"))
        .map(|p| value(p).to_ascii_uppercase())
        .collect();
    let mut out = Vec::with_capacity(dxf.len());
    // Anything before the first record (a comment) stays.
    pairs[..starts[0]].iter().for_each(|p| out.extend(p.concat()));
    for record in records() {
        let reference = (value(record[0]) == TABLE).then(|| reference(record, &blocks)).flatten();
        match reference {
            Some(r) => out.extend(r),
            None => record.iter().for_each(|p| p.iter().for_each(|l| out.extend_from_slice(l))),
        }
    }
    Cow::Owned(out)
}

/// A table's record as its block's INSERT: what it has as an object and a
/// block reference, turned the way its rows run, with its XDATA.
fn reference(record: &[Pair], blocks: &HashSet<Vec<u8>>) -> Option<Vec<u8>> {
    let cells = record.iter().position(|p| code(p) == b"100" && value(p) == b"AcDbTable")?;
    let name = record[..cells].iter().find(|p| code(p) == b"2")?;
    if !blocks.contains(&value(name).to_ascii_uppercase()) {
        return None;
    }
    let along = |c: &[u8]| {
        let p = record[cells..].iter().find(|p| code(p) == c)?;
        std::str::from_utf8(value(p)).ok()?.parse::<f64>().ok()
    };
    let turned = match (along(b"11"), along(b"21")) {
        (Some(x), Some(y)) if x != 0.0 || y != 0.0 => Some(y.atan2(x).to_degrees()),
        _ => None,
    };
    let eol: &[u8] = if record[0][0].ends_with(b"\r\n") { b"\r\n" } else { b"\n" };
    let mut out = [record[0][0], b"INSERT", eol].concat();
    for p in &record[1..cells] {
        // Not the picture of it kept for programs that can't draw tables.
        let picture = matches!(code(p), b"92" | b"160" | b"310");
        if !picture && !(code(p) == b"50" && turned.is_some()) {
            out.extend(p.concat());
        }
    }
    if let Some(degrees) = turned {
        out.extend([b" 50", eol, format!("{degrees:?}").as_bytes(), eol].concat());
    }
    let extended = |p: &&Pair| code(p).len() == 4 && code(p).starts_with(b"1");
    record[cells..].iter().skip_while(|p| !extended(p)).for_each(|p| out.extend(p.concat()));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dxf(pairs: &[(&str, &str)]) -> String {
        pairs.iter().map(|(c, v)| format!("{c:>3}\r\n{v}\r\n")).collect()
    }

    const TABLE: [(&str, &str); 16] = [
        ("0", "ACAD_TABLE"),
        ("5", "2A"),
        ("100", "AcDbEntity"),
        ("8", "NOTES"),
        ("160", "4"),
        ("310", "00000000"),
        ("100", "AcDbBlockReference"),
        ("2", "*T1"),
        ("10", "5.0"),
        ("20", "6.0"),
        ("100", "AcDbTable"),
        ("11", "0.0"),
        ("21", "1.0"),
        ("41", "9.0"),
        ("1001", "PE_URL"),
        ("1000", "https://example.com"),
    ];

    #[test]
    fn a_table_is_its_blocks_reference() {
        let block = dxf(&[("0", "BLOCK"), ("2", "*T1"), ("0", "ENDBLK")]);
        let end = dxf(&[("0", "LINE"), ("8", "0")]);
        let file = format!("{block}{}{end}", dxf(&TABLE));
        let insert = dxf(&[
            ("0", "INSERT"),
            ("5", "2A"),
            ("100", "AcDbEntity"),
            ("8", "NOTES"),
            ("100", "AcDbBlockReference"),
            ("2", "*T1"),
            ("10", "5.0"),
            ("20", "6.0"),
            ("50", "90.0"),
            ("1001", "PE_URL"),
            ("1000", "https://example.com"),
        ]);
        let got = as_references(file.as_bytes());
        assert_eq!(String::from_utf8_lossy(&got), format!("{block}{insert}{end}"));
        // Without its block there's nothing to show: left for the count of
        // what's left out.
        let alone = dxf(&TABLE);
        assert_eq!(&*as_references(alone.as_bytes()), alone.as_bytes());
    }
}
