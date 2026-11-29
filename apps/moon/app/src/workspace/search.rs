//! Find in files: every document in your folders (and every open tab, as
//! it is now, unsaved edits included), searched off the UI thread for the
//! palette's Search mode.

use std::{
    collections::HashMap,
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
};

/// Files bigger than this are skipped (logs, dumps).
const MAX_FILE: u64 = 4 * 1024 * 1024;
/// At most this many hits are listed.
pub const MAX_HITS: usize = 500;
/// At most this many hits from one line.
const PER_LINE: usize = 4;
/// Characters of a line shown before a match.
const LEAD: usize = 24;
/// Bytes of a line shown in all.
const SHOWN: usize = 180;

/// What a search looks through.
#[derive(Default)]
pub struct Source {
    pub files: Vec<PathBuf>,
    /// Open documents' text as it is now, by path (searched instead of the
    /// file on disk).
    pub open: HashMap<PathBuf, String>,
}

/// One hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// Line in the file (from 0) and byte column of the match in it.
    pub line: usize,
    pub col: usize,
    pub len: usize,
    /// The line, trimmed to fit, and where the match is in it.
    pub preview: String,
    pub in_preview: Range<usize>,
}

/// The outcome: hits, how many documents had one, whether the list
/// stopped at [`MAX_HITS`], and why the pattern doesn't compile.
#[derive(Default)]
pub struct Found {
    pub hits: Vec<Hit>,
    pub documents: usize,
    pub capped: bool,
    pub error: Option<String>,
}

/// How to match.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Match case. Off means smart case: a capital letter in the query
    /// turns it on.
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

/// Search for `query` with `opts`.
pub fn search(src: &Source, query: &str, opts: Options) -> Found {
    let q = moon_text::Query {
        pattern: query.to_string(),
        regex: opts.regex,
        case_sensitive: opts.case || (!opts.regex && query.chars().any(char::is_uppercase)),
        whole_word: opts.word,
    };
    let re = match q.compile() {
        Ok(re) => re,
        Err(e) => {
            return Found {
                error: (e != "empty").then_some(e),
                ..Found::default()
            }
        }
    };
    let mut found = Found::default();
    let mut paths: Vec<&PathBuf> = src.files.iter().collect();
    for p in src.open.keys() {
        if !src.files.contains(p) {
            paths.push(p);
        }
    }
    'files: for path in paths {
        let text = match src.open.get(path) {
            Some(t) => std::borrow::Cow::Borrowed(t.as_str()),
            None => match read_text(path) {
                Some(t) => std::borrow::Cow::Owned(t),
                None => continue,
            },
        };
        let mut any = false;
        for (line_no, line) in text.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            for m in re.find_iter(line).filter(|m| !m.is_empty()).take(PER_LINE) {
                if found.hits.len() >= MAX_HITS {
                    found.capped = true;
                    break 'files;
                }
                any = true;
                let (preview, in_preview) = preview(line, m.range());
                found.hits.push(Hit {
                    path: path.clone(),
                    line: line_no,
                    col: m.start(),
                    len: m.len(),
                    preview,
                    in_preview,
                });
            }
        }
        if any {
            found.documents += 1;
        }
    }
    found
}

/// A file's text, or None for one too big, unreadable or binary.
fn read_text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE || cloud_only(&meta) {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    // Decode exactly as the editor does so byte columns and encodings
    // agree for open and closed files. A NUL after decoding is binary.
    let text = moon_text::encoding::decode(&bytes).text;
    (!text.contains('\0')).then_some(text)
}

/// A cloud file not on this machine (OneDrive "files on demand"): reading
/// it would download it, so a search leaves it alone.
#[cfg(windows)]
fn cloud_only(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x0000_1000;
    const RECALL_ON_OPEN: u32 = 0x0004_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    meta.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(not(windows))]
fn cloud_only(_: &std::fs::Metadata) -> bool {
    false
}

/// The part of `line` to show for a match at `m`: leading space dropped,
/// a long line cut around the match (with `…`).
fn preview(line: &str, m: Range<usize>) -> (String, Range<usize>) {
    let trimmed_at = line.len() - line.trim_start().len();
    let mut start = trimmed_at.min(m.start);
    let mut out = String::new();
    // Too far in: start a little before the match.
    if line[start..m.start].chars().count() > LEAD {
        let mut s = m.start;
        for (n, (i, _)) in line[..m.start].char_indices().rev().enumerate() {
            s = i;
            if n + 1 >= LEAD {
                break;
            }
        }
        start = s;
        out.push('…');
    }
    let lead = out.len();
    let mut end = (start + SHOWN).max(m.end).min(line.len());
    while !line.is_char_boundary(end) {
        end += 1;
    }
    out.push_str(&line[start..end]);
    if end < line.len() {
        out.push('…');
    }
    let a = lead + (m.start - start);
    (out, a..a + m.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_trim_and_cut_around_the_match() {
        let (p, r) = preview("    hello world", 10..15);
        assert_eq!(p, "hello world");
        assert_eq!(&p[r], "world");
        let long = format!("{}needle{}", "x".repeat(100), "y".repeat(400));
        let (p, r) = preview(&long, 100..106);
        assert!(p.starts_with('…') && p.ends_with('…'));
        assert_eq!(&p[r], "needle");
        let (p, r) = preview("ünïcödé needle", 12..18);
        assert_eq!(&p[r], "needle");
    }

    #[test]
    fn searches_open_text_over_disk_and_counts_documents() {
        let dir = std::env::temp_dir().join(format!("moon-search-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.md");
        let b = dir.join("b.md");
        std::fs::write(&a, "one Moon\ntwo\nmoon three").unwrap();
        let utf16 = moon_text::encoding::encode(
            "café moon\n",
            moon_text::Encoding::Utf16Le,
            moon_text::LineEnding::Crlf,
        );
        std::fs::write(&b, utf16).unwrap();
        let mut src = Source {
            files: vec![a.clone(), b.clone()],
            ..Default::default()
        };
        let f = search(&src, "moon", Options::default());
        assert_eq!(f.hits.len(), 3);
        assert_eq!(f.documents, 2);
        assert_eq!((f.hits[1].line, f.hits[1].col), (2, 0));
        assert_eq!((f.hits[2].line, f.hits[2].col), (0, "café ".len()));
        // Smart case: a capital means exact case.
        assert_eq!(search(&src, "Moon", Options::default()).hits.len(), 1);
        // Regex and whole word.
        let re = Options {
            regex: true,
            ..Options::default()
        };
        assert_eq!(search(&src, "^moon", re).hits.len(), 1);
        let word = Options {
            word: true,
            ..Options::default()
        };
        assert_eq!(search(&src, "moo", word).hits.len(), 0);
        assert!(search(&src, "(", re).error.is_some());
        // An open document is searched as it is now.
        src.open.insert(b.clone(), "moon moon".into());
        assert_eq!(search(&src, "moon", Options::default()).hits.len(), 4);
        let _ = std::fs::remove_file(&a);
        let _ = std::fs::remove_file(&b);
        let _ = std::fs::remove_dir(&dir);
    }
}
