//! Differential tests: the engine against a plain `String`.
//!
//! Random text full of multi-byte characters, combining marks, emoji, tabs
//! and line breaks goes through random edits and editing commands. Each
//! result is compared with one computed independently on a `String`: the
//! buffer against `replace_range`, the editing commands against small
//! reference implementations of what each one is specified to do, undo and
//! redo against the states recorded on the way, encodings against the bytes
//! they came from, and the incremental wrap map against one rebuilt from
//! scratch.
//!
//!   MOON_FUZZ_ITERS=200000 cargo test -p moon-text --release --test differential
//!   MOON_FUZZ_SEED=12345    to replay one case

mod common;

use common::*;
use moon_text::{
    encoding::{self, Encoding, LineEnding},
    Buffer, Document, Edit, Selection, Selections, WrapMap,
};
use std::ops::Range;
use unicode_width::UnicodeWidthChar;

// ---- buffer ----------------------------------------------------------------

#[test]
fn buffer_apply_matches_replace_range() {
    for_seeds(400, |seed| {
        let mut rng = Rng::new(seed);
        let mut model = text(&mut rng);
        let mut buf = Buffer::new(&model);
        for step in 0..20 {
            let batch = edits(&mut rng, &model);
            let what = format!("seed {seed} step {step} {batch:?} on {model:?}");
            buf.apply(&batch);
            let pairs: Vec<(Range<usize>, String)> = batch
                .iter()
                .map(|e| (e.range.clone(), e.text.clone()))
                .collect();
            model = apply_model(&model, &pairs);
            check_buffer(&buf, &model, &what);
            check_points(&mut rng, &buf, &model, &what);
        }
    });
}

// ---- wrapping --------------------------------------------------------------

fn same_wrap(a: &WrapMap, b: &WrapMap, buf: &Buffer, what: &str) {
    assert_eq!(a.row_count(), b.row_count(), "{what}: row_count");
    for row in 0..a.row_count() {
        assert_eq!(a.row_to_line(row), b.row_to_line(row), "{what}: row {row}");
    }
    for line in 0..buf.line_count() {
        assert_eq!(a.line_rows(line), b.line_rows(line), "{what}: line {line}");
        let len = buf.line_len(line);
        for sub in 0..a.line_rows(line).len() {
            assert_eq!(
                a.row_span(line, sub, len),
                b.row_span(line, sub, len),
                "{what}: span {line}/{sub}"
            );
        }
    }
}

/// Every row of a wrapped line fits the width, unless the row is one
/// character too wide to fit anywhere.
fn check_rows_fit(map: &WrapMap, buf: &Buffer, width: usize, tab: usize, what: &str) {
    if width == 0 {
        return;
    }
    for line in 0..buf.line_count() {
        let text = buf.line(line);
        let rows = map.line_rows(line).len();
        let mut prev_end = 0;
        for sub in 0..rows {
            let span = map.row_span(line, sub, text.len());
            assert_eq!(span.start, prev_end, "{what}: rows not contiguous");
            assert!(
                span.start < span.end || text.is_empty(),
                "{what}: empty row"
            );
            assert!(text.is_char_boundary(span.start), "{what}: split char");
            prev_end = span.end;
            let row = &text[span];
            let mut col = 0;
            let mut visible = 0;
            for c in row.chars() {
                let w = if c == '\t' {
                    tab - col % tab
                } else {
                    c.width().unwrap_or(0)
                };
                col += w;
                visible += usize::from(w > 0);
            }
            assert!(
                col <= width || visible <= 1,
                "{what}: line {line} row {sub} {row:?} is {col} wide at width {width}"
            );
        }
        assert_eq!(prev_end, text.len(), "{what}: rows don't reach the end");
    }
}

#[test]
fn wrap_update_matches_rebuild() {
    for_seeds(300, |seed| {
        let mut rng = Rng::new(seed);
        let mut buf = Buffer::new(&text(&mut rng));
        let mut width = rng.range(0, 24) as usize;
        let mut tab = rng.range(0, 8) as usize;
        let mut map = WrapMap::new(&buf, width, tab);
        for step in 0..15 {
            let what = format!("seed {seed} step {step} width {width} tab {tab}");
            if rng.chance(8) {
                width = rng.range(0, 24) as usize;
                tab = rng.range(0, 8) as usize;
                map.set_width(&buf, width, tab);
            } else {
                let model = buf.to_string();
                let batch = if rng.chance(2) {
                    let b = edits(&mut rng, &model);
                    b.into_iter().take(1).collect::<Vec<_>>()
                } else {
                    edits(&mut rng, &model)
                };
                let (Some(first), Some(last)) = (batch.first(), batch.last()) else {
                    continue;
                };
                let a = buf.line_of(first.range.start);
                let b = buf.line_of(last.range.end);
                let shift: isize = batch[..batch.len() - 1]
                    .iter()
                    .map(|e| e.text.len() as isize - e.range.len() as isize)
                    .sum();
                let new_end = (last.range.start as isize + shift) as usize + last.text.len();
                buf.apply(&batch);
                let new_count = buf.line_of(new_end) - a + 1;
                map.update(&buf, a..b + 1, new_count);
            }
            let fresh = WrapMap::new(&buf, width, tab);
            same_wrap(&map, &fresh, &buf, &what);
            check_rows_fit(&fresh, &buf, width, tab.max(1), &what);
        }
    });
}

// ---- encodings -------------------------------------------------------------

const ALL_ENCODINGS: [Encoding; 7] = [
    Encoding::Utf8,
    Encoding::Utf8Bom,
    Encoding::Utf16Le,
    Encoding::Utf16Be,
    Encoding::Utf16LeNoBom,
    Encoding::Utf16BeNoBom,
    Encoding::Windows1252,
];

/// Bytes a file might hold: valid text in each encoding, the same with a
/// byte damaged or cut short, and plain noise.
fn file_bytes(rng: &mut Rng) -> Vec<u8> {
    let mut t: String = if rng.chance(3) {
        // ASCII only, so BOM-less UTF-16 is recognised.
        (0..rng.range(2, 40))
            .map(|_| *rng.pick(&['a', 'b', ' ', '\n', 'z', '.', '1']))
            .collect()
    } else {
        text(rng)
    };
    if rng.chance(2) {
        t = t.replace('\n', "\r\n");
    }
    let mut v: Vec<u8> = match rng.below(9) {
        0 => t.into_bytes(),
        1 => [&[0xEF, 0xBB, 0xBF][..], t.as_bytes()].concat(),
        2 => [0xFF, 0xFE]
            .into_iter()
            .chain(t.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        3 => [0xFE, 0xFF]
            .into_iter()
            .chain(t.encode_utf16().flat_map(u16::to_be_bytes))
            .collect(),
        4 => t.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        5 => t.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        6 => t
            .chars()
            .map(|c| if (c as u32) < 256 { c as u8 } else { 0x80 })
            .collect(),
        _ => (0..rng.below(48)).map(|_| rng.below(256) as u8).collect(),
    };
    match rng.below(6) {
        0 if !v.is_empty() => {
            let i = rng.usize(v.len());
            v[i] = rng.below(256) as u8;
        }
        1 => {
            v.pop();
        }
        2 => {
            // An unpaired surrogate, in either byte order.
            let at = rng.usize(v.len() / 2 + 1) * 2;
            let at = at.min(v.len());
            v.splice(at..at, [0x00, 0xD8]);
        }
        _ => {}
    }
    v
}

#[test]
fn every_file_round_trips_byte_for_byte() {
    let seen = std::sync::Mutex::new(Vec::new());
    for_seeds(4000, |seed| {
        let mut rng = Rng::new(seed);
        let bytes = file_bytes(&mut rng);
        let d = encoding::decode(&bytes);
        seen.lock().unwrap().push(d.encoding);
        if !d.mixed {
            let back = encoding::encode(&d.text, d.encoding, d.line_ending);
            assert_eq!(
                back, bytes,
                "seed {seed}: {:?} {:?} text {:?}",
                d.encoding, d.line_ending, d.text
            );
        }
        // A Document opened from the bytes writes them back unchanged.
        let doc = Document::from_bytes(&bytes);
        if !doc.mixed_endings {
            assert_eq!(doc.to_bytes(), bytes, "seed {seed}: document");
        }
    });
    let seen = seen.into_inner().unwrap();
    // The fixed seed list must reach every encoding; a replay need not.
    if std::env::var("MOON_FUZZ_SEED").is_err() {
        for e in ALL_ENCODINGS {
            assert!(seen.contains(&e), "no case decoded as {e:?}");
        }
    }
}

#[test]
fn text_encodes_and_decodes_to_itself() {
    for_seeds(2000, |seed| {
        let mut rng = Rng::new(seed);
        // No `\r`: a `\r` before a `\n` would read back as a line ending.
        let t: String = text(&mut rng).replace('\r', "");
        let enc = *rng.pick(&[
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ]);
        let le = *rng.pick(&[LineEnding::Lf, LineEnding::Crlf]);
        let bytes = encoding::encode(&t, enc, le);
        let d = encoding::decode(&bytes);
        let what = format!("seed {seed}: {enc:?} {le:?} {t:?}");
        assert_eq!(d.text, t, "{what}");
        assert_eq!(d.encoding, enc, "{what}");
        assert!(!d.mixed, "{what}");
        if t.contains('\n') {
            assert_eq!(d.line_ending, le, "{what}");
        }
    });
}

// ---- editing commands against reference implementations --------------------

#[derive(Clone, Copy)]
struct Cfg {
    tab: usize,
    soft: bool,
    markdown: bool,
}

fn cfg(d: &Document) -> Cfg {
    Cfg {
        tab: d.tab_size,
        soft: d.soft_tabs,
        markdown: d.markdown,
    }
}

/// Replace selection `i` with `texts[i]`; each cursor lands after its text.
fn model_replace(
    text: &str,
    sels: &[Selection],
    primary: usize,
    texts: &[String],
    unchanged: &Selections,
) -> (String, Selections) {
    // Nothing to do leaves the selections alone, goal columns and all.
    if sels
        .iter()
        .zip(texts)
        .all(|(s, t)| s.is_empty() && t.is_empty())
    {
        return (text.to_string(), unchanged.clone());
    }
    let mut edits = Vec::new();
    let mut after = Vec::new();
    let mut delta: isize = 0;
    for (s, t) in sels.iter().zip(texts) {
        let start = (s.start() as isize + delta) as usize;
        after.push(Selection::cursor(start + t.len()));
        delta += t.len() as isize - s.range().len() as isize;
        edits.push((s.range(), t.clone()));
    }
    (
        apply_model(text, &edits),
        Selections::from_vec(after, primary),
    )
}

/// Delete the union of `ranges`; every offset moves back by what was
/// deleted before it.
fn model_delete(
    text: &str,
    sels: &[Selection],
    primary: usize,
    ranges: Vec<Range<usize>>,
    unchanged: &Selections,
) -> (String, Selections) {
    let mut rs: Vec<Range<usize>> = ranges.into_iter().filter(|r| !r.is_empty()).collect();
    if rs.is_empty() {
        return (text.to_string(), unchanged.clone());
    }
    rs.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in rs {
        if let Some(l) = merged.last_mut() {
            if r.start < l.end {
                l.end = l.end.max(r.end);
                continue;
            }
        }
        merged.push(r);
    }
    let gone = |p: usize| -> usize {
        merged
            .iter()
            .map(|r| p.min(r.end).saturating_sub(r.start))
            .sum()
    };
    let edits: Vec<(Range<usize>, String)> =
        merged.iter().map(|r| (r.clone(), String::new())).collect();
    let after: Vec<Selection> = sels
        .iter()
        .map(|s| Selection::new(s.anchor - gone(s.anchor), s.head - gone(s.head)))
        .collect();
    (
        apply_model(text, &edits),
        Selections::from_vec(after, primary),
    )
}

fn prev_boundary(bounds: &[usize], at: usize) -> usize {
    bounds.iter().rev().find(|&&b| b < at).copied().unwrap_or(0)
}

fn next_boundary(bounds: &[usize], at: usize, len: usize) -> usize {
    bounds.iter().find(|&&b| b > at).copied().unwrap_or(len)
}

fn backspace_ranges(text: &str, sels: &[Selection], c: Cfg) -> Vec<Range<usize>> {
    let bounds = grapheme_boundaries(text);
    sels.iter()
        .map(|s| {
            if !s.is_empty() {
                return s.range();
            }
            let h = s.head;
            let ls = line_start_of(text, h);
            let col = h - ls;
            if c.soft && col > 0 && text[ls..h].bytes().all(|b| b == b' ') {
                return h - ((col - 1) % c.tab + 1)..h;
            }
            prev_boundary(&bounds, h)..h
        })
        .collect()
}

fn delete_forward_ranges(text: &str, sels: &[Selection]) -> Vec<Range<usize>> {
    let bounds = grapheme_boundaries(text);
    sels.iter()
        .map(|s| {
            if s.is_empty() {
                s.head..next_boundary(&bounds, s.head, text.len())
            } else {
                s.range()
            }
        })
        .collect()
}

/// A Markdown list or quote marker: (bytes it takes, what the next line
/// starts with).
fn marker(line: &str) -> Option<(usize, String)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let (indent, rest) = line.split_at(indent_len);
    let (m, next) = if rest.starts_with("> ") {
        ("> ".to_string(), "> ".to_string())
    } else if ["- ", "* ", "+ "].iter().any(|p| rest.starts_with(p)) {
        (rest[..2].to_string(), rest[..2].to_string())
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=9).contains(&digits) {
            return None;
        }
        let sep = *rest.as_bytes().get(digits)?;
        if !(sep == b'.' || sep == b')') || rest.as_bytes().get(digits + 1) != Some(&b' ') {
            return None;
        }
        let n: u64 = rest[..digits].parse().unwrap();
        let sep = sep as char;
        (
            format!("{}{sep} ", &rest[..digits]),
            format!("{}{sep} ", n + 1),
        )
    };
    let mut len = indent_len + m.len();
    let mut next = format!("{indent}{next}");
    let tail = &line[len..];
    if ["[ ] ", "[x] ", "[X] "].iter().any(|p| tail.starts_with(p))
        || ["[ ]", "[x]", "[X]"].contains(&tail)
    {
        len += tail.len().min(4);
        next.push_str("[ ] ");
    }
    Some((len, next))
}

fn model_newline(text: &str, sels: &[Selection], primary: usize, c: Cfg) -> (String, Selections) {
    let unit = if c.soft {
        " ".repeat(c.tab)
    } else {
        "\t".to_string()
    };
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut after = Vec::new();
    let mut delta: isize = 0;
    for s in sels {
        let ls = line_start_of(text, s.start());
        let le = line_end_of(text, ls);
        let line = &text[ls..le];
        let col = s.start() - ls;
        let before = &line[..col];
        let indent: String = before
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let mut range = s.range();
        let mut insert = format!("\n{indent}");
        let mut head = None;
        if c.markdown {
            if let Some((len, next)) = marker(line) {
                let content = line.trim_end().len();
                if content <= len && col >= content {
                    // An empty item ends the list: clear the line (once,
                    // however many cursors sit on it).
                    let from = edits.last().map_or(0, |e| e.0.end);
                    range = ls.max(from)..s.end().max(le);
                    insert = String::new();
                } else if col >= len {
                    insert = format!("\n{next}");
                }
            }
        } else if let Some(open @ ('{' | '[' | '(')) =
            before.chars().rev().find(|c| !c.is_whitespace())
        {
            let close = match open {
                '{' => '}',
                '[' => ']',
                _ => ')',
            };
            let inner = format!("\n{indent}{unit}");
            if line[col..].chars().find(|c| !c.is_whitespace()) == Some(close) {
                head = Some(inner.len());
                insert = format!("{inner}\n{indent}");
            } else {
                insert = inner;
            }
        }
        let start = (range.start as isize + delta) as usize;
        after.push(Selection::cursor(start + head.unwrap_or(insert.len())));
        delta += insert.len() as isize - range.len() as isize;
        edits.push((range, insert));
    }
    (
        apply_model(text, &edits),
        Selections::from_vec(after, primary),
    )
}

/// Lines under the selections as merged blocks; a selection that ends at a
/// line start doesn't take that line.
fn blocks(text: &str, sels: &[Selection]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for s in sels {
        let a = point(text, s.start()).0;
        let mut b = point(text, s.end()).0;
        if b > a && s.end() == line_start_of(text, s.end()) {
            b -= 1;
        }
        match out.last_mut() {
            Some(l) if a <= l.end => l.end = l.end.max(b + 1),
            _ => out.push(a..b + 1),
        }
    }
    out
}

fn display_col(text: &str, at: usize, tab: usize) -> usize {
    let mut col = 0;
    for c in text[line_start_of(text, at)..at].chars() {
        col += if c == '\t' {
            tab - col % tab
        } else {
            c.width().unwrap_or(0)
        };
    }
    col
}

fn lines_of(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_string).collect()
}

/// Offset of (line, col); a line past the end is the end (a selection that
/// took a line break with it, moved to the last line).
fn offset_of(text: &str, (line, col): (usize, usize)) -> usize {
    line_starts(text).get(line).map_or(text.len(), |s| s + col)
}

/// Selections moved to the same columns `shift(line, block)` lines away.
fn shifted(
    old: &str,
    new: &str,
    sels: &[Selection],
    primary: usize,
    shift: impl Fn(usize) -> isize,
) -> Selections {
    let mv = |o: usize, line_of_start: usize| {
        let (l, c) = point(old, o);
        offset_of(new, ((l as isize + shift(line_of_start)) as usize, c))
    };
    let list = sels
        .iter()
        .map(|s| {
            let l = point(old, s.start()).0;
            Selection::new(mv(s.anchor, l), mv(s.head, l))
        })
        .collect();
    Selections::from_vec(list, primary)
}

/// One state of the undo history the test has seen.
struct Entry {
    before: (String, Selections),
    after: (String, Option<Selections>),
}

#[test]
fn commands_match_reference_and_undo_exactly() {
    for_seeds(600, |seed| {
        let mut rng = Rng::new(seed);
        let mut d = document(&mut rng);
        let mut model = d.text().to_string();
        let mut stack: Vec<Entry> = Vec::new();
        let mut pos = 0usize;
        let mut saved: Option<usize> = Some(0);

        for step in 0..40 {
            let sels: Vec<Selection> = d.selections().as_slice().to_vec();
            let primary = d.selections().primary_index();
            let c = cfg(&d);
            let before = (model.clone(), d.selections().clone());
            let state = d.history().state();
            d.history_mut().seal();
            let op = rng.below(24);
            let name: String;
            // (expected text, expected selections when they are specified)
            let mut expect: Option<(String, Option<Selections>)> = None;
            let mut redo_sels = true;
            match op {
                0 | 1 => {
                    let t = snippet(&mut rng);
                    name = format!("insert {t:?}");
                    d.insert(&t);
                    let texts = vec![t; sels.len()];
                    let (m, s) = model_replace(&model, &sels, primary, &texts, &before.1);
                    expect = Some((m, Some(s)));
                }
                2 => {
                    let t = if rng.chance(2) && sels.len() > 1 {
                        let lines: Vec<String> = (0..sels.len())
                            .map(|_| rng.pick(&["a", "é漢", "", "x y"]).to_string())
                            .collect();
                        let mut t = lines.join(if rng.chance(2) { "\n" } else { "\r\n" });
                        if rng.chance(2) {
                            t.push('\n');
                        }
                        t
                    } else {
                        snippet(&mut rng)
                    };
                    name = format!("paste {t:?}");
                    d.paste(&t);
                    let t = t.replace("\r\n", "\n");
                    let lines: Vec<String> = t
                        .trim_end_matches('\n')
                        .split('\n')
                        .map(str::to_string)
                        .collect();
                    let texts = if sels.len() > 1 && lines.len() == sels.len() {
                        lines
                    } else {
                        vec![t; sels.len()]
                    };
                    let (m, s) = model_replace(&model, &sels, primary, &texts, &before.1);
                    expect = Some((m, Some(s)));
                }
                3 | 4 => {
                    name = "backspace".into();
                    d.backspace();
                    let r = backspace_ranges(&model, &sels, c);
                    let (m, s) = model_delete(&model, &sels, primary, r, &before.1);
                    expect = Some((m, Some(s)));
                }
                5 => {
                    name = "delete_forward".into();
                    d.delete_forward();
                    let r = delete_forward_ranges(&model, &sels);
                    let (m, s) = model_delete(&model, &sels, primary, r, &before.1);
                    expect = Some((m, Some(s)));
                }
                6 => {
                    name = "delete_to_line_start".into();
                    d.delete_to_line_start();
                    let r = sels
                        .iter()
                        .map(|s| {
                            if s.is_empty() {
                                line_start_of(&model, s.head)..s.head
                            } else {
                                s.range()
                            }
                        })
                        .collect();
                    let (m, s) = model_delete(&model, &sels, primary, r, &before.1);
                    expect = Some((m, Some(s)));
                }
                7 | 8 => {
                    name = format!("newline markdown={}", c.markdown);
                    d.newline();
                    let (m, s) = model_newline(&model, &sels, primary, c);
                    expect = Some((m, Some(s)));
                }
                9 => {
                    name = "indent".into();
                    d.indent();
                    let multi = sels
                        .iter()
                        .any(|s| point(&model, s.start()).0 != point(&model, s.end()).0);
                    let unit = if c.soft {
                        " ".repeat(c.tab)
                    } else {
                        "\t".to_string()
                    };
                    if multi {
                        let mut lines = lines_of(&model);
                        for b in blocks(&model, &sels) {
                            for l in b {
                                if !lines[l].is_empty() {
                                    lines[l].insert_str(0, &unit);
                                }
                            }
                        }
                        expect = Some((lines.join("\n"), None));
                    } else {
                        let texts: Vec<String> = sels
                            .iter()
                            .map(|s| {
                                if c.soft {
                                    let col = display_col(&model, s.start(), c.tab);
                                    " ".repeat(c.tab - col % c.tab)
                                } else {
                                    "\t".to_string()
                                }
                            })
                            .collect();
                        let (m, s) = model_replace(&model, &sels, primary, &texts, &before.1);
                        expect = Some((m, Some(s)));
                    }
                }
                10 => {
                    name = "outdent".into();
                    d.outdent();
                    let mut lines = lines_of(&model);
                    for b in blocks(&model, &sels) {
                        for l in b {
                            let n = if lines[l].starts_with('\t') {
                                1
                            } else {
                                lines[l]
                                    .bytes()
                                    .take(c.tab)
                                    .take_while(|&b| b == b' ')
                                    .count()
                            };
                            lines[l].drain(..n);
                        }
                    }
                    expect = Some((lines.join("\n"), None));
                }
                11 => {
                    name = "delete_lines".into();
                    d.delete_lines();
                    let lines = lines_of(&model);
                    let bl = blocks(&model, &sels);
                    let kept: Vec<String> = lines
                        .into_iter()
                        .enumerate()
                        .filter(|(i, _)| !bl.iter().any(|b| b.contains(i)))
                        .map(|(_, l)| l)
                        .collect();
                    expect = Some((kept.join("\n"), None));
                }
                12 | 13 => {
                    let up = op == 12;
                    name = format!("move_lines up={up}");
                    d.move_lines(up);
                    let mut lines = lines_of(&model);
                    let bl = blocks(&model, &sels);
                    let stuck = if up {
                        bl.first().is_some_and(|b| b.start == 0)
                    } else {
                        bl.last().is_some_and(|b| b.end >= lines.len())
                    };
                    if stuck {
                        expect = Some((model.clone(), Some(before.1.clone())));
                    } else {
                        for b in &bl {
                            if up {
                                lines[b.start - 1..b.end].rotate_left(1);
                            } else {
                                lines[b.start..b.end + 1].rotate_right(1);
                            }
                        }
                        let m = lines.join("\n");
                        let s = shifted(&model, &m, &sels, primary, |_| if up { -1 } else { 1 });
                        expect = Some((m, Some(s)));
                    }
                }
                14 => {
                    name = "duplicate_lines".into();
                    d.duplicate_lines();
                    let mut lines = lines_of(&model);
                    let bl = blocks(&model, &sels);
                    for b in bl.iter().rev() {
                        let copy: Vec<String> = lines[b.clone()].to_vec();
                        lines.splice(b.end..b.end, copy);
                    }
                    let m = lines.join("\n");
                    let s = shifted(&model, &m, &sels, primary, |line| {
                        bl.iter()
                            .take_while(|b| b.start <= line)
                            .map(|b| b.len() as isize)
                            .sum()
                    });
                    expect = Some((m, Some(s)));
                }
                15 => {
                    let t = text(&mut rng);
                    name = "replace_all_text".into();
                    d.replace_all_text(&t);
                    expect = Some((t, None));
                }
                16 => {
                    name = "set_selections".into();
                    let mut list: Vec<Selection> =
                        selections(&mut rng, &model).iter().copied().collect();
                    // Now and then an offset off a char boundary or past the end.
                    if rng.chance(3) {
                        list.push(Selection::new(
                            raw_offset(&mut rng, model.len()),
                            raw_offset(&mut rng, model.len()),
                        ));
                    }
                    let p = rng.usize(list.len());
                    d.set_selections(Selections::from_vec(list, p));
                }
                17 => {
                    name = "move".into();
                    let extend = rng.chance(2);
                    match rng.below(8) {
                        0 => d.move_left(extend),
                        1 => d.move_right(extend),
                        2 => d.move_word_left(extend),
                        3 => d.move_word_right(extend),
                        4 => d.move_home(extend),
                        5 => d.move_end(extend),
                        6 => d.move_vertical(rng.range(0, 4) as isize - 2, extend),
                        _ => d.add_cursor(raw_offset(&mut rng, model.len())),
                    }
                }
                18 => {
                    name = "mark_saved".into();
                    d.history_mut().mark_saved();
                    saved = Some(pos);
                }
                19 | 20 => {
                    name = "undo".into();
                    let did = d.undo();
                    assert_eq!(did, pos > 0, "seed {seed} step {step}: undo returned {did}");
                    if did {
                        pos -= 1;
                        let e = &stack[pos];
                        model = e.before.0.clone();
                        assert_eq!(&*d.text(), model, "seed {seed} step {step}: undo text");
                        assert_eq!(
                            d.selections(),
                            &e.before.1,
                            "seed {seed} step {step}: undo selections"
                        );
                    }
                }
                21 => {
                    name = "redo".into();
                    let did = d.redo();
                    assert_eq!(
                        did,
                        pos < stack.len(),
                        "seed {seed} step {step}: redo returned {did}"
                    );
                    if did {
                        let e = &stack[pos];
                        pos += 1;
                        model = e.after.0.clone();
                        assert_eq!(&*d.text(), model, "seed {seed} step {step}: redo text");
                        if let Some(s) = &e.after.1 {
                            assert_eq!(
                                d.selections(),
                                s,
                                "seed {seed} step {step}: redo selections"
                            );
                        }
                    }
                }
                _ => {
                    // Commands without a reference model: checked for
                    // soundness and undo only.
                    match rng.below(7) {
                        0 => {
                            name = "delete_word_left".into();
                            d.delete_word_left();
                        }
                        1 => {
                            name = "delete_word_right".into();
                            d.delete_word_right();
                        }
                        2 => {
                            name = "toggle_comment".into();
                            d.toggle_comment();
                        }
                        3 => {
                            let (l, r) =
                                *rng.pick(&[("**", "**"), ("`", "`"), ("(", ")"), ("é", "漢")]);
                            name = format!("surround {l} {r}");
                            d.surround(l, r);
                        }
                        4 => {
                            let line = rng.usize(line_count(&model) + 1);
                            name = format!("toggle_task {line}");
                            d.toggle_task(line);
                        }
                        5 => {
                            let q =
                                moon_text::Query::new(*rng.pick(&["a", "é", "漢", "foo", "\n"]));
                            let with = snippet(&mut rng);
                            name = format!("replace_all {q:?} {with:?}");
                            let _ = d.replace_all(&q, &with);
                            // replace_all moves the cursor after recording.
                            redo_sels = false;
                        }
                        _ => {
                            name = "select_next_occurrence".into();
                            d.select_next_occurrence();
                        }
                    }
                }
            }
            let what = format!(
                "seed {seed} step {step} {name} on {:?} with {:?}",
                before.0, before.1
            );
            let now = d.text().to_string();
            check_selections(d.selections(), &now, &what);
            if let Some((text, sels)) = expect {
                assert_eq!(now, text, "{what}: text");
                if let Some(s) = sels {
                    assert_eq!(d.selections(), &s, "{what}: selections");
                }
            }
            if !matches!(op, 19..=21) {
                if d.history().state() != state {
                    // A new transaction; anything to redo is gone.
                    stack.truncate(pos);
                    if saved.is_some_and(|s| s > pos) {
                        saved = None;
                    }
                    stack.push(Entry {
                        before: before.clone(),
                        after: (now.clone(), redo_sels.then(|| d.selections().clone())),
                    });
                    pos += 1;
                } else {
                    assert_eq!(now, model, "{what}: text changed with no history");
                }
                model = now;
            }
            assert_eq!(
                d.is_dirty(),
                saved != Some(pos),
                "{what}: is_dirty (pos {pos}, saved {saved:?})"
            );
        }

        // Undo everything: the original text, clean if it was never saved
        // elsewhere.
        while d.undo() {}
        let original = stack.first().map_or(model.clone(), |e| e.before.0.clone());
        assert_eq!(&*d.text(), original, "seed {seed}: undo all");
        assert_eq!(
            d.is_dirty(),
            saved != Some(0),
            "seed {seed}: dirty after undo all"
        );
        // And redo it all.
        while d.redo() {}
        let last = stack.last().map_or(original.clone(), |e| e.after.0.clone());
        assert_eq!(&*d.text(), last, "seed {seed}: redo all");
    });
}

/// Typing and deleting coalesce into fewer transactions than steps; undo
/// all still returns to the original, clean, and redo all to the end.
#[test]
fn coalesced_runs_undo_and_redo_as_a_whole() {
    for_seeds(400, |seed| {
        let mut rng = Rng::new(seed);
        let mut d = document(&mut rng);
        let original = d.text().to_string();
        let mut last_sels = d.selections().clone();
        let mut saved_text = Some(original.clone());
        // Whether the save point is the untouched original.
        let mut saved_at_origin = true;
        for _ in 0..60 {
            let state = d.history().state();
            match rng.below(12) {
                0..=5 => {
                    let c = rng.pick(&["a", "b", " ", "é", "漢", "🚀", "\n"]);
                    d.insert(c);
                }
                6 | 7 => d.backspace(),
                8 => d.delete_forward(),
                9 => d.move_left(false),
                10 => {
                    d.history_mut().mark_saved();
                    saved_text = Some(d.text().to_string());
                    saved_at_origin = d.history().state() == 0;
                }
                _ => {
                    let at = boundary(&mut rng, &d.text());
                    d.set_cursor(at);
                }
            }
            if d.history().state() != state {
                last_sels = d.selections().clone();
            }
            if !d.is_dirty() {
                assert_eq!(
                    Some(d.text().to_string()),
                    saved_text,
                    "seed {seed}: clean but changed"
                );
            }
        }
        let end = d.text().to_string();
        while d.undo() {}
        assert_eq!(&*d.text(), original, "seed {seed}: undo all");
        assert_eq!(
            d.is_dirty(),
            !saved_at_origin,
            "seed {seed}: dirty after undo all"
        );
        while d.redo() {}
        assert_eq!(&*d.text(), end, "seed {seed}: redo all");
        assert_eq!(
            d.selections(),
            &last_sels,
            "seed {seed}: redo all selections"
        );
    });
}

#[test]
fn edit_constructors() {
    assert_eq!(Edit::insert(3, "x"), Edit::new(3..3, "x"));
    assert_eq!(Edit::delete(1..2), Edit::new(1..2, ""));
}
