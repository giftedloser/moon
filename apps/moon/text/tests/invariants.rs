//! What must hold after every command, whatever the text and cursors.
//!
//! Random documents go through random sequences of every editing, selection
//! and history command. After each one: selections are on char boundaries,
//! sorted, non-overlapping, with a valid primary; the buffer agrees with a
//! `String`; movement lands on boundaries in the right direction; and the
//! changes handed to the parser replay the old text into the new one with
//! correct points, which is what tree-sitter's `InputEdit` relies on.
//!
//!   MOON_FUZZ_ITERS=200000 cargo test -p moon-text --release --test invariants
//!   MOON_FUZZ_SEED=12345    to replay one case

mod common;

use common::*;
use moon_text::{
    movement::{next_grapheme, next_word, prev_grapheme, prev_word, word_at},
    search::{next_from, prev_from},
    Buffer, Change, Document, Query, Selection, Selections, WrapMap,
};
use std::ops::Range;

/// Replay `changes` onto `old`. Each change is in the coordinates of the
/// moment it was applied; its inserted text is found in `new` by carrying
/// its range through the changes after it.
fn check_changes(old: &str, new: &str, changes: &[Change], what: &str) {
    let mut s = old.to_string();
    for (k, c) in changes.iter().enumerate() {
        let what = format!("{what}: change {k} {c:?} of {changes:?}");
        assert!(c.start <= c.old_end, "{what}: backwards");
        assert!(c.old_end <= s.len(), "{what}: past the end of {s:?}");
        assert!(
            s.is_char_boundary(c.start) && s.is_char_boundary(c.old_end),
            "{what}: splits a char in {s:?}"
        );
        assert_eq!(c.start_point, point(&s, c.start), "{what}: start_point");
        assert_eq!(
            c.old_end_point,
            point(&s, c.old_end),
            "{what}: old_end_point"
        );
        // The inserted text, as pieces that later changes may shift or (by
        // inserting into it, as undoing a run of deletes does) split.
        let mut pieces: Vec<Range<usize>> = std::iter::once(c.start..c.new_end).collect();
        for later in &changes[k + 1..] {
            let d = later.new_end as isize - later.old_end as isize;
            let mut next = Vec::with_capacity(pieces.len() + 1);
            for p in pieces {
                if later.old_end <= p.start {
                    next.push((p.start as isize + d) as usize..(p.end as isize + d) as usize);
                } else if later.start >= p.end {
                    next.push(p);
                } else if later.start == later.old_end {
                    let n = later.new_end - later.start;
                    next.push(p.start..later.start);
                    next.push(later.new_end..p.end + n);
                } else {
                    panic!("{what}: a later change rewrites this one's text");
                }
            }
            pieces = next;
        }
        let inserted: String = pieces.into_iter().map(|p| &new[p]).collect();
        s.replace_range(c.start..c.old_end, &inserted);
        assert_eq!(
            c.new_end_point,
            point(&s, c.new_end),
            "{what}: new_end_point"
        );
    }
    assert_eq!(s, new, "{what}: replayed changes");
}

/// Movement from `at` lands on char boundaries, in the right direction;
/// grapheme steps land exactly on the neighbouring extended grapheme
/// boundaries.
fn check_movement(buf: &Buffer, s: &str, bounds: &[usize], at: usize, what: &str) {
    let what = format!("{what}: from {at} in {s:?}");
    let len = s.len();
    let p = prev_grapheme(buf, at);
    let n = next_grapheme(buf, at);
    let want_p = bounds.iter().rev().find(|&&b| b < at).copied().unwrap_or(0);
    let want_n = bounds.iter().find(|&&b| b > at).copied().unwrap_or(len);
    assert_eq!(p, want_p, "{what}: prev_grapheme");
    assert_eq!(n, want_n, "{what}: next_grapheme");
    let pw = prev_word(buf, at);
    let nw = next_word(buf, at);
    assert!(s.is_char_boundary(pw), "{what}: prev_word {pw}");
    assert!(s.is_char_boundary(nw), "{what}: next_word {nw}");
    assert!(pw < at || at == 0 && pw == 0, "{what}: prev_word {pw}");
    assert!(nw > at || at == len && nw == len, "{what}: next_word {nw}");
}

fn check_word_at(buf: &Buffer, s: &str, raw: usize, what: &str) {
    let r = word_at(buf, raw);
    let what = format!("{what}: word_at({raw}) = {r:?} in {s:?}");
    assert!(r.start <= r.end && r.end <= s.len(), "{what}");
    assert!(
        s.is_char_boundary(r.start) && s.is_char_boundary(r.end),
        "{what}"
    );
    let mut at = raw.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    assert!(r.start <= at && at <= r.end, "{what}: misses {at}");
    assert!(!s[r.clone()].contains('\n'), "{what}: spans a line break");
}

fn query(rng: &mut Rng) -> Query {
    let (pattern, regex) = *rng.pick(&[
        ("a", false),
        ("é", false),
        ("漢", false),
        ("foo", false),
        ("\n", false),
        (" ", false),
        ("(", false),
        (r"\w+", true),
        (r"(a)(b)?", true),
        ("^", true),
        ("$", true),
        (r"\s*", true),
        (r"[é漢]+", true),
        ("(", true),
        ("", false),
    ]);
    Query {
        pattern: pattern.into(),
        regex,
        case_sensitive: rng.chance(2),
        whole_word: rng.chance(3),
    }
}

fn check_search(rng: &mut Rng, s: &str, what: &str) {
    let q = query(rng);
    let Ok(ms) = q.find_all(s) else { return };
    let what = format!("{what}: {q:?}");
    for m in &ms {
        assert!(!m.range.is_empty(), "{what}: empty match");
        assert!(m.range.end <= s.len(), "{what}");
        assert!(
            s.is_char_boundary(m.range.start) && s.is_char_boundary(m.range.end),
            "{what}: match splits a char"
        );
    }
    for w in ms.windows(2) {
        assert!(
            w[0].range.end <= w[1].range.start,
            "{what}: overlapping matches"
        );
    }
    let at = boundary(rng, s);
    for i in [next_from(&ms, at), prev_from(&ms, at)]
        .into_iter()
        .flatten()
    {
        assert!(i < ms.len(), "{what}: index {i}");
    }
    if let Ok(edits) = q.replace_all(s, "<$1>") {
        assert_eq!(edits.len(), ms.len(), "{what}: replace_all count");
    }
}

/// One random command. Returns its name.
fn command(rng: &mut Rng, d: &mut Document) -> String {
    let len = d.len();
    let extend = rng.chance(3);
    let name: String = match rng.below(46) {
        0..=4 => {
            let t = snippet(rng);
            d.insert(&t);
            format!("insert {t:?}")
        }
        5 => {
            let t = snippet(rng);
            d.paste(&t);
            format!("paste {t:?}")
        }
        6 | 7 => {
            d.backspace();
            "backspace".into()
        }
        8 => {
            d.delete_forward();
            "delete_forward".into()
        }
        9 => {
            d.delete_word_left();
            "delete_word_left".into()
        }
        10 => {
            d.delete_word_right();
            "delete_word_right".into()
        }
        11 => {
            d.delete_to_line_start();
            "delete_to_line_start".into()
        }
        12 => {
            d.delete_lines();
            "delete_lines".into()
        }
        13 | 14 => {
            d.newline();
            "newline".into()
        }
        15 => {
            d.indent();
            "indent".into()
        }
        16 => {
            d.outdent();
            "outdent".into()
        }
        17 => {
            let up = rng.chance(2);
            d.move_lines(up);
            format!("move_lines {up}")
        }
        18 => {
            d.duplicate_lines();
            "duplicate_lines".into()
        }
        19 => {
            d.toggle_comment();
            "toggle_comment".into()
        }
        20 => {
            let (l, r) = *rng.pick(&[("**", "**"), ("`", "`"), ("(", ")"), ("é", "漢")]);
            d.surround(l, r);
            format!("surround {l} {r}")
        }
        21 => {
            let line = rng.usize(d.buffer().line_count() + 2);
            d.toggle_task(line);
            format!("toggle_task {line}")
        }
        22 => {
            let q = query(rng);
            let with = snippet(rng);
            let _ = d.replace_all(&q, &with);
            format!("replace_all {q:?} {with:?}")
        }
        23 => {
            let q = query(rng);
            let with = rng.pick(&["", "x", "$1$1", "é"]).to_string();
            let _ = d.replace_selected(&q, &with);
            format!("replace_selected {q:?} {with:?}")
        }
        24 => {
            let t = text(rng);
            d.replace_all_text(&t);
            "replace_all_text".into()
        }
        25..=27 => {
            d.undo();
            "undo".into()
        }
        28 => {
            d.redo();
            "redo".into()
        }
        29 => {
            d.history_mut().mark_saved();
            "mark_saved".into()
        }
        30 => {
            d.history_mut().seal();
            "seal".into()
        }
        31 => {
            match rng.below(6) {
                0 => d.move_left(extend),
                1 => d.move_right(extend),
                2 => d.move_word_left(extend),
                3 => d.move_word_right(extend),
                4 => d.move_home(extend),
                _ => d.move_end(extend),
            }
            "move".into()
        }
        32 => {
            if rng.chance(2) {
                d.move_to_start(extend)
            } else {
                d.move_to_end(extend)
            }
            "move_to_start/end".into()
        }
        33 => {
            let delta = rng.range(0, 6) as isize - 3;
            d.move_vertical(delta, extend);
            format!("move_vertical {delta}")
        }
        34 => {
            d.select_all();
            "select_all".into()
        }
        35 => {
            d.select_line();
            "select_line".into()
        }
        36 => {
            let at = raw_offset(rng, len);
            let add = rng.chance(2);
            d.select_word_at(at, add);
            format!("select_word_at {at} {add}")
        }
        37 => {
            let at = raw_offset(rng, len);
            d.add_cursor(at);
            format!("add_cursor {at}")
        }
        38 => {
            let delta = if rng.chance(2) { -1 } else { 1 };
            d.add_cursor_vertical(delta);
            format!("add_cursor_vertical {delta}")
        }
        39 => {
            d.select_next_occurrence();
            "select_next_occurrence".into()
        }
        40 => {
            d.select_all_occurrences();
            "select_all_occurrences".into()
        }
        41 => {
            d.collapse_selections();
            "collapse_selections".into()
        }
        42 => {
            let at = raw_offset(rng, len);
            d.set_cursor(at);
            format!("set_cursor {at}")
        }
        43 => {
            let (a, b) = (raw_offset(rng, len), raw_offset(rng, len));
            d.select(a..b);
            format!("select {a}..{b}")
        }
        44 => {
            // Raw offsets: off char boundaries, past the end.
            let list: Vec<Selection> = (0..rng.range(1, 5))
                .map(|_| Selection::new(raw_offset(rng, len), raw_offset(rng, len)))
                .collect();
            let p = rng.usize(list.len());
            d.set_selections(Selections::from_vec(list.clone(), p));
            format!("set_selections {list:?}")
        }
        _ => {
            d.tab_size = rng.range(1, 8) as usize;
            d.soft_tabs = rng.chance(2);
            d.markdown = rng.chance(2);
            "settings".into()
        }
    };
    name
}

#[test]
fn every_command_keeps_the_document_sound() {
    for_seeds(500, |seed| {
        let mut rng = Rng::new(seed);
        let mut d = document(&mut rng);
        let mut version = d.version();
        for step in 0..60 {
            d.take_changes();
            let old = d.text().to_string();
            let name = command(&mut rng, &mut d);
            let what = format!("seed {seed} step {step} {name}");
            let new = d.text().to_string();
            let changes = d.take_changes();

            assert_eq!(d.buffer().to_string(), new, "{what}: text cache is stale");
            assert_eq!(d.len(), new.len(), "{what}: len");
            check_selections(d.selections(), &new, &what);
            check_changes(&old, &new, &changes, &what);
            if changes.is_empty() {
                assert_eq!(old, new, "{what}: text changed with no change reported");
                assert_eq!(d.version(), version, "{what}: version moved with no change");
            } else {
                assert!(d.version() > version, "{what}: version did not move");
            }
            version = d.version();

            if step % 4 == 0 {
                check_buffer(d.buffer(), &new, &what);
            }
            check_points(&mut rng, d.buffer(), &new, &what);
            let bounds = grapheme_boundaries(&new);
            for _ in 0..4 {
                let at = boundary(&mut rng, &new);
                check_movement(d.buffer(), &new, &bounds, at, &what);
                check_word_at(d.buffer(), &new, raw_offset(&mut rng, new.len()), &what);
            }
            check_search(&mut rng, &new, &what);
            let _ = d.selected_text();
            let _ = d.counts();
        }
    });
}

/// The line edits a document reports let a soft-wrap map catch up by
/// re-wrapping only those lines, after one command or several, and land
/// exactly where a full rebuild would. Lines outside an edit really are
/// untouched.
#[test]
fn line_edits_keep_a_wrap_map_in_step() {
    for_seeds(300, |seed| {
        let mut rng = Rng::new(seed);
        let mut d = document(&mut rng);
        let width = rng.range(4, 40) as usize;
        let mut map = WrapMap::new(d.buffer(), width, d.tab_size);
        let mut tab = d.tab_size;
        let mut version = d.version();
        let mut lines: Vec<String> = d.text().split('\n').map(str::to_string).collect();
        for step in 0..40 {
            // Fall behind by a few commands at a time.
            let mut names = Vec::new();
            for _ in 0..rng.range(1, 5) {
                names.push(command(&mut rng, &mut d));
            }
            let what = format!("seed {seed} step {step} {names:?}");
            let now: Vec<String> = d.text().split('\n').map(str::to_string).collect();
            if d.tab_size != tab {
                tab = d.tab_size;
                map.set_width(d.buffer(), width, tab);
            } else if let Some(e) = d.line_edit_since(version) {
                assert!(
                    e.start <= e.old_end && e.start <= e.new_end,
                    "{what}: {e:?}"
                );
                assert!(e.old_end <= lines.len(), "{what}: {e:?} past old end");
                assert!(e.new_end <= now.len(), "{what}: {e:?} past new end");
                assert_eq!(lines[..e.start], now[..e.start], "{what}: before {e:?}");
                assert_eq!(lines[e.old_end..], now[e.new_end..], "{what}: after {e:?}");
                map.update(d.buffer(), e.start..e.old_end, e.new_end - e.start);
            } else if d.version() != version {
                assert_eq!(lines, now, "{what}: text changed with no line edit");
                map = WrapMap::new(d.buffer(), width, tab);
            }
            version = d.version();
            lines = now;
            assert!(
                map == WrapMap::new(d.buffer(), width, tab),
                "{what}: wrap map out of step"
            );
        }
    });
}

#[test]
fn line_edits_are_forgotten_after_a_while() {
    let mut d = Document::new("a\nb\n");
    let start = d.version();
    for _ in 0..300 {
        d.insert("x");
    }
    assert_eq!(d.line_edit_since(start), None);
    let recent = d.version() - 3;
    d.insert("y");
    let e = d.line_edit_since(recent).expect("recent edits are known");
    assert_eq!((e.start, e.old_end, e.new_end), (0, 1, 1));
    assert_eq!(d.line_edit_since(d.version()), None);
}

/// Grapheme and word movement over long texts, where clusters straddle the
/// rope's chunk boundaries, from every char boundary.
#[test]
fn movement_from_every_offset() {
    for_seeds(40, |seed| {
        let mut rng = Rng::new(seed);
        let n = rng.range(200, 900) as usize;
        let s = pieces(&mut rng, n);
        let buf = Buffer::new(&s);
        let bounds = grapheme_boundaries(&s);
        let what = format!("seed {seed}");
        for at in (0..=s.len()).filter(|&i| s.is_char_boundary(i)) {
            check_movement(&buf, &s, &bounds, at, &what);
            if at % 7 == 0 {
                check_word_at(&buf, &s, at, &what);
            }
        }
        // Walking by graphemes visits exactly the grapheme boundaries.
        let mut walk = vec![0];
        let mut at = 0;
        while at < s.len() {
            at = next_grapheme(&buf, at);
            walk.push(at);
        }
        assert_eq!(walk, bounds, "{what}: forward walk");
        let mut back = vec![s.len()];
        let mut at = s.len();
        while at > 0 {
            at = prev_grapheme(&buf, at);
            back.push(at);
        }
        back.reverse();
        assert_eq!(back, bounds, "{what}: backward walk");
    });
}

#[test]
fn selections_normalize_whatever_they_are_given() {
    for_seeds(3000, |seed| {
        let mut rng = Rng::new(seed);
        let len = rng.range(0, 40) as usize;
        let list: Vec<Selection> = (0..rng.range(1, 10))
            .map(|_| {
                let a = rng.usize(len + 1);
                if rng.chance(2) {
                    Selection::cursor(a)
                } else {
                    Selection::new(a, rng.usize(len + 1))
                }
            })
            .collect();
        let p = rng.usize(list.len());
        let s = Selections::from_vec(list.clone(), p);
        let what = format!("seed {seed}: {list:?} primary {p}");
        let all = "x".repeat(len);
        check_selections(&s, &all, &what);
        // Nothing selected is lost, and the primary lies inside the primary.
        for sel in &list {
            assert!(
                s.iter()
                    .any(|t| t.start() <= sel.start() && sel.end() <= t.end()),
                "{what}: lost {sel:?} in {s:?}"
            );
        }
        let pr = s.primary();
        assert!(
            pr.start() <= list[p].start() && list[p].end() <= pr.end(),
            "{what}: primary {pr:?} doesn't hold {:?}",
            list[p]
        );
        // Clamping to a shorter text keeps everything sound.
        let short = rng.usize(len + 1);
        let mut c = s.clone();
        c.clamp(short);
        check_selections(
            &c,
            &"x".repeat(short),
            &format!("{what} clamped to {short}"),
        );
    });
}
