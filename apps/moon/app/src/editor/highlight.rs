//! Syntax colour for the code view, from tree-sitter.
//!
//! HTML gets its `<script>` and `<style>` bodies highlighted as JavaScript
//! and CSS; Markdown gets its inline syntax and its fenced HTML, CSS and
//! JavaScript blocks. Colours come from the theme's terminal palette, so
//! every theme (imported Ghostty, iTerm2 and Alacritty ones too) colours
//! code with no per-theme work.
//!
//! Parsing reads the rope's chunks in place: no copy of the document.
//! Small documents parse on the spot; big ones parse off the UI thread and
//! the last tree (edited to match) stands in meanwhile.

use crate::files::Kind;
use gpui::{FontStyle, FontWeight, Hsla};
use moon_text::Change;
use ropey::Rope;
use std::{ops::Range, sync::OnceLock};
use streaming_iterator::StreamingIterator;
use tree_sitter::{
    InputEdit, Language, Node, Parser, Point, Query, QueryCursor, Range as TsRange, Tree,
};
use tree_sitter_md::{MarkdownParser, MarkdownTree};
use univrs_ui::{hsla, Palette};

/// How one span of code is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub color: Hsla,
    pub weight: Option<FontWeight>,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

impl Style {
    fn plain(color: Hsla) -> Self {
        Self {
            color,
            weight: None,
            italic: false,
            underline: false,
            strike: false,
        }
    }

    pub fn font_style(&self) -> FontStyle {
        if self.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        }
    }
}

/// What a capture name means, independent of colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Type,
    Constant,
    Element,
    Attribute,
    Property,
    Punct,
    Operator,
    Variable,
    Heading,
    Emphasis,
    Strong,
    Literal,
    Uri,
    Reference,
    Marker,
    Escape,
    Strike,
    None,
}

fn tag_for(name: &str) -> Tag {
    let head = name.split('.').next().unwrap_or(name);
    match name {
        "text.title" => return Tag::Heading,
        "text.emphasis" => return Tag::Emphasis,
        "text.strong" => return Tag::Strong,
        "text.literal" => return Tag::Literal,
        "text.uri" => return Tag::Uri,
        "text.reference" => return Tag::Reference,
        "text.strike" | "text.strikethrough" => return Tag::Strike,
        "punctuation.special" => return Tag::Marker,
        "string.escape" => return Tag::Escape,
        "none" => return Tag::None,
        "tag.error" => return Tag::Element,
        _ => {}
    }
    match head {
        "keyword" | "conditional" | "repeat" | "include" | "exception" => Tag::Keyword,
        "string" | "character" => Tag::String,
        "number" | "float" | "boolean" => Tag::Number,
        "comment" => Tag::Comment,
        "function" | "method" | "constructor" => Tag::Function,
        "type" => Tag::Type,
        "constant" => Tag::Constant,
        "tag" => Tag::Element,
        "attribute" => Tag::Attribute,
        "property" => Tag::Property,
        "punctuation" | "delimiter" => Tag::Punct,
        "operator" => Tag::Operator,
        "variable" | "parameter" | "label" => Tag::Variable,
        "embedded" | "text" => Tag::None,
        _ => Tag::None,
    }
}

/// The colour for a tag in this palette.
pub fn style_for(tag: Tag, p: &Palette) -> Option<Style> {
    let a = |i: usize| hsla(p.ansi[i]);
    let fg = hsla(p.term_fg);
    Some(match tag {
        Tag::Keyword => Style::plain(a(5)),
        Tag::String => Style::plain(a(2)),
        Tag::Number | Tag::Constant => Style::plain(a(3)),
        Tag::Comment => Style {
            italic: true,
            ..Style::plain(p.fg_dim)
        },
        Tag::Function => Style::plain(a(4)),
        Tag::Type => Style::plain(a(3)),
        Tag::Element => Style::plain(a(1)),
        Tag::Attribute => Style::plain(a(3)),
        Tag::Property => Style::plain(a(6)),
        Tag::Punct | Tag::Operator => Style::plain(p.fg_muted),
        Tag::Variable => Style::plain(fg),
        Tag::Heading => Style {
            weight: Some(FontWeight::BOLD),
            ..Style::plain(p.accent)
        },
        Tag::Emphasis => Style {
            italic: true,
            ..Style::plain(fg)
        },
        Tag::Strong => Style {
            weight: Some(FontWeight::BOLD),
            ..Style::plain(fg)
        },
        Tag::Literal => Style::plain(a(2)),
        Tag::Uri => Style {
            underline: true,
            ..Style::plain(a(4))
        },
        Tag::Reference => Style::plain(a(6)),
        Tag::Marker => Style::plain(p.accent),
        Tag::Escape => Style::plain(a(6)),
        Tag::Strike => Style {
            strike: true,
            ..Style::plain(p.fg_dim)
        },
        Tag::None => return None,
    })
}

struct Lang {
    language: Language,
    query: Query,
    tags: Vec<Tag>,
}

impl Lang {
    fn new(language: Language, source: &str) -> Self {
        let query = Query::new(&language, source).unwrap_or_else(|e| {
            eprintln!("moon: highlight query failed to load: {e}");
            Query::new(&language, "").expect("empty query")
        });
        let tags = query.capture_names().iter().map(|n| tag_for(n)).collect();
        Self {
            language,
            query,
            tags,
        }
    }
}

fn html() -> &'static Lang {
    static L: OnceLock<Lang> = OnceLock::new();
    L.get_or_init(|| {
        Lang::new(
            tree_sitter_html::LANGUAGE.into(),
            tree_sitter_html::HIGHLIGHTS_QUERY,
        )
    })
}

fn css() -> &'static Lang {
    static L: OnceLock<Lang> = OnceLock::new();
    L.get_or_init(|| {
        Lang::new(
            tree_sitter_css::LANGUAGE.into(),
            tree_sitter_css::HIGHLIGHTS_QUERY,
        )
    })
}

fn js() -> &'static Lang {
    static L: OnceLock<Lang> = OnceLock::new();
    L.get_or_init(|| {
        Lang::new(
            tree_sitter_javascript::LANGUAGE.into(),
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        )
    })
}

fn md_block() -> &'static Lang {
    static L: OnceLock<Lang> = OnceLock::new();
    L.get_or_init(|| {
        Lang::new(
            tree_sitter_md::LANGUAGE.into(),
            tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
        )
    })
}

fn md_inline() -> &'static Lang {
    static L: OnceLock<Lang> = OnceLock::new();
    L.get_or_init(|| {
        Lang::new(
            tree_sitter_md::INLINE_LANGUAGE.into(),
            tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
        )
    })
}

/// Embedded code inside a document: which language, over which ranges.
#[derive(Clone)]
pub struct Injection {
    lang: InjectedLang,
    tree: Tree,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum InjectedLang {
    Html,
    Css,
    Js,
}

impl InjectedLang {
    fn lang(self) -> &'static Lang {
        match self {
            InjectedLang::Html => html(),
            InjectedLang::Css => css(),
            InjectedLang::Js => js(),
        }
    }

    fn from_info(info: &str) -> Option<Self> {
        match info.trim().to_ascii_lowercase().as_str() {
            "html" | "htm" | "xml" | "svg" => Some(InjectedLang::Html),
            "css" => Some(InjectedLang::Css),
            "js" | "javascript" | "mjs" | "jsx" | "json" | "ts" | "typescript" => {
                Some(InjectedLang::Js)
            }
            _ => None,
        }
    }
}

/// A parsed document.
#[derive(Clone)]
pub enum Parsed {
    Html(Tree, Vec<Injection>),
    Markdown(Box<MarkdownTree>, Vec<Injection>),
}

/// The syntax state of one document.
pub struct Syntax {
    kind: Kind,
    parsed: Option<Parsed>,
    /// Edits since the parse now running began (re-applied when it lands).
    pending: Vec<InputEdit>,
    running: bool,
    /// The document version the current tree matches.
    pub version: u64,
}

/// Documents this big parse off the UI thread.
const BACKGROUND_BYTES: usize = 384 * 1024;

impl Syntax {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            parsed: None,
            pending: Vec::new(),
            running: false,
            version: u64::MAX,
        }
    }

    pub fn set_kind(&mut self, kind: Kind) {
        if kind != self.kind {
            *self = Syntax::new(kind);
        }
    }

    /// Whether parsing should happen off the UI thread for this size.
    pub fn background(len: usize) -> bool {
        len > BACKGROUND_BYTES
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Forget the tree (the document is too big to colour).
    pub fn clear(&mut self) {
        self.parsed = None;
        self.pending.clear();
        self.running = false;
    }

    /// Keep the old tree's positions in step with edits.
    pub fn apply_changes(&mut self, changes: &[Change]) {
        let edits: Vec<InputEdit> = changes.iter().map(input_edit).collect();
        if self.running {
            self.pending.extend(edits.iter().copied());
        }
        if let Some(p) = &mut self.parsed {
            for e in &edits {
                match p {
                    Parsed::Html(t, inj) => {
                        t.edit(e);
                        inj.iter_mut().for_each(|i| i.tree.edit(e));
                    }
                    Parsed::Markdown(t, inj) => {
                        t.edit(e);
                        inj.iter_mut().for_each(|i| i.tree.edit(e));
                    }
                }
            }
        }
    }

    /// What a parse needs, to run anywhere.
    pub fn job(&mut self, rope: Rope) -> Option<ParseJob> {
        if self.kind == Kind::Text {
            return None;
        }
        self.running = true;
        self.pending.clear();
        Some(ParseJob {
            kind: self.kind,
            rope,
            old: self.parsed.clone(),
        })
    }

    /// A parse finished.
    pub fn land(&mut self, mut parsed: Parsed, version: u64) {
        self.running = false;
        for e in self.pending.drain(..) {
            match &mut parsed {
                Parsed::Html(t, inj) => {
                    t.edit(&e);
                    inj.iter_mut().for_each(|i| i.tree.edit(&e));
                }
                Parsed::Markdown(t, inj) => {
                    t.edit(&e);
                    inj.iter_mut().for_each(|i| i.tree.edit(&e));
                }
            }
        }
        self.parsed = Some(parsed);
        self.version = version;
    }

    pub fn failed(&mut self) {
        self.running = false;
    }

    /// Styled spans covering `range`, sorted and non-overlapping.
    pub fn spans(
        &self,
        rope: &Rope,
        range: Range<usize>,
        p: &Palette,
    ) -> Vec<(Range<usize>, Style)> {
        let mut out = Spans::default();
        let Some(parsed) = &self.parsed else {
            return Vec::new();
        };
        match parsed {
            Parsed::Html(tree, inj) => {
                capture(html(), tree.root_node(), rope, &range, p, &mut out);
                for i in inj {
                    capture(i.lang.lang(), i.tree.root_node(), rope, &range, p, &mut out);
                }
            }
            Parsed::Markdown(tree, inj) => {
                capture(
                    md_block(),
                    tree.block_tree().root_node(),
                    rope,
                    &range,
                    p,
                    &mut out,
                );
                for t in tree.inline_trees() {
                    let r = t.root_node().byte_range();
                    if r.end < range.start || r.start > range.end {
                        continue;
                    }
                    capture(md_inline(), t.root_node(), rope, &range, p, &mut out);
                }
                for i in inj {
                    capture(i.lang.lang(), i.tree.root_node(), rope, &range, p, &mut out);
                }
            }
        }
        out.0
    }
}

/// A parse to run, possibly on another thread.
pub struct ParseJob {
    kind: Kind,
    rope: Rope,
    old: Option<Parsed>,
}

impl ParseJob {
    pub fn run(self) -> Option<Parsed> {
        let rope = &self.rope;
        let mut read = |byte: usize, _: Point| -> &[u8] {
            if byte >= rope.len_bytes() {
                return &[];
            }
            let (chunk, start, _, _) = rope.chunk_at_byte(byte);
            &chunk.as_bytes()[byte - start..]
        };
        match self.kind {
            Kind::Html => {
                let mut parser = Parser::new();
                parser.set_language(&html().language).ok()?;
                let old = match &self.old {
                    Some(Parsed::Html(t, _)) => Some(t),
                    _ => None,
                };
                let tree = parser.parse_with_options(&mut read, old, None)?;
                let inj = html_injections(&tree, rope);
                Some(Parsed::Html(tree, inj))
            }
            Kind::Markdown => {
                let mut parser = MarkdownParser::default();
                let old = match &self.old {
                    Some(Parsed::Markdown(t, _)) => Some(t.as_ref()),
                    _ => None,
                };
                let tree = parser.parse_with_options(&mut read, old, Default::default())?;
                let inj = md_injections(&tree, rope);
                Some(Parsed::Markdown(Box::new(tree), inj))
            }
            Kind::Text => None,
        }
    }
}

fn input_edit(c: &Change) -> InputEdit {
    let pt = |(row, column): (usize, usize)| Point { row, column };
    InputEdit {
        start_byte: c.start,
        old_end_byte: c.old_end,
        new_end_byte: c.new_end,
        start_position: pt(c.start_point),
        old_end_position: pt(c.old_end_point),
        new_end_position: pt(c.new_end_point),
    }
}

fn ts_range(n: Node<'_>) -> TsRange {
    n.range()
}

/// Parse `ranges` of the document as `lang`.
fn parse_ranges(lang: InjectedLang, ranges: &[TsRange], rope: &Rope) -> Option<Injection> {
    if ranges.is_empty() {
        return None;
    }
    let mut parser = Parser::new();
    parser.set_language(&lang.lang().language).ok()?;
    parser.set_included_ranges(ranges).ok()?;
    let mut read = |byte: usize, _: Point| -> &[u8] {
        if byte >= rope.len_bytes() {
            return &[];
        }
        let (chunk, start, _, _) = rope.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - start..]
    };
    let tree = parser.parse_with_options(&mut read, None, None)?;
    Some(Injection { lang, tree })
}

fn html_injections(tree: &Tree, rope: &Rope) -> Vec<Injection> {
    let mut js_ranges = Vec::new();
    let mut css_ranges = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "script_element" | "style_element" => {
                let mut c = n.walk();
                for child in n.children(&mut c) {
                    if child.kind() == "raw_text" {
                        if n.kind() == "script_element" {
                            js_ranges.push(ts_range(child));
                        } else {
                            css_ranges.push(ts_range(child));
                        }
                    }
                }
            }
            _ => {
                let mut c = n.walk();
                stack.extend(n.children(&mut c));
            }
        }
    }
    [
        parse_ranges(InjectedLang::Js, &js_ranges, rope),
        parse_ranges(InjectedLang::Css, &css_ranges, rope),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn md_injections(tree: &MarkdownTree, rope: &Rope) -> Vec<Injection> {
    let mut by_lang: Vec<(InjectedLang, Vec<TsRange>)> = Vec::new();
    let mut stack = vec![tree.block_tree().root_node()];
    while let Some(n) = stack.pop() {
        if n.kind() == "fenced_code_block" {
            let mut lang = None;
            let mut content = None;
            let mut c = n.walk();
            for child in n.children(&mut c) {
                match child.kind() {
                    "info_string" => {
                        let r = child.byte_range();
                        let info = rope.byte_slice(r.start..r.end).to_string();
                        lang = info
                            .split_whitespace()
                            .next()
                            .and_then(InjectedLang::from_info);
                    }
                    "code_fence_content" => content = Some(ts_range(child)),
                    _ => {}
                }
            }
            if let (Some(l), Some(r)) = (lang, content) {
                match by_lang.iter_mut().find(|(x, _)| *x == l) {
                    Some((_, v)) => v.push(r),
                    None => by_lang.push((l, vec![r])),
                }
            }
            continue;
        }
        let mut c = n.walk();
        stack.extend(n.children(&mut c));
    }
    for (_, v) in by_lang.iter_mut() {
        v.sort_by_key(|r| r.start_byte);
    }
    by_lang
        .into_iter()
        .filter_map(|(l, r)| parse_ranges(l, &r, rope))
        .collect()
}

/// Run `lang`'s query over `node` within `range`, laying captures over `out`.
fn capture(
    lang: &Lang,
    node: Node<'_>,
    rope: &Rope,
    range: &Range<usize>,
    p: &Palette,
    out: &mut Spans,
) {
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(range.clone());
    let text = |n: Node<'_>| {
        let r = n.byte_range();
        let end = r.end.min(rope.len_bytes());
        let start = r.start.min(end);
        rope.byte_slice(start..end).chunks().map(|c| c.as_bytes())
    };
    let mut caps = cursor.captures(&lang.query, node, text);
    while let Some((m, ix)) = caps.next() {
        let c = m.captures()[*ix];
        let tag = lang.tags[c.index as usize];
        let r = c.node.byte_range();
        let r = r.start.max(range.start)..r.end.min(range.end);
        if r.is_empty() {
            continue;
        }
        match style_for(tag, p) {
            Some(s) => out.lay(r, s),
            // `@none` clears what an outer capture painted (code content).
            None if tag == Tag::None => out.clear(r),
            None => {}
        }
    }
}

/// Sorted, non-overlapping styled spans. A later span laid over an earlier
/// one wins where they overlap (inner captures come later).
#[derive(Default)]
struct Spans(Vec<(Range<usize>, Style)>);

impl Spans {
    fn clear(&mut self, r: Range<usize>) {
        let mut out = Vec::with_capacity(self.0.len() + 2);
        for (sr, s) in self.0.drain(..) {
            if sr.end <= r.start || sr.start >= r.end {
                out.push((sr, s));
                continue;
            }
            if sr.start < r.start {
                out.push((sr.start..r.start, s));
            }
            if sr.end > r.end {
                out.push((r.end..sr.end, s));
            }
        }
        self.0 = out;
    }

    fn lay(&mut self, r: Range<usize>, s: Style) {
        self.clear(r.clone());
        let at = self.0.partition_point(|(sr, _)| sr.start < r.start);
        self.0.insert(at, (r, s));
    }
}

/// Colour a standalone snippet (a fenced code block in rendered Markdown).
/// Unknown languages come back plain.
pub fn highlight_snippet(lang: &str, text: &str, p: &Palette) -> Vec<(Range<usize>, Style)> {
    let rope = Rope::from_str(text);
    let all = 0..text.len();
    let kind = match lang.trim().to_ascii_lowercase().as_str() {
        "md" | "markdown" => Some(Kind::Markdown),
        "html" | "htm" | "xml" | "svg" => Some(Kind::Html),
        _ => None,
    };
    if let Some(kind) = kind {
        let mut s = Syntax::new(kind);
        if let Some(parsed) = s.job(rope.clone()).and_then(|j| j.run()) {
            s.land(parsed, 0);
            return s.spans(&rope, all, p);
        }
        return Vec::new();
    }
    let Some(l) = InjectedLang::from_info(lang) else {
        return Vec::new();
    };
    let mut parser = Parser::new();
    if parser.set_language(&l.lang().language).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(text, None) else {
        return Vec::new();
    };
    let mut out = Spans::default();
    capture(l.lang(), tree.root_node(), &rope, &all, p, &mut out);
    out.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        Palette::from_theme(&univrs_core::theme::builtin()[0], 1.0)
    }

    fn spans_for(kind: Kind, text: &str) -> Vec<(String, Tag)> {
        let mut s = Syntax::new(kind);
        let rope = Rope::from_str(text);
        let job = s.job(rope.clone()).unwrap();
        let parsed = job.run().unwrap();
        s.land(parsed, 1);
        let p = palette();
        let tags = [
            Tag::Keyword,
            Tag::String,
            Tag::Element,
            Tag::Attribute,
            Tag::Heading,
            Tag::Strong,
            Tag::Emphasis,
            Tag::Literal,
            Tag::Property,
            Tag::Marker,
            Tag::Comment,
        ];
        s.spans(&rope, 0..text.len(), &p)
            .into_iter()
            .map(|(r, st)| {
                let tag = tags
                    .iter()
                    .copied()
                    .find(|t| style_for(*t, &p) == Some(st))
                    .unwrap_or(Tag::None);
                (text[r].to_string(), tag)
            })
            .collect()
    }

    #[test]
    fn html_with_script_and_style() {
        let got = spans_for(
            Kind::Html,
            "<p class=\"a\">x</p><script>const y = 'z';</script><style>p { color: red }</style>",
        );
        assert!(got.contains(&("p".into(), Tag::Element)), "{got:?}");
        assert!(got.contains(&("class".into(), Tag::Attribute)), "{got:?}");
        assert!(
            got.iter().any(|(t, g)| t == "const" && *g == Tag::Keyword),
            "{got:?}"
        );
        assert!(
            got.iter()
                .any(|(t, g)| t.contains("'z'") && *g == Tag::String),
            "{got:?}"
        );
        assert!(
            got.iter().any(|(t, g)| t == "color" && *g == Tag::Property),
            "{got:?}"
        );
    }

    #[test]
    fn markdown_blocks_inline_and_fences() {
        let got = spans_for(
            Kind::Markdown,
            "# Title\n\nSome **bold** and *it*.\n\n```js\nlet a = 1;\n```\n",
        );
        assert!(
            got.iter()
                .any(|(t, g)| t.contains("Title") && *g == Tag::Heading),
            "{got:?}"
        );
        assert!(
            got.iter()
                .any(|(t, g)| t.contains("bold") && *g == Tag::Strong),
            "{got:?}"
        );
        assert!(
            got.iter().any(|(t, g)| t == "let" && *g == Tag::Keyword),
            "{got:?}"
        );
    }

    #[test]
    fn edits_keep_trees_in_step() {
        let mut doc = moon_text::Document::new("<b>x</b>");
        let mut s = Syntax::new(Kind::Html);
        let job = s.job(doc.buffer().rope().clone()).unwrap();
        let parsed = job.run().unwrap();
        s.land(parsed, 0);
        doc.set_cursor(0);
        doc.insert("<i>y</i>");
        let changes = doc.take_changes();
        s.apply_changes(&changes);
        let job = s.job(doc.buffer().rope().clone()).unwrap();
        let parsed = job.run().unwrap();
        s.land(parsed, 1);
        let p = palette();
        let spans = s.spans(doc.buffer().rope(), 0..doc.len(), &p);
        assert!(spans.iter().any(|(r, _)| &doc.text()[r.clone()] == "i"));
    }
}
