//! How a DXF file has its letters: from AutoCAD 2007 on in UTF-8, before in
//! the code page its header names, those that page hasn't as `\U+XXXX`.
//! Every reader here gets them as UTF-8.

use std::borrow::Cow;

use encoding_rs::{Encoding, WINDOWS_1252};

/// The file with its letters as UTF-8. Binary files stay as they are.
pub(crate) fn as_utf8(dxf: &[u8]) -> Cow<'_, [u8]> {
    if dxf.starts_with(b"AutoCAD ") {
        return Cow::Borrowed(dxf);
    }
    let marked = dxf.strip_prefix(b"\xEF\xBB\xBF");
    let dxf = marked.unwrap_or(dxf);
    let version = header_value(dxf, b"$ACADVER").unwrap_or_default();
    let page = header_value(dxf, b"$DWGCODEPAGE");
    let text = match page {
        _ if marked.is_some() || version >= &b"AC1021"[..] => String::from_utf8_lossy(dxf),
        Some(page) => code_page(page).decode_without_bom_handling(dxf).0,
        // Other programs' files that don't say are often in UTF-8.
        None => match std::str::from_utf8(dxf) {
            Ok(text) => Cow::Borrowed(text),
            Err(_) => WINDOWS_1252.decode_without_bom_handling(dxf).0,
        },
    };
    let text = if text.contains("\\U+") { Cow::Owned(unescaped(&text)) } else { text };
    match text {
        Cow::Borrowed(text) => Cow::Borrowed(text.as_bytes()),
        Cow::Owned(text) => Cow::Owned(text.into_bytes()),
    }
}

/// UTF-8 text as a file of its version has it: before AutoCAD 2007, its
/// letters past ASCII as `\U+XXXX`, which every reader knows whatever the
/// code page.
pub(crate) fn escaped(dxf: Vec<u8>) -> Vec<u8> {
    if dxf.is_ascii() || header_value(&dxf, b"$ACADVER").is_some_and(|v| v >= &b"AC1021"[..]) {
        return dxf;
    }
    let text = String::from_utf8_lossy(&dxf);
    let mut out = String::with_capacity(text.len() + 1024);
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            c.encode_utf16(&mut [0; 2]).iter().for_each(|u| out.push_str(&format!("\\U+{u:04X}")));
        }
    }
    out.into_bytes()
}

/// A header variable's value.
fn header_value<'a>(dxf: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    // Its first lines: `$ACADVER` leads, the code page comes soon after.
    let mut lines = dxf.split(|b| *b == b'\n').map(|l| l.trim_ascii()).take(4000);
    lines.by_ref().find(|l| *l == name)?;
    lines.nth(1)
}

/// The encoding of AutoCAD's name for a code page (`ANSI_1251`); Western
/// European for one unknown.
fn code_page(name: &[u8]) -> &'static Encoding {
    let name = String::from_utf8_lossy(name).to_ascii_lowercase();
    let label = match name.strip_prefix("ansi_").unwrap_or(&name) {
        "932" => "shift_jis".into(),
        "936" => "gbk".into(),
        "949" => "euc-kr".into(),
        "950" => "big5".into(),
        "dos866" => "ibm866".into(),
        page if page.len() < name.len() => format!("windows-{page}"),
        other => other.to_string(),
    };
    Encoding::for_label(label.as_bytes()).unwrap_or(WINDOWS_1252)
}

/// `\U+00D8` as the letter it stands for. AutoCAD shows such codes as
/// letters in later versions' files too, which can have them in a text.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("\\U+") {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // Two for a letter past the first 65536.
        let first = unit(rest);
        let pair = first.and_then(|a| Some([a, unit(&rest[7..])?]));
        let letter = |units: &[u16]| char::decode_utf16(units.iter().copied()).next().and_then(Result::ok);
        let one = first.and_then(|a| letter(&[a])).map(|c| (c, 7));
        match one.or_else(|| pair.and_then(|p| letter(&p)).map(|c| (c, 14))) {
            // Control characters as DXF has them, on their line.
            Some((c @ '\0'..='\x1F', length)) => {
                out.extend(['^', char::from(c as u8 + 0x40)]);
                rest = &rest[length..];
            }
            Some(('^', length)) => {
                out.push_str("^ ");
                rest = &rest[length..];
            }
            Some((c, length)) => {
                out.push(c);
                rest = &rest[length..];
            }
            None => {
                out.push_str("\\U+");
                rest = &rest[3..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The code of the `\U+XXXX` the text starts with.
fn unit(text: &str) -> Option<u16> {
    let digits = text.strip_prefix("\\U+")?.get(..4)?;
    digits.bytes().all(|b| b.is_ascii_hexdigit()).then(|| u16::from_str_radix(digits, 16).ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(version: &str, page: Option<&str>, text: &[u8]) -> Vec<u8> {
        let page = page.map_or(String::new(), |p| format!("9\r\n$DWGCODEPAGE\r\n3\r\n{p}\r\n"));
        let mut out = format!("0\r\nSECTION\r\n2\r\nHEADER\r\n9\r\n$ACADVER\r\n1\r\n{version}\r\n{page}").into_bytes();
        out.extend_from_slice(b"0\r\nENDSEC\r\n1\r\n");
        out.extend_from_slice(text);
        out
    }

    fn letters(version: &str, page: Option<&str>, text: &[u8]) -> String {
        let file = file(version, page, text);
        let got = String::from_utf8(as_utf8(&file).into_owned()).unwrap();
        got.rsplit("\r\n1\r\n").next().unwrap().to_string()
    }

    #[test]
    fn letters_are_read_as_the_file_has_them() {
        let ansi = |name| Some(name);
        // "Къща" in the Cyrillic page, "Größe Ø" in the Western one.
        assert_eq!(letters("AC1015", ansi("ANSI_1251"), &[0xCA, 0xFA, 0xF9, 0xE0]), "Къща");
        assert_eq!(letters("AC1018", ansi("ANSI_1252"), b"Gr\xF6\xDFe \xD8"), "Größe Ø");
        assert_eq!(letters("AC1015", ansi("ansi_932"), &[0x93, 0xFA, 0x96, 0x7B]), "日本");
        assert_eq!(letters("AC1015", ansi("nonsense"), b"\xD8"), "Ø");
        // None named: UTF-8 when it is.
        assert_eq!(letters("AC1009", None, "Къща".as_bytes()), "Къща");
        assert_eq!(letters("AC1009", None, b"\xD8 40"), "Ø 40");
        // UTF-8 from 2007 on, or when marked so, whatever the header says.
        assert_eq!(letters("AC1032", ansi("ANSI_1251"), "Къща Ø".as_bytes()), "Къща Ø");
        let plain = file("AC1015", ansi("ANSI_1251"), "Къща".as_bytes());
        assert_eq!(&*as_utf8(&[b"\xEF\xBB\xBF", &plain[..]].concat()), plain);
    }

    #[test]
    fn escaped_letters_are_read() {
        for version in ["AC1015", "AC1032"] {
            let read = |s: &str| letters(version, Some("ANSI_1252"), s.as_bytes());
            assert_eq!(read(r"\U+00D840 94\U+00b0 \U+0416"), "Ø40 94° Ж");
            assert_eq!(read(r"\U+D83D\U+DE00!"), "😀!");
            // On their line, as DXF writes control characters and carets.
            assert_eq!(read(r"a\U+000Ab\U+005Ec"), "a^Jb^ c");
            // Other backslashes are the text's own.
            for own in [r"Valve\PA", r"\U+12", r"\U+", r"\U+00G0", r"\U+D83D", r"C:\dir\U"] {
                assert_eq!(read(own), own);
            }
        }
    }

    #[test]
    fn letters_are_written_for_the_files_version() {
        let old = file("AC1015", Some("ANSI_1252"), "Größe Ж 😀".as_bytes());
        let written = escaped(old.clone());
        assert!(written.ends_with(br"Gr\U+00F6\U+00DFe \U+0416 \U+D83D\U+DE00"));
        assert_eq!(&*as_utf8(&written), old);
        let new = file("AC1024", Some("ANSI_1252"), "Größe".as_bytes());
        assert_eq!(escaped(new.clone()), new);
    }

    #[test]
    fn plain_files_stay_as_they_are() {
        let plain = file("AC1015", None, b"Valve");
        assert!(matches!(as_utf8(&plain), Cow::Borrowed(b) if b == plain));
        let binary = b"AutoCAD Binary DXF\r\n\x1A\0\xD8\\U+00D8";
        assert_eq!(&*as_utf8(binary), binary);
    }
}
