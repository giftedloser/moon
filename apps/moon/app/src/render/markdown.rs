//! Markdown to a list of blocks Moon draws natively. GitHub-flavoured:
//! tables, task lists, footnotes, strikethrough, autolinks, heading anchors
//! and YAML front matter. Every block keeps the source lines it came from,
//! so the split view can scroll code and render together and a click on a
//! task box can tick it in the source.
//!
//! Raw HTML is never run here: block HTML shows as quiet code and inline
//! tags are dropped (a `<br>` becomes a line break).

use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, HeadingLevel, MetadataBlockKind, Options, Parser, Tag, TagEnd,
};
use std::ops::Range;

/// Inline style flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
}

/// Text with styled ranges, links and images.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    /// Sorted, non-overlapping.
    pub marks: Vec<(Range<usize>, Marks)>,
    pub links: Vec<(Range<usize>, String)>,
    pub images: Vec<Image>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub url: String,
    pub alt: String,
}

impl Inline {
    fn push(&mut self, s: &str, m: Marks) {
        if s.is_empty() {
            return;
        }
        let a = self.text.len();
        self.text.push_str(s);
        let b = self.text.len();
        if m != Marks::default() {
            match self.marks.last_mut() {
                Some((r, last)) if r.end == a && *last == m => r.end = b,
                _ => self.marks.push((a..b, m)),
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.images.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Some(checked) for a task item, with the source line of its box.
    pub task: Option<(bool, usize)>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BlockKind {
    Heading {
        level: u8,
        text: Inline,
        anchor: String,
    },
    Paragraph(Inline),
    Code {
        lang: String,
        text: String,
    },
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Item>,
    },
    Table {
        aligns: Vec<Alignment>,
        head: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
    },
    Rule,
    Html(String),
    FrontMatter(Vec<(String, String)>),
    Footnote {
        label: String,
        blocks: Vec<Block>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub kind: BlockKind,
    /// Source lines this block spans (0-based, end exclusive).
    pub lines: Range<usize>,
}

impl Block {
    /// The block's readable text. Only the tests read it today.
    #[cfg(test)]
    pub fn plain(&self) -> String {
        match &self.kind {
            BlockKind::Heading { text, .. } | BlockKind::Paragraph(text) => text.text.clone(),
            BlockKind::Code { text, .. } | BlockKind::Html(text) => text.clone(),
            BlockKind::Quote(b) | BlockKind::Footnote { blocks: b, .. } => {
                b.iter().map(Block::plain).collect::<Vec<_>>().join("\n")
            }
            BlockKind::List { items, .. } => items
                .iter()
                .map(|i| {
                    i.blocks
                        .iter()
                        .map(Block::plain)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .collect::<Vec<_>>()
                .join("\n"),
            BlockKind::Table { head, rows, .. } => std::iter::once(head)
                .chain(rows.iter())
                .map(|r| {
                    r.iter()
                        .map(|c| c.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\t")
                })
                .collect::<Vec<_>>()
                .join("\n"),
            BlockKind::Rule => String::new(),
            BlockKind::FrontMatter(kv) => kv
                .iter()
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

/// A heading, for the outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub line: usize,
    pub anchor: String,
}

pub fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_GFM
}

/// Line starts of `text`, for turning byte offsets into lines.
struct Lines(Vec<usize>);

impl Lines {
    fn new(text: &str) -> Self {
        let mut v = vec![0];
        v.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Lines(v)
    }
    fn of(&self, off: usize) -> usize {
        self.0.partition_point(|&s| s <= off).saturating_sub(1)
    }
    fn range(&self, r: &Range<usize>) -> Range<usize> {
        let a = self.of(r.start);
        let b = self.of(r.end.saturating_sub(1).max(r.start));
        a..b + 1
    }
}

/// GitHub-style anchor for a heading: lower case, spaces to dashes,
/// punctuation dropped.
pub fn anchor(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                Some(c)
            } else if c.is_whitespace() {
                Some('-')
            } else {
                None
            }
        })
        .collect()
}

/// Parse a document into blocks.
pub fn parse(src: &str) -> Vec<Block> {
    let lines = Lines::new(src);
    let mut events = Parser::new_ext(src, options())
        .into_offset_iter()
        .peekable();
    let mut out = Vec::new();
    let mut anchors: Vec<String> = Vec::new();
    while let Some((ev, range)) = events.next() {
        if let Some(b) = block(ev, range, &mut events, src, &lines, &mut anchors) {
            out.push(b);
        }
    }
    out
}

type Events<'a> = std::iter::Peekable<pulldown_cmark::OffsetIter<'a>>;

fn block(
    ev: Event<'_>,
    range: Range<usize>,
    events: &mut Events<'_>,
    src: &str,
    lines: &Lines,
    anchors: &mut Vec<String>,
) -> Option<Block> {
    let line_range = lines.range(&range);
    let kind = match ev {
        Event::Start(Tag::Heading { level, id, .. }) => {
            let text = inline(events, TagEnd::Heading(level));
            let base = id
                .map(|s| s.to_string())
                .unwrap_or_else(|| anchor(&text.text));
            // Repeated headings get -1, -2 like GitHub.
            let mut a = base.clone();
            let mut n = 1;
            while anchors.contains(&a) {
                a = format!("{base}-{n}");
                n += 1;
            }
            anchors.push(a.clone());
            BlockKind::Heading {
                level: level_num(level),
                text,
                anchor: a,
            }
        }
        Event::Start(Tag::Paragraph) => {
            let text = inline(events, TagEnd::Paragraph);
            if text.is_empty() {
                return None;
            }
            BlockKind::Paragraph(text)
        }
        Event::Start(Tag::CodeBlock(kind)) => {
            let lang = match kind {
                CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or("").to_string(),
                CodeBlockKind::Indented => String::new(),
            };
            let mut text = String::new();
            for (e, _) in events.by_ref() {
                match e {
                    Event::Text(t) => text.push_str(&t),
                    Event::End(TagEnd::CodeBlock) => break,
                    _ => {}
                }
            }
            if text.ends_with('\n') {
                text.pop();
            }
            BlockKind::Code { lang, text }
        }
        Event::Start(Tag::BlockQuote(_)) => {
            let mut blocks = Vec::new();
            while let Some((e, r)) = events.next() {
                if matches!(e, Event::End(TagEnd::BlockQuote(_))) {
                    break;
                }
                if let Some(b) = block(e, r, events, src, lines, anchors) {
                    blocks.push(b);
                }
            }
            BlockKind::Quote(blocks)
        }
        Event::Start(Tag::List(start)) => {
            let mut items = Vec::new();
            while let Some((e, r)) = events.next() {
                match e {
                    Event::End(TagEnd::List(_)) => break,
                    Event::Start(Tag::Item) => items.push(item(events, r, src, lines, anchors)),
                    _ => {}
                }
            }
            BlockKind::List { start, items }
        }
        Event::Start(Tag::Table(aligns)) => {
            let mut head = Vec::new();
            let mut rows: Vec<Vec<Inline>> = Vec::new();
            let mut in_head = false;
            while let Some((e, _)) = events.next() {
                match e {
                    Event::End(TagEnd::Table) => break,
                    Event::Start(Tag::TableHead) => in_head = true,
                    Event::End(TagEnd::TableHead) => in_head = false,
                    Event::Start(Tag::TableRow) => rows.push(Vec::new()),
                    Event::Start(Tag::TableCell) => {
                        let cell = inline(events, TagEnd::TableCell);
                        if in_head {
                            head.push(cell);
                        } else if let Some(r) = rows.last_mut() {
                            r.push(cell);
                        }
                    }
                    _ => {}
                }
            }
            BlockKind::Table { aligns, head, rows }
        }
        Event::Rule => BlockKind::Rule,
        Event::Start(Tag::HtmlBlock) => {
            let mut text = String::new();
            for (e, _) in events.by_ref() {
                match e {
                    Event::Html(t) | Event::Text(t) => text.push_str(&t),
                    Event::End(TagEnd::HtmlBlock) => break,
                    _ => {}
                }
            }
            let t = text.trim();
            // Comments are for the source, not the reader.
            if t.is_empty() || (t.starts_with("<!--") && t.ends_with("-->")) {
                return None;
            }
            BlockKind::Html(t.to_string())
        }
        Event::Start(Tag::MetadataBlock(MetadataBlockKind::YamlStyle)) => {
            let mut text = String::new();
            for (e, _) in events.by_ref() {
                match e {
                    Event::Text(t) => text.push_str(&t),
                    Event::End(TagEnd::MetadataBlock(_)) => break,
                    _ => {}
                }
            }
            let kv = text
                .lines()
                .filter_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    let v = v.trim().trim_matches('"').trim_matches('\'');
                    (!k.trim().is_empty() && !k.starts_with(' '))
                        .then(|| (k.trim().to_string(), v.to_string()))
                })
                .collect::<Vec<_>>();
            if kv.is_empty() {
                return None;
            }
            BlockKind::FrontMatter(kv)
        }
        Event::Start(Tag::FootnoteDefinition(label)) => {
            let mut blocks = Vec::new();
            while let Some((e, r)) = events.next() {
                if matches!(e, Event::End(TagEnd::FootnoteDefinition)) {
                    break;
                }
                if let Some(b) = block(e, r, events, src, lines, anchors) {
                    blocks.push(b);
                }
            }
            BlockKind::Footnote {
                label: label.to_string(),
                blocks,
            }
        }
        // Loose inline content outside a paragraph (tight list items).
        Event::Text(t) => {
            let mut i = Inline::default();
            i.push(&t, Marks::default());
            BlockKind::Paragraph(i)
        }
        _ => return None,
    };
    Some(Block {
        kind,
        lines: line_range,
    })
}

fn item(
    events: &mut Events<'_>,
    range: Range<usize>,
    src: &str,
    lines: &Lines,
    anchors: &mut Vec<String>,
) -> Item {
    let mut task = None;
    let mut blocks = Vec::new();
    // Tight items put their text straight in the item: gather it into one
    // paragraph instead of a block per text event.
    let mut loose: Option<(Inline, Range<usize>)> = None;
    let flush = |loose: &mut Option<(Inline, Range<usize>)>, blocks: &mut Vec<Block>| {
        if let Some((i, r)) = loose.take() {
            if !i.is_empty() {
                blocks.push(Block {
                    kind: BlockKind::Paragraph(i),
                    lines: lines.range(&r),
                });
            }
        }
    };
    let mut marks = Marks::default();
    let mut link: Option<(usize, String)> = None;
    while let Some((e, r)) = events.next() {
        match e {
            Event::End(TagEnd::Item) => break,
            Event::TaskListMarker(done) => task = Some((done, lines.of(r.start))),
            Event::Text(_)
            | Event::Code(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::Html(_)
            | Event::InlineHtml(_)
            | Event::FootnoteReference(_)
            | Event::Start(Tag::Emphasis)
            | Event::Start(Tag::Strong)
            | Event::Start(Tag::Strikethrough)
            | Event::Start(Tag::Link { .. })
            | Event::Start(Tag::Image { .. })
            | Event::End(TagEnd::Emphasis)
            | Event::End(TagEnd::Strong)
            | Event::End(TagEnd::Strikethrough)
            | Event::End(TagEnd::Link) => {
                let (i, lr) = loose.get_or_insert_with(|| (Inline::default(), r.clone()));
                lr.end = lr.end.max(r.end);
                inline_event(e, i, &mut marks, &mut link, events);
            }
            other => {
                flush(&mut loose, &mut blocks);
                if let Some(b) = block(other, r, events, src, lines, anchors) {
                    blocks.push(b);
                }
            }
        }
    }
    flush(&mut loose, &mut blocks);
    let _ = range;
    Item { task, blocks }
}

fn level_num(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Collect inline events until `end`.
fn inline(events: &mut Events<'_>, end: TagEnd) -> Inline {
    let mut out = Inline::default();
    let mut marks = Marks::default();
    let mut link: Option<(usize, String)> = None;
    while let Some((e, _)) = events.next() {
        if matches!(&e, Event::End(t) if *t == end) {
            break;
        }
        inline_event(e, &mut out, &mut marks, &mut link, events);
    }
    out
}

fn inline_event(
    e: Event<'_>,
    out: &mut Inline,
    marks: &mut Marks,
    link: &mut Option<(usize, String)>,
    events: &mut Events<'_>,
) {
    match e {
        Event::Text(t) => out.push(&t, *marks),
        Event::Code(t) => out.push(
            &t,
            Marks {
                code: true,
                ..*marks
            },
        ),
        Event::SoftBreak => out.push(" ", *marks),
        Event::HardBreak => out.push("\n", *marks),
        Event::InlineHtml(h) | Event::Html(h) => {
            let tag = h.trim().to_ascii_lowercase();
            if tag.starts_with("<br") {
                out.push("\n", *marks);
            }
        }
        Event::FootnoteReference(label) => out.push(
            &format!("[{label}]"),
            Marks {
                link: true,
                ..*marks
            },
        ),
        Event::Start(Tag::Emphasis) => marks.italic = true,
        Event::End(TagEnd::Emphasis) => marks.italic = false,
        Event::Start(Tag::Strong) => marks.bold = true,
        Event::End(TagEnd::Strong) => marks.bold = false,
        Event::Start(Tag::Strikethrough) => marks.strike = true,
        Event::End(TagEnd::Strikethrough) => marks.strike = false,
        Event::Start(Tag::Link { dest_url, .. }) => {
            marks.link = true;
            *link = Some((out.text.len(), dest_url.to_string()));
        }
        Event::End(TagEnd::Link) => {
            marks.link = false;
            if let Some((start, url)) = link.take() {
                if out.text.len() > start {
                    out.links.push((start..out.text.len(), url));
                }
            }
        }
        Event::Start(Tag::Image { dest_url, .. }) => {
            let mut alt = String::new();
            for (e, _) in events.by_ref() {
                match e {
                    Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                    Event::End(TagEnd::Image) => break,
                    _ => {}
                }
            }
            out.images.push(Image {
                url: dest_url.to_string(),
                alt,
            });
        }
        _ => {}
    }
}

/// Every heading, for the outline and "go to heading".
pub fn headings(blocks: &[Block]) -> Vec<Heading> {
    let mut out = Vec::new();
    fn walk(blocks: &[Block], out: &mut Vec<Heading>) {
        for b in blocks {
            match &b.kind {
                BlockKind::Heading {
                    level,
                    text,
                    anchor,
                } => out.push(Heading {
                    level: *level,
                    text: text.text.clone(),
                    line: b.lines.start,
                    anchor: anchor.clone(),
                }),
                BlockKind::Quote(inner) => walk(inner, out),
                _ => {}
            }
        }
    }
    walk(blocks, &mut out);
    out
}

/// A text file as blocks: paragraphs at blank lines, each keeping its
/// line breaks (a list someone typed stays a list).
pub fn parse_text(src: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut para = String::new();
    for (i, line) in src.split('\n').enumerate() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            if !para.is_empty() {
                let mut t = Inline::default();
                t.push(&para, Marks::default());
                out.push(Block {
                    kind: BlockKind::Paragraph(t),
                    lines: start..i,
                });
                para.clear();
            }
            start = i + 1;
        } else {
            if !para.is_empty() {
                para.push('\n');
            }
            para.push_str(line);
        }
    }
    if !para.is_empty() {
        let mut t = Inline::default();
        t.push(&para, Marks::default());
        let n = src.split('\n').count();
        out.push(Block {
            kind: BlockKind::Paragraph(t),
            lines: start..n,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_and_lines() {
        let src = "---\ntitle: Notes\n---\n# Hello *world*\n\nPara with [a link](x.md) and `code`.\n\n- [x] done\n- [ ] todo\n\n```js\nlet a;\n```\n\n| a | b |\n|---|:-:|\n| 1 | 2 |\n";
        let b = parse(src);
        assert!(
            matches!(&b[0].kind, BlockKind::FrontMatter(kv) if kv[0] == ("title".into(), "Notes".into()))
        );
        match &b[1].kind {
            BlockKind::Heading {
                level,
                text,
                anchor,
            } => {
                assert_eq!(*level, 1);
                assert_eq!(text.text, "Hello world");
                assert_eq!(anchor, "hello-world");
                assert!(text.marks.iter().any(|(_, m)| m.italic));
            }
            k => panic!("{k:?}"),
        }
        assert_eq!(b[1].lines, 3..4);
        match &b[2].kind {
            BlockKind::Paragraph(t) => {
                assert_eq!(t.links.len(), 1);
                assert_eq!(&t.text[t.links[0].0.clone()], "a link");
                assert!(t.marks.iter().any(|(_, m)| m.code));
            }
            k => panic!("{k:?}"),
        }
        match &b[3].kind {
            BlockKind::List { items, .. } => {
                assert_eq!(items[0].task, Some((true, 7)));
                assert_eq!(items[1].task, Some((false, 8)));
                assert_eq!(items[0].blocks[0].plain(), "done");
            }
            k => panic!("{k:?}"),
        }
        assert!(
            matches!(&b[4].kind, BlockKind::Code { lang, text } if lang == "js" && text == "let a;")
        );
        assert!(
            matches!(&b[5].kind, BlockKind::Table { head, rows, .. } if head.len() == 2 && rows[0][1].text == "2")
        );
    }

    #[test]
    fn anchors_repeat_like_github() {
        let b = parse("# A b\n\n# A b\n");
        let h = headings(&b);
        assert_eq!(h[0].anchor, "a-b");
        assert_eq!(h[1].anchor, "a-b-1");
    }

    #[test]
    fn html_is_never_run() {
        let b = parse("<script>alert(1)</script>\n\nText<br>more\n");
        assert!(matches!(&b[0].kind, BlockKind::Html(t) if t.contains("script")));
        assert!(matches!(&b[1].kind, BlockKind::Paragraph(t) if t.text == "Text\nmore"));
    }

    #[test]
    fn text_paragraphs() {
        let b = parse_text("one\ntwo\n\nthree\n");
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].plain(), "one\ntwo");
        assert_eq!(b[1].lines, 3..4);
    }
}
