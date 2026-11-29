//! What the fuzz tests share: a seeded generator, text built from pieces
//! that stress offsets (multi-byte characters, combining marks, emoji,
//! tabs, line breaks, Markdown markers, brackets), a `String` model of the
//! buffer, and the selection invariants.
//!
//!   MOON_FUZZ_ITERS=200000 cargo test -p moon-text --release --tests
//!   MOON_FUZZ_SEED=12345    to replay one case

#![allow(dead_code)]

use moon_text::{Buffer, Document, Selection, Selections};
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};
use unicode_segmentation::UnicodeSegmentation;

/// splitmix64: tiny, fast and good enough to drive a fuzzer.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x6A09_E667_F3BC_C909)
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next() % n
        }
    }
    /// Uniform in `lo..=hi`.
    pub fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi - lo + 1)
    }
    pub fn usize(&mut self, n: usize) -> usize {
        self.below(n as u64) as usize
    }
    pub fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.usize(items.len())]
    }
}

/// How many cases to run: `MOON_FUZZ_ITERS`, else `debug` in a debug build
/// and ten times that in release.
pub fn iters(debug: u64) -> u64 {
    std::env::var("MOON_FUZZ_ITERS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(if cfg!(debug_assertions) {
            debug
        } else {
            debug * 10
        })
}

/// Run `check` for seeds `0..iters(debug)` across every core, or for the
/// one seed in `MOON_FUZZ_SEED`.
pub fn for_seeds(debug: u64, check: impl Fn(u64) + Sync) {
    if let Some(seed) = std::env::var("MOON_FUZZ_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
    {
        check(seed);
        return;
    }
    let cases = iters(debug);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()) as u64;
    // The first failure stops every thread, so it is the one reported.
    let failed = AtomicBool::new(false);
    struct Flag<'a>(&'a AtomicBool);
    impl Drop for Flag<'_> {
        fn drop(&mut self) {
            if std::thread::panicking() {
                self.0.store(true, Ordering::Relaxed);
            }
        }
    }
    std::thread::scope(|scope| {
        for t in 0..threads {
            let (check, failed) = (&check, &failed);
            scope.spawn(move || {
                let _flag = Flag(failed);
                let mut seed = t;
                while seed < cases && !failed.load(Ordering::Relaxed) {
                    check(seed);
                    seed += threads;
                }
            });
        }
    });
}

const PIECES: &[&str] = &[
    "a",
    "b",
    "x",
    "foo",
    "bar",
    "baz_1",
    "hello",
    "world",
    "42",
    " ",
    " ",
    "  ",
    "    ",
    "\t",
    "\n",
    "\n",
    "\n",
    "\n\n",
    "é",
    "漢",
    "字",
    "🚀",
    "👍🏽",
    "🇬🇧",
    "e\u{301}",
    "a\u{308}\u{301}",
    "\u{200d}",
    "\u{fe0f}",
    ".",
    ",",
    ";",
    "::",
    "->",
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    "<",
    ">",
    "- ",
    "* ",
    "1. ",
    "9) ",
    "> ",
    "[ ] ",
    "[x] ",
    "**",
    "`",
    "<!--",
    "-->",
    "\r",
];

/// A piece of text: mostly short, now and then long enough to span several
/// rope chunks.
pub fn text(rng: &mut Rng) -> String {
    let n = match rng.below(20) {
        0 => 0,
        1 => rng.range(400, 1500),
        _ => rng.range(1, 60),
    };
    pieces(rng, n as usize)
}

pub fn pieces(rng: &mut Rng, n: usize) -> String {
    let mut s = String::new();
    for _ in 0..n {
        if rng.chance(12) {
            // Start a line with indent or a list marker.
            s.push('\n');
            s.push_str(rng.pick(&["", "  ", "    ", "\t", "- ", "  - [ ] ", "3. ", "> "]));
        }
        s.push_str(rng.pick(PIECES));
    }
    s
}

/// Short text to type or paste.
pub fn snippet(rng: &mut Rng) -> String {
    match rng.below(10) {
        0 => String::new(),
        1..=5 => rng.pick(PIECES).to_string(),
        _ => {
            let n = rng.range(1, 6) as usize;
            pieces(rng, n)
        }
    }
}

/// Any byte offset, char boundary or not, sometimes past the end.
pub fn raw_offset(rng: &mut Rng, len: usize) -> usize {
    match rng.below(10) {
        0 => 0,
        1 => len,
        2 => len + rng.range(1, 5) as usize,
        _ => rng.usize(len + 1),
    }
}

/// A char boundary of `s`.
pub fn boundary(rng: &mut Rng, s: &str) -> usize {
    let mut at = raw_offset(rng, s.len()).min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Random selections on char boundaries of `s`.
pub fn selections(rng: &mut Rng, s: &str) -> Selections {
    let n = match rng.below(6) {
        0..=2 => 1,
        3 | 4 => rng.range(2, 4) as usize,
        _ => rng.range(5, 12) as usize,
    };
    let list: Vec<Selection> = (0..n)
        .map(|_| {
            let a = boundary(rng, s);
            if rng.chance(2) {
                Selection::cursor(a)
            } else {
                Selection::new(a, boundary(rng, s))
            }
        })
        .collect();
    let primary = rng.usize(list.len());
    Selections::from_vec(list, primary)
}

/// Sorted, non-overlapping edits on char boundaries of `s`. Inserts may
/// share an offset with each other or touch a replacement.
pub fn edits(rng: &mut Rng, s: &str) -> Vec<moon_text::Edit> {
    let n = rng.range(0, 6) as usize;
    let mut cuts: Vec<usize> = (0..n * 2).map(|_| boundary(rng, s)).collect();
    cuts.sort_unstable();
    cuts.chunks(2)
        .map(|c| {
            let range = if rng.chance(3) {
                c[0]..c[0]
            } else {
                c[0]..c[1]
            };
            moon_text::Edit::new(range, snippet(rng))
        })
        .collect()
}

// ---- the String model -----------------------------------------------------

/// Apply sorted, non-overlapping edits front to back with a running shift.
pub fn apply_model(s: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut out = s.to_string();
    let mut delta: isize = 0;
    for (r, t) in edits {
        let a = (r.start as isize + delta) as usize;
        let b = (r.end as isize + delta) as usize;
        out.replace_range(a..b, t);
        delta += t.len() as isize - r.len() as isize;
    }
    out
}

pub fn line_count(s: &str) -> usize {
    s.matches('\n').count() + 1
}

pub fn line_start_of(s: &str, at: usize) -> usize {
    s[..at].rfind('\n').map_or(0, |i| i + 1)
}

pub fn line_end_of(s: &str, at: usize) -> usize {
    s[at..].find('\n').map_or(s.len(), |i| at + i)
}

/// (line, byte column) of `at`, counted directly.
pub fn point(s: &str, at: usize) -> (usize, usize) {
    let line = s[..at].matches('\n').count();
    (line, at - line_start_of(s, at))
}

/// Byte offset where each line starts.
pub fn line_starts(s: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(s.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

/// Every extended grapheme boundary, 0 and the length included.
pub fn grapheme_boundaries(s: &str) -> Vec<usize> {
    let mut v: Vec<usize> = s.grapheme_indices(true).map(|(i, _)| i).collect();
    v.push(s.len());
    v
}

// ---- invariants -----------------------------------------------------------

/// Offsets in range and on char boundaries, sorted, never overlapping, a
/// valid primary.
pub fn check_selections(s: &Selections, text: &str, what: &str) {
    assert!(!s.is_empty(), "{what}: no selections");
    assert!(
        s.primary_index() < s.len(),
        "{what}: primary {} of {}",
        s.primary_index(),
        s.len()
    );
    for sel in s.iter() {
        for o in [sel.anchor, sel.head] {
            assert!(o <= text.len(), "{what}: {sel:?} past len {}", text.len());
            assert!(
                text.is_char_boundary(o),
                "{what}: {sel:?} splits a char in {text:?}"
            );
        }
    }
    for w in s.as_slice().windows(2) {
        let (a, b) = (w[0], w[1]);
        assert!(a.start() <= b.start(), "{what}: unsorted {a:?} {b:?}");
        assert!(a.end() <= b.start(), "{what}: overlap {a:?} {b:?}");
        if a.end() == b.start() {
            assert!(
                !a.is_empty() && !b.is_empty(),
                "{what}: a cursor touches {a:?} {b:?}"
            );
        }
    }
}

/// The buffer agrees with a `String` holding the same text.
pub fn check_buffer(b: &Buffer, s: &str, what: &str) {
    assert_eq!(b.to_string(), s, "{what}");
    assert_eq!(b.len(), s.len(), "{what}: len");
    assert_eq!(b.is_empty(), s.is_empty(), "{what}: is_empty");
    let starts = line_starts(s);
    assert_eq!(b.line_count(), starts.len(), "{what}: line_count");
    for (l, &start) in starts.iter().enumerate() {
        let end = line_end_of(s, start);
        assert_eq!(b.line_start(l), start, "{what}: line_start({l})");
        assert_eq!(b.line_end(l), end, "{what}: line_end({l})");
        assert_eq!(b.line_len(l), end - start, "{what}: line_len({l})");
        assert_eq!(b.line(l), &s[start..end], "{what}: line({l})");
    }
    let past = starts.len();
    assert_eq!(b.line_start(past), s.len(), "{what}: line_start past end");
    assert_eq!(b.line(past), "", "{what}: line past end");
}

/// Spot-check offset <-> point conversions at a few offsets.
pub fn check_points(rng: &mut Rng, b: &Buffer, s: &str, what: &str) {
    for _ in 0..8 {
        let raw = raw_offset(rng, s.len());
        let at = boundary(rng, s);
        let p = point(s, at);
        assert_eq!(b.point(at), p, "{what}: point({at})");
        assert_eq!(b.line_of(at), p.0, "{what}: line_of({at})");
        assert_eq!(b.offset(p.0, p.1), at, "{what}: offset{p:?}");
        // Clip rounds down to a char boundary.
        let mut clip = raw.min(s.len());
        while !s.is_char_boundary(clip) {
            clip -= 1;
        }
        assert_eq!(b.clip(raw), clip, "{what}: clip({raw})");
        // A column past the line's end clamps to the end.
        let line = rng.usize(line_count(s) + 2);
        let col = rng.usize(80);
        let l = line.min(line_count(s) - 1);
        let start = line_starts(s)[l];
        let end = line_end_of(s, start);
        let mut want = (start + col).min(end);
        while !s.is_char_boundary(want) {
            want -= 1;
        }
        assert_eq!(b.offset(line, col), want, "{what}: offset({line}, {col})");
        assert_eq!(b.char_at(at), s[at..].chars().next(), "{what}: char_at");
        assert_eq!(
            b.char_before(at),
            s[..at].chars().next_back(),
            "{what}: char_before"
        );
        let other = boundary(rng, s);
        let (lo, hi) = (at.min(other), at.max(other));
        assert_eq!(b.slice(lo..hi), &s[lo..hi], "{what}: slice");
        assert_eq!(
            b.lines_in(lo..hi),
            point(s, lo).0..point(s, hi).0 + 1,
            "{what}: lines_in"
        );
    }
}

/// A document with random text, settings and selections.
pub fn document(rng: &mut Rng) -> Document {
    let t = text(rng);
    let mut d = Document::new(&t);
    d.tab_size = rng.range(1, 8) as usize;
    d.soft_tabs = !rng.chance(3);
    d.markdown = rng.chance(2);
    let s = selections(rng, &t);
    d.set_selections(s);
    d
}
