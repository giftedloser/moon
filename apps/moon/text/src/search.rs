//! Find and replace.

use crate::Edit;
use regex::{Regex, RegexBuilder};
use std::ops::Range;

/// What to look for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub pattern: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
}

/// One hit, with its capture groups' text for `$1`-style replacements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub range: Range<usize>,
}

/// More matches than this are not listed (the count says "10,000+").
pub const MAX_MATCHES: usize = 10_000;

impl Query {
    pub fn new(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            ..Self::default()
        }
    }

    /// The compiled pattern, or why it doesn't compile.
    pub fn compile(&self) -> Result<Regex, String> {
        if self.pattern.is_empty() {
            return Err("empty".into());
        }
        let mut src = if self.regex {
            self.pattern.clone()
        } else {
            regex::escape(&self.pattern)
        };
        if self.whole_word {
            // \b only means "word edge" next to a word character, so wrap
            // only the ends that have one.
            let first = self.pattern.chars().next().is_some_and(is_word);
            let last = self.pattern.chars().last().is_some_and(is_word);
            src = format!(
                "{}(?:{src}){}",
                if first || self.regex { r"\b" } else { "" },
                if last || self.regex { r"\b" } else { "" }
            );
        }
        RegexBuilder::new(&src)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .size_limit(1 << 24)
            .build()
            .map_err(|e| match e {
                regex::Error::Syntax(s) => s.lines().last().unwrap_or("invalid pattern").into(),
                other => other.to_string(),
            })
    }

    /// Every match in `text`, up to [`MAX_MATCHES`]. Empty matches are
    /// skipped: they can't be seen or replaced sensibly.
    pub fn find_all(&self, text: &str) -> Result<Vec<Match>, String> {
        let re = self.compile()?;
        Ok(re
            .find_iter(text)
            .filter(|m| !m.is_empty())
            .take(MAX_MATCHES)
            .map(|m| Match { range: m.range() })
            .collect())
    }

    /// The text a match is replaced with: `$1` and `${name}` expand in a
    /// regex search; otherwise the replacement is literal.
    pub fn replacement(&self, re: &Regex, text: &str, m: &Match, with: &str) -> String {
        if !self.regex {
            return with.to_string();
        }
        match re.captures_at(text, m.range.start) {
            Some(caps) if caps.get(0).map(|c| c.range()) == Some(m.range.clone()) => {
                let mut out = String::new();
                caps.expand(with, &mut out);
                out
            }
            _ => with.to_string(),
        }
    }

    /// Edits that replace every match.
    pub fn replace_all(&self, text: &str, with: &str) -> Result<Vec<Edit>, String> {
        let re = self.compile()?;
        let matches = self.find_all(text)?;
        Ok(matches
            .iter()
            .map(|m| Edit::new(m.range.clone(), self.replacement(&re, text, m, with)))
            .collect())
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Index of the first match at or after `offset`, wrapping to the start.
pub fn next_from(matches: &[Match], offset: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(
        matches
            .iter()
            .position(|m| m.range.start >= offset)
            .unwrap_or(0),
    )
}

/// Index of the last match ending at or before `offset`, wrapping to the end.
pub fn prev_from(matches: &[Match], offset: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(
        matches
            .iter()
            .rposition(|m| m.range.end <= offset)
            .unwrap_or(matches.len() - 1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_case_and_word() {
        let t = "Cat cat concat CAT";
        let mut q = Query::new("cat");
        assert_eq!(q.find_all(t).unwrap().len(), 4);
        q.case_sensitive = true;
        assert_eq!(q.find_all(t).unwrap().len(), 2);
        q.case_sensitive = false;
        q.whole_word = true;
        assert_eq!(q.find_all(t).unwrap().len(), 3);
        let q = Query::new("a.b");
        assert_eq!(q.find_all("a.b axb").unwrap().len(), 1);
    }

    #[test]
    fn regex_replace_expands_groups() {
        let q = Query {
            pattern: r"(\w+)@(\w+)".into(),
            regex: true,
            ..Query::default()
        };
        let edits = q.replace_all("a@b c@d", "$2@$1").unwrap();
        assert_eq!(edits[0].text, "b@a");
        assert_eq!(edits[1].text, "d@c");
        assert!(Query {
            pattern: "(".into(),
            regex: true,
            ..Query::default()
        }
        .compile()
        .is_err());
    }

    #[test]
    fn wrapping_navigation() {
        let ms: Vec<Match> = [0..1, 5..6, 9..10]
            .into_iter()
            .map(|range| Match { range })
            .collect();
        assert_eq!(next_from(&ms, 6), Some(2));
        assert_eq!(next_from(&ms, 11), Some(0));
        assert_eq!(prev_from(&ms, 5), Some(0));
        assert_eq!(prev_from(&ms, 0), Some(2));
    }
}
