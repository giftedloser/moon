//! File bytes to text and back, exactly.
//!
//! A file saved by Moon has the same encoding, byte-order mark and line
//! endings it was opened with. Bytes that aren't valid UTF-8 or UTF-16 are
//! read as Windows-1252, which maps every byte to a character and back, so
//! even an odd legacy file survives an edit untouched outside the edit.

/// How the file's bytes encode its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// UTF-16 found without a byte-order mark, written back without one.
    Utf16LeNoBom,
    Utf16BeNoBom,
    Windows1252,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 BOM",
            Encoding::Utf16Le | Encoding::Utf16LeNoBom => "UTF-16 LE",
            Encoding::Utf16Be | Encoding::Utf16BeNoBom => "UTF-16 BE",
            Encoding::Windows1252 => "Windows-1252",
        }
    }
}

/// The file's line ending. Text inside the engine always uses `\n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
}

impl LineEnding {
    pub fn label(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::Crlf => "CRLF",
        }
    }

    pub fn native() -> Self {
        if cfg!(windows) {
            LineEnding::Crlf
        } else {
            LineEnding::Lf
        }
    }
}

/// A decoded file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    /// The text with `\n` line endings.
    pub text: String,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    /// Whether the file mixed `\n` and `\r\n`. Saving writes one kind.
    pub mixed: bool,
}

/// Decode a file's bytes.
pub fn decode(bytes: &[u8]) -> Decoded {
    let (raw, encoding) = decode_text(bytes);
    let crlf = raw.matches("\r\n").count();
    let lf = raw.matches('\n').count() - crlf;
    let line_ending = if crlf > lf {
        LineEnding::Crlf
    } else if lf == 0 && crlf == 0 {
        LineEnding::native()
    } else {
        LineEnding::Lf
    };
    let text = if crlf > 0 {
        raw.replace("\r\n", "\n")
    } else {
        raw
    };
    Decoded {
        text,
        encoding,
        line_ending,
        mixed: crlf > 0 && lf > 0,
    }
}

/// Encode text (with `\n` line endings) for writing.
pub fn encode(text: &str, encoding: Encoding, line_ending: LineEnding) -> Vec<u8> {
    let text: std::borrow::Cow<'_, str> = match line_ending {
        LineEnding::Lf => text.into(),
        LineEnding::Crlf => text.replace('\n', "\r\n").into(),
    };
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => {
            let mut v = vec![0xEF, 0xBB, 0xBF];
            v.extend_from_slice(text.as_bytes());
            v
        }
        Encoding::Utf16Le | Encoding::Utf16LeNoBom => {
            let mut v = if encoding == Encoding::Utf16Le {
                vec![0xFF, 0xFE]
            } else {
                vec![]
            };
            for u in text.encode_utf16() {
                v.extend_from_slice(&u.to_le_bytes());
            }
            v
        }
        Encoding::Utf16Be | Encoding::Utf16BeNoBom => {
            let mut v = if encoding == Encoding::Utf16Be {
                vec![0xFE, 0xFF]
            } else {
                vec![]
            };
            for u in text.encode_utf16() {
                v.extend_from_slice(&u.to_be_bytes());
            }
            v
        }
        // A character Windows-1252 has no byte for would be written as `?`:
        // callers check `can_encode` first and save as UTF-8 instead.
        Encoding::Windows1252 => text
            .chars()
            .map(|c| cp1252_byte(c).unwrap_or(b'?'))
            .collect(),
    }
}

/// Whether `encode` writes every character of `text` in `encoding`. Only
/// Windows-1252 can fail: it has no byte for most of Unicode.
pub fn can_encode(text: &str, encoding: Encoding) -> bool {
    match encoding {
        Encoding::Windows1252 => text.chars().all(|c| cp1252_byte(c).is_some()),
        Encoding::Utf8
        | Encoding::Utf8Bom
        | Encoding::Utf16Le
        | Encoding::Utf16Be
        | Encoding::Utf16LeNoBom
        | Encoding::Utf16BeNoBom => true,
    }
}

/// The text and its encoding. Only an exact decoding is accepted: a BOM or
/// a UTF-16 look over bytes that don't decode cleanly (invalid UTF-8 after
/// the BOM, an odd byte count, an unpaired surrogate) falls through to the
/// next guess, ending at Windows-1252, rather than replacing bytes with
/// U+FFFD that saving would then write back in their place.
fn decode_text(bytes: &[u8]) -> (String, Encoding) {
    let exact = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        std::str::from_utf8(rest)
            .ok()
            .map(|s| (s.to_string(), Encoding::Utf8Bom))
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        utf16(rest, false).map(|s| (s, Encoding::Utf16Le))
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        utf16(rest, true).map(|s| (s, Encoding::Utf16Be))
    } else if let Some(be) = bomless_utf16(bytes) {
        utf16(bytes, be).map(|s| {
            let e = if be {
                Encoding::Utf16BeNoBom
            } else {
                Encoding::Utf16LeNoBom
            };
            (s, e)
        })
    } else {
        None
    };
    exact.unwrap_or_else(|| match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), Encoding::Utf8),
        Err(_) => (
            bytes.iter().map(|&b| cp1252_char(b)).collect(),
            Encoding::Windows1252,
        ),
    })
}

/// UTF-16 in the given byte order, or None unless every unit decodes.
fn utf16(bytes: &[u8], be: bool) -> Option<String> {
    let (pairs, odd) = bytes.as_chunks::<2>();
    if !odd.is_empty() {
        return None;
    }
    let units = pairs.iter().map(|&p| {
        if be {
            u16::from_be_bytes(p)
        } else {
            u16::from_le_bytes(p)
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

/// UTF-16 without a BOM shows as text with a NUL in every other byte.
/// Returns Some(big_endian) when the first kilobyte looks like that.
fn bomless_utf16(bytes: &[u8]) -> Option<bool> {
    let head = &bytes[..bytes.len().min(1024)];
    if head.len() < 4 || !head.len().is_multiple_of(2) {
        return None;
    }
    let pairs = head.len() / 2;
    let even = head.iter().step_by(2).filter(|&&b| b == 0).count();
    let odd = head.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    if odd * 10 >= pairs * 9 && even == 0 {
        Some(false)
    } else if even * 10 >= pairs * 9 && odd == 0 {
        Some(true)
    } else {
        None
    }
}

/// Windows-1252's 0x80..=0x9F. Undefined slots map to the C1 control of the
/// same number, so every byte round-trips.
const CP1252: [u32; 32] = [
    0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
];

fn cp1252_char(b: u8) -> char {
    match b {
        0x80..=0x9F => char::from_u32(CP1252[(b - 0x80) as usize]).unwrap_or('\u{FFFD}'),
        _ => b as char,
    }
}

/// The Windows-1252 byte for `c`, or None when it has none.
fn cp1252_byte(c: char) -> Option<u8> {
    let u = c as u32;
    if u < 0x80 || (0xA0..=0xFF).contains(&u) {
        return Some(u as u8);
    }
    CP1252.iter().position(|&x| x == u).map(|i| 0x80 + i as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(bytes: &[u8]) {
        let d = decode(bytes);
        assert_eq!(
            encode(&d.text, d.encoding, d.line_ending),
            bytes,
            "{:?}",
            d.encoding
        );
    }

    #[test]
    fn every_encoding_round_trips() {
        round_trip(b"plain\nlf\n");
        round_trip(b"dos\r\nlines\r\n");
        round_trip("\u{feff}bom é\n".as_bytes());
        let le: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("hé\r\n".encode_utf16().flat_map(|u| u.to_le_bytes()))
            .collect();
        round_trip(&le);
        let be: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain("hé\n".encode_utf16().flat_map(|u| u.to_be_bytes()))
            .collect();
        round_trip(&be);
        let all: Vec<u8> = (0u8..=255).filter(|&b| b != b'\r' && b != b'\n').collect();
        round_trip(&all);
    }

    #[test]
    fn bytes_that_dont_decode_exactly_fall_back_and_round_trip() {
        // Invalid UTF-8 after a UTF-8 BOM.
        let bad_bom = [0xEF, 0xBB, 0xBF, b'a', 0xFF, b'\n'];
        assert_eq!(decode(&bad_bom).encoding, Encoding::Windows1252);
        round_trip(&bad_bom);
        // UTF-16 with a BOM and an odd byte count.
        let odd = [0xFF, 0xFE, b'a', 0, b'b'];
        assert_eq!(decode(&odd).encoding, Encoding::Windows1252);
        round_trip(&odd);
        // UTF-16 with a BOM and an unpaired surrogate.
        let lone = [0xFE, 0xFF, 0, b'a', 0xD8, 0x00, 0, b'b'];
        assert_eq!(decode(&lone).encoding, Encoding::Windows1252);
        round_trip(&lone);
        // What looks like BOM-less UTF-16 but ends in an unpaired surrogate.
        let bomless: Vec<u8> = "abcdefghijklmnopqrst"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .chain([0x41, 0xDC])
            .collect();
        assert_eq!(decode(&bomless).encoding, Encoding::Windows1252);
        round_trip(&bomless);
    }

    #[test]
    fn windows_1252_knows_what_it_can_hold() {
        // Every character a Windows-1252 file decodes to encodes back.
        let all: Vec<u8> = (0u8..=255).collect();
        let d = decode(&all);
        assert_eq!(d.encoding, Encoding::Windows1252);
        assert!(can_encode(&d.text, Encoding::Windows1252));
        assert!(can_encode("café € – “quoted” ÿ", Encoding::Windows1252));
        // Characters it has no byte for, including the C1 control that
        // 0x80 does not map to (0x80 is €).
        for s in ["日本", "emoji 🙂", "\u{80}", "Ā", "\u{2028}"] {
            assert!(!can_encode(s, Encoding::Windows1252), "{s:?}");
        }
        // Unicode encodings hold everything.
        for e in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
            Encoding::Utf16LeNoBom,
            Encoding::Utf16BeNoBom,
        ] {
            assert!(can_encode("日本 🙂 \u{80}", e), "{e:?}");
        }
    }

    #[test]
    fn detection() {
        assert_eq!(decode(b"a\r\nb\r\nc\n").line_ending, LineEnding::Crlf);
        assert!(decode(b"a\r\nb\n").mixed);
        assert_eq!(decode(b"caf\xe9").encoding, Encoding::Windows1252);
        assert_eq!(decode(b"caf\xe9").text, "café");
        let bomless: Vec<u8> = "hello there"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(decode(&bomless).encoding, Encoding::Utf16LeNoBom);
        round_trip(&bomless);
        assert_eq!(decode(&bomless).text, "hello there");
    }
}
