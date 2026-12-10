//! Spell check with the system's own checker. On Windows that is the one
//! Office and Edge use: it follows your Windows language, and words you add
//! go to your Windows custom dictionary (and come back from it).
//!
//! Runs on the UI thread (the checker is a COM object of this thread), and
//! only over text being drawn, so its cost follows what's on screen. Results
//! are cached by text.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

/// More cached texts than this and the cache starts over.
const CACHE_MAX: usize = 4000;

thread_local! {
    static SPELLER: RefCell<Option<Option<Speller>>> = const { RefCell::new(None) };
}

/// Run `f` with the speller, starting it the first time. None where there
/// is no system checker.
pub fn with<R>(f: impl FnOnce(&Speller) -> R) -> Option<R> {
    SPELLER.with(|s| {
        let mut s = s.borrow_mut();
        if s.is_none() {
            *s = Some(Speller::new());
        }
        s.as_ref().and_then(|o| o.as_ref()).map(f)
    })
}

/// Let go of the system checker now, while Moon is still running normally.
/// Releasing it later, as the process shuts down, can hang the exit on
/// Windows (the checker is a COM object and wants threads that are gone by
/// then): a closed Moon stayed behind holding its memory and Moon.exe.
/// After this, spelling is off until Moon starts again.
pub fn shutdown() {
    SPELLER.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            *s = Some(None);
        }
    });
}

/// Misspelled words in `text`, as byte ranges (cached).
pub fn misspelled(text: &str) -> Rc<Vec<Range<usize>>> {
    with(|s| s.misspelled(text)).unwrap_or_default()
}

/// A misspelled word under the mouse: where it is in the document.
#[derive(Clone, Debug)]
pub struct Hit {
    pub range: Range<usize>,
    pub word: String,
}

/// Misspelled words in one source line of a document, as byte ranges in
/// the line. In Markdown, inline code, link targets, autolinks and tags
/// aren't prose and are skipped.
pub fn line_errors(line: &str, markdown: bool) -> Vec<Range<usize>> {
    let found = misspelled(line);
    if found.is_empty() || !markdown {
        return found.to_vec();
    }
    let skip = not_prose(line);
    found
        .iter()
        .filter(|r| !skip.iter().any(|s| s.start < r.end && r.start < s.end))
        .cloned()
        .collect()
}

/// Parts of a Markdown line that aren't prose: `code`, (link targets),
/// <autolinks and tags>.
fn not_prose(line: &str) -> Vec<Range<usize>> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'`' => {
                let run = b[i..].iter().take_while(|&&c| c == b'`').count();
                let fence = &line[i..i + run];
                match line[i + run..].find(fence) {
                    Some(e) => {
                        let end = i + run + e + run;
                        out.push(i..end);
                        i = end;
                    }
                    None => {
                        out.push(i..b.len());
                        i = b.len();
                    }
                }
            }
            b']' if b.get(i + 1) == Some(&b'(') => {
                let end = line[i..].find(')').map_or(b.len(), |e| i + e + 1);
                out.push(i..end);
                i = end;
            }
            b'<' => {
                let end = line[i..].find('>').map_or(i + 1, |e| i + e + 1);
                out.push(i..end);
                i = end;
            }
            _ => i += 1,
        }
    }
    out
}

/// Fenced code in a Markdown document, line by line: whether each line is
/// part of a fence (its markers included), and whether a fence is open
/// after it. Kept up to date edit by edit; only an edit that touches a
/// fence marker scans the document again.
#[derive(Clone, Default)]
pub struct Fences {
    pub inside: Vec<bool>,
    open_after: Vec<bool>,
    marker: Vec<bool>,
}

/// A line's fence marker: its character and run length (``` or ~~~).
fn marker_of(line: &[u8]) -> Option<(u8, usize)> {
    let t = line.trim_ascii_start();
    let c = *t.first()?;
    if c != b'`' && c != b'~' {
        return None;
    }
    let k = t.iter().take_while(|&&x| x == c).count();
    (k >= 3).then_some((c, k))
}

impl Fences {
    pub fn scan(buf: &moon_text::Buffer) -> Self {
        let n = buf.line_count();
        let mut f = Fences {
            inside: Vec::with_capacity(n),
            open_after: Vec::with_capacity(n),
            marker: Vec::with_capacity(n),
        };
        let mut open: Option<(u8, usize)> = None;
        let mut head = Vec::new();
        for line in buf.rope().lines().take(n) {
            // The first bytes decide; no line is copied whole.
            head.clear();
            for b in line.bytes().take(64) {
                if b == b'\n' {
                    break;
                }
                head.push(b);
            }
            let m = marker_of(&head);
            // A closing fence is the fence character alone on its line.
            let full = || {
                line.to_string()
                    .trim()
                    .bytes()
                    .all(|b| Some(b) == m.map(|x| x.0))
            };
            match (open, m) {
                (None, Some(m)) => {
                    open = Some(m);
                    f.push(true, true, true);
                }
                (Some((c, k)), Some((c2, k2))) if c == c2 && k2 >= k && full() => {
                    open = None;
                    f.push(true, false, true);
                }
                (Some(_), m) => f.push(true, true, m.is_some()),
                (None, _) => f.push(false, false, false),
            }
        }
        f.inside.resize(n, false);
        f.open_after.resize(n, false);
        f.marker.resize(n, false);
        f
    }

    fn push(&mut self, inside: bool, open_after: bool, marker: bool) {
        self.inside.push(inside);
        self.open_after.push(open_after);
        self.marker.push(marker);
    }

    /// Lines `old` became `new_count` lines starting at the same line.
    /// Returns false when a fence marker is involved (scan again).
    pub fn update(
        &mut self,
        buf: &moon_text::Buffer,
        old: std::ops::Range<usize>,
        new_count: usize,
    ) -> bool {
        let end = old.end.min(self.marker.len());
        if self.marker[old.start.min(end)..end].iter().any(|m| *m) {
            return false;
        }
        let mut fresh = Vec::with_capacity(new_count);
        for l in old.start..old.start + new_count {
            if marker_of(buf.line(l).as_bytes()).is_some() {
                return false;
            }
            fresh.push(l);
        }
        let open = old.start.checked_sub(1).is_some_and(|p| self.open_after[p]);
        let n = fresh.len();
        self.inside
            .splice(old.start..end, std::iter::repeat_n(open, n));
        self.open_after
            .splice(old.start..end, std::iter::repeat_n(open, n));
        self.marker
            .splice(old.start..end, std::iter::repeat_n(false, n));
        self.inside.len() == buf.line_count()
    }
}

pub struct Speller {
    #[cfg(windows)]
    checker: windows::Win32::Globalization::ISpellChecker,
    cache: RefCell<HashMap<String, Rc<Vec<Range<usize>>>>>,
}

/// Errors the checker reports that aren't worth a squiggle: anything with a
/// digit, `_`, `/`, `@`, `\` or `.` inside (paths, handles, versions,
/// addresses), and all-capital words (acronyms like VLAN).
#[cfg(any(windows, test))]
fn worth_flagging(word: &str) -> bool {
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 2 {
        return false;
    }
    if word
        .chars()
        .any(|c| c.is_ascii_digit() || matches!(c, '_' | '/' | '@' | '\\' | '.'))
    {
        return false;
    }
    let upper = word.chars().filter(|c| c.is_uppercase()).count();
    upper != letters
}

impl Speller {
    #[cfg(windows)]
    fn new() -> Option<Self> {
        use windows::{
            core::{HSTRING, PCWSTR},
            Win32::{
                Globalization::{
                    GetUserDefaultLocaleName, ISpellCheckerFactory, SpellCheckerFactory,
                },
                System::Com::{
                    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER,
                    COINIT_APARTMENTTHREADED,
                },
            },
        };
        unsafe {
            // Already initialised on this thread is fine (GPUI does).
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let factory: ISpellCheckerFactory =
                CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let mut buf = [0u16; 85];
            let n = GetUserDefaultLocaleName(&mut buf);
            let mut langs = Vec::new();
            if n > 1 {
                langs.push(String::from_utf16_lossy(&buf[..n as usize - 1]));
            }
            langs.push("en-US".into());
            for lang in langs {
                let tag = HSTRING::from(lang.as_str());
                if factory
                    .IsSupported(PCWSTR(tag.as_ptr()))
                    .map(|b| b.as_bool())
                    .unwrap_or(false)
                {
                    if let Ok(checker) = factory.CreateSpellChecker(PCWSTR(tag.as_ptr())) {
                        return Some(Self {
                            checker,
                            cache: RefCell::new(HashMap::new()),
                        });
                    }
                }
            }
            None
        }
    }

    #[cfg(not(windows))]
    fn new() -> Option<Self> {
        None
    }

    /// Misspelled words in `text`, as byte ranges.
    pub fn misspelled(&self, text: &str) -> Rc<Vec<Range<usize>>> {
        if let Some(hit) = self.cache.borrow().get(text) {
            return hit.clone();
        }
        let found = Rc::new(self.check(text));
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= CACHE_MAX {
            cache.clear();
        }
        cache.insert(text.to_string(), found.clone());
        found
    }

    #[cfg(windows)]
    fn check(&self, text: &str) -> Vec<Range<usize>> {
        use windows::{
            core::{HSTRING, PCWSTR},
            Win32::Globalization::{ISpellingError, CORRECTIVE_ACTION_NONE},
        };
        if !text.chars().any(char::is_alphabetic) {
            return Vec::new();
        }
        // UTF-16 offsets back to bytes.
        let mut byte_at: Vec<usize> = Vec::with_capacity(text.len() + 1);
        for (i, c) in text.char_indices() {
            for _ in 0..c.len_utf16() {
                byte_at.push(i);
            }
        }
        byte_at.push(text.len());
        let wide = HSTRING::from(text);
        let mut out = Vec::new();
        unsafe {
            let Ok(errors) = self.checker.Check(PCWSTR(wide.as_ptr())) else {
                return out;
            };
            loop {
                let mut e: Option<ISpellingError> = None;
                if errors.Next(&mut e).0 != 0 {
                    break;
                }
                let Some(e) = e else { break };
                if e.CorrectiveAction().ok() == Some(CORRECTIVE_ACTION_NONE) {
                    continue;
                }
                let (Ok(start), Ok(len)) = (e.StartIndex(), e.Length()) else {
                    continue;
                };
                let (s, end) = (start as usize, (start + len) as usize);
                let (Some(&a), Some(&b)) = (byte_at.get(s), byte_at.get(end)) else {
                    continue;
                };
                if b > a && worth_flagging(&text[a..b]) {
                    out.push(a..b);
                }
            }
        }
        out
    }

    #[cfg(not(windows))]
    fn check(&self, _: &str) -> Vec<Range<usize>> {
        Vec::new()
    }

    /// Up to `n` suggestions for `word`.
    #[cfg(windows)]
    pub fn suggestions(&self, word: &str, n: usize) -> Vec<String> {
        use windows::{
            core::{HSTRING, PCWSTR, PWSTR},
            Win32::System::Com::CoTaskMemFree,
        };
        let w = HSTRING::from(word);
        let mut out = Vec::new();
        unsafe {
            let Ok(list) = self.checker.Suggest(PCWSTR(w.as_ptr())) else {
                return out;
            };
            while out.len() < n {
                let mut item = [PWSTR::null()];
                let mut got = 0u32;
                if list.Next(&mut item, Some(&mut got)).0 != 0 || got == 0 {
                    break;
                }
                if let Ok(s) = item[0].to_string() {
                    out.push(s);
                }
                CoTaskMemFree(Some(item[0].0 as *const _));
            }
        }
        out
    }

    #[cfg(not(windows))]
    pub fn suggestions(&self, _: &str, _: usize) -> Vec<String> {
        Vec::new()
    }

    /// Add `word` to your dictionary (Windows keeps it for every app).
    pub fn add(&self, word: &str) {
        #[cfg(windows)]
        unsafe {
            let w = windows::core::HSTRING::from(word);
            let _ = self.checker.Add(windows::core::PCWSTR(w.as_ptr()));
        }
        let _ = word;
        self.cache.borrow_mut().clear();
    }

    /// Stop flagging `word` until Moon quits.
    pub fn ignore(&self, word: &str) {
        #[cfg(windows)]
        unsafe {
            let w = windows::core::HSTRING::from(word);
            let _ = self.checker.Ignore(windows::core::PCWSTR(w.as_ptr()));
        }
        let _ = word;
        self.cache.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_words_are_flagged() {
        assert!(worth_flagging("recieve"));
        assert!(worth_flagging("Teh"));
        assert!(!worth_flagging("VLAN"));
        assert!(!worth_flagging("v2"));
        assert!(!worth_flagging("snake_case"));
        assert!(!worth_flagging("a/b"));
        assert!(!worth_flagging("x"));
    }

    #[test]
    fn markdown_code_links_and_tags_are_not_prose() {
        let line = "Use `cargo biuld` or [the docs](https://exmaple.com/pgae) <span>";
        let skip = not_prose(line);
        let covered = |w: &str| {
            let at = line.find(w).unwrap();
            skip.iter().any(|s| s.start <= at && at + w.len() <= s.end)
        };
        assert!(covered("biuld"));
        assert!(covered("exmaple"));
        assert!(covered("span"));
        assert!(!covered("docs"));
        let buf = moon_text::Buffer::new("a\n```rust\nfn x\n```\nb\n~~~~\nc\n~~~\nd\n~~~~");
        assert_eq!(
            Fences::scan(&buf).inside,
            vec![false, true, true, true, false, true, true, true, true, true]
        );
    }

    #[test]
    fn fences_follow_edits_like_a_fresh_scan() {
        use moon_text::Buffer;
        let before = "a\n```\ncode\n```\nb\nc";
        let mut f = Fences::scan(&Buffer::new(before));
        // Line 2 ("code") becomes two lines: still inside the fence.
        let after = "a\n```\ncode\nmore\n```\nb\nc";
        let buf = Buffer::new(after);
        assert!(f.update(&buf, 2..3, 2));
        assert_eq!(f.inside, Fences::scan(&buf).inside);
        // Line 5 ("b") becomes two prose lines.
        let after2 = "a\n```\ncode\nmore\n```\nb1\nb2\nc";
        let buf2 = Buffer::new(after2);
        assert!(f.update(&buf2, 5..6, 2));
        assert_eq!(f.inside, Fences::scan(&buf2).inside);
        // Typing a fence marker asks for a fresh scan.
        let after3 = "a\n```\ncode\nmore\n```\n```\nb2\nc";
        assert!(!f.update(&Buffer::new(after3), 5..6, 1));
    }

    #[cfg(windows)]
    #[test]
    fn finds_a_misspelling_where_a_checker_exists() {
        // Machines without an English checker have nothing to say.
        let Some(found) = with(|s| s.misspelled("This sentense has one mistake.")) else {
            return;
        };
        let text = "This sentense has one mistake.";
        let words: Vec<&str> = found.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(words, vec!["sentense"]);
        let fix = with(|s| s.suggestions("sentense", 3)).unwrap_or_default();
        assert!(fix.iter().any(|w| w == "sentence"), "{fix:?}");
    }
}
