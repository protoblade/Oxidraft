//! Backslashes in the texts of files older than AutoCAD 2007, where
//! `\U+XXXX` stands for a character.

use std::borrow::Cow;

/// The dxf crate takes any backslash in such a file for the start of a
/// `\U+XXXX`, seven characters long: it loses what follows one nearer the
/// end (the `\PA` of `Valve\PA`) and misses escapes right after another
/// code. With the others written as escapes too, it reads all of them.
pub(crate) fn keep_backslashes(dxf: &[u8]) -> Cow<'_, [u8]> {
    if dxf.starts_with(b"AutoCAD Binary DXF") || !dxf.contains(&b'\\') {
        return Cow::Borrowed(dxf);
    }
    // Later files are UTF-8, and it leaves their backslashes alone.
    let mut lines = dxf.split(|b| *b == b'\n').map(|l| l.trim_ascii());
    if lines.by_ref().take(4000).any(|l| l == b"$ACADVER") && lines.nth(1).is_some_and(|v| v >= &b"AC1021"[..]) {
        return Cow::Borrowed(dxf);
    }
    let mut out = Vec::with_capacity(dxf.len() + dxf.len() / 16);
    for (i, b) in dxf.iter().enumerate() {
        let escape = || {
            let next = dxf.get(i + 1..i + 7).unwrap_or_default();
            next.starts_with(b"U+") && next[2..].iter().all(u8::is_ascii_hexdigit)
        };
        if *b == b'\\' && !escape() {
            out.extend_from_slice(b"\\U+005C");
        } else {
            out.push(*b);
        }
    }
    Cow::Owned(out)
}
