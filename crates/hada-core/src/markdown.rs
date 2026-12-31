//! Markdown for the markdown card, as Home Assistant reads it: each line break
//! counts, and some HTML is allowed. Cut into lines; the UI styles their spans.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineKind {
    #[default]
    Text,
    /// Level 1 to 6.
    Heading(u8),
    /// Of a list, `depth` deep (1: not nested). `marker`: "•", "2." or, for a
    /// further line of the item, nothing.
    Item {
        depth: u8,
        marker: String,
    },
    Quote,
    Code,
    Rule,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
    /// `<ha-icon icon="mdi:…">`, without text.
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub kind: LineKind,
    pub spans: Vec<Span>,
    /// Starts a paragraph, a list or the like: some room above.
    pub gap: bool,
}

impl Line {
    pub fn plain(text: &str) -> Self {
        let text = text.to_string();
        Line {
            spans: vec![Span {
                text,
                ..Span::default()
            }],
            ..Line::default()
        }
    }

    /// The text without its styles.
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    /// Where the line leads, if it is one link and nothing else.
    pub fn url(&self) -> Option<&str> {
        let url = self.spans.first()?.link.as_deref()?;
        let same = |s: &Span| s.link.as_deref() == Some(url);
        (self.kind == LineKind::Text && self.spans.iter().all(same)).then_some(url)
    }
}

pub fn parse(content: &str) -> Vec<Line> {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut p = Writer::default();
    for event in Parser::new_ext(content, options) {
        p.event(event);
    }
    p.end_line();
    p.lines
}

#[derive(Default)]
struct Writer {
    lines: Vec<Line>,
    line: Line,
    /// The styles in force.
    style: Span,
    bold: u32,
    italic: u32,
    /// The lists around here, each with its next number.
    lists: Vec<Option<u64>>,
    kind: LineKind,
}

impl Writer {
    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) if self.kind == LineKind::Code => self.verbatim(&t),
            Event::Text(t) => self.text(&t),
            Event::Code(t) => {
                self.style.code = true;
                self.text(&t);
                self.style.code = false;
            }
            Event::SoftBreak | Event::HardBreak => self.end_line(),
            Event::Rule => {
                self.block(LineKind::Rule);
                self.kind = LineKind::Text;
                self.end_line();
            }
            Event::TaskListMarker(done) => {
                if let LineKind::Item { marker, .. } = &mut self.line.kind {
                    *marker = if done { "☑" } else { "☐" }.into();
                }
            }
            Event::Html(t) | Event::InlineHtml(t) => self.html(&t),
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph if self.lists.is_empty() && self.kind != LineKind::Quote => {
                self.block(LineKind::Text)
            }
            // The first one goes on the item's own line.
            Tag::Paragraph => self.end_line(),
            Tag::HtmlBlock | Tag::Table(_) => self.block(LineKind::Text),
            Tag::Heading { level, .. } => self.block(LineKind::Heading(level as u8)),
            Tag::BlockQuote(_) => self.block(LineKind::Quote),
            Tag::CodeBlock(_) => self.block(LineKind::Code),
            Tag::List(first) => {
                if self.lists.is_empty() {
                    self.block(LineKind::Text);
                }
                self.lists.push(first);
            }
            Tag::Item => {
                self.end_line();
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".into(),
                };
                self.kind = self.item(String::new());
                self.line.kind = self.item(marker);
            }
            Tag::TableHead => self.bold += 1,
            Tag::TableCell if !self.line.spans.is_empty() => {
                let bold = std::mem::take(&mut self.bold);
                self.text("  ");
                self.bold = bold;
            }
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.style.strike = true,
            Tag::Link { dest_url, .. } => self.style.link = Some(dest_url.to_string()),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strikethrough => self.style.strike = false,
            TagEnd::Link => self.style.link = None,
            TagEnd::TableHead => {
                self.bold -= 1;
                self.end_line();
            }
            TagEnd::TableRow => self.end_line(),
            TagEnd::Item => {
                self.end_line();
                self.kind = self.item(String::new());
            }
            TagEnd::List(_) => {
                self.lists.pop();
                self.kind = match self.lists.is_empty() {
                    true => LineKind::Text,
                    false => self.item(String::new()),
                };
                self.line.kind = self.kind.clone();
            }
            TagEnd::Heading(_)
            | TagEnd::BlockQuote(_)
            | TagEnd::CodeBlock
            | TagEnd::Table
            | TagEnd::HtmlBlock => {
                self.end_line();
                self.kind = match self.lists.is_empty() {
                    true => LineKind::Text,
                    false => self.item(String::new()),
                };
                self.line.kind = self.kind.clone();
            }
            TagEnd::Paragraph => self.end_line(),
            _ => {}
        }
    }

    fn item(&self, marker: String) -> LineKind {
        LineKind::Item {
            depth: self.lists.len().min(9) as u8,
            marker,
        }
    }

    /// A paragraph, list or the like starts.
    fn block(&mut self, kind: LineKind) {
        self.end_line();
        self.line.gap = !self.lines.is_empty() && self.lists.is_empty();
        self.line.kind = kind.clone();
        self.kind = kind;
    }

    fn end_line(&mut self) {
        if self.kind != LineKind::Code {
            if let Some(s) = self.line.spans.first_mut() {
                s.text = s.text.trim_start().into();
            }
            if let Some(s) = self.line.spans.last_mut() {
                s.text = s.text.trim_end().into();
            }
            let empty = |s: &Span| s.text.is_empty() && s.icon.is_none();
            self.line.spans.retain(|s| !empty(s));
        }
        if self.line.spans.is_empty() && self.line.kind != LineKind::Rule {
            // Nothing yet: an item keeps its marker, a paragraph its gap.
            return;
        }
        let next = Line {
            kind: self.kind.clone(),
            ..Line::default()
        };
        self.lines.push(std::mem::replace(&mut self.line, next));
    }

    fn text(&mut self, text: &str) {
        let span = Span {
            text: text.into(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            ..self.style.clone()
        };
        match self.line.spans.last_mut() {
            Some(last)
                if last.icon.is_none()
                    && Span {
                        text: String::new(),
                        ..last.clone()
                    } == (Span {
                        text: String::new(),
                        ..span.clone()
                    }) =>
            {
                last.text.push_str(text)
            }
            _ => self.line.spans.push(span),
        }
    }

    /// Text with line breaks of its own.
    fn verbatim(&mut self, text: &str) {
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.end_line();
            }
            if !line.is_empty() {
                self.text(line);
            }
        }
    }

    /// Tags in the text, or a block of HTML: what is known is styled, other tags
    /// are left out and their text stays.
    fn html(&mut self, html: &str) {
        let mut rest = html;
        while let Some(at) = rest.find('<') {
            self.html_text(&rest[..at]);
            rest = &rest[at..];
            let end = match rest.starts_with("<!--") {
                true => rest.find("-->").map(|i| i + 3),
                false => rest.find('>').map(|i| i + 1),
            };
            let Some(end) = end else { return };
            self.html_tag(&rest[1..end - 1]);
            rest = &rest[end..];
        }
        self.html_text(rest);
    }

    fn html_text(&mut self, text: &str) {
        let text = text
            .replace("&nbsp;", "\u{a0}")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&deg;", "°")
            .replace("&amp;", "&");
        self.verbatim(&text);
    }

    fn html_tag(&mut self, tag: &str) {
        let (close, tag) = match tag.strip_prefix('/') {
            Some(t) => (true, t),
            None => (false, tag),
        };
        let name = tag.split([' ', '\t', '\n', '/']).next().unwrap_or("");
        let count = |n: &mut u32| *n = if close { n.saturating_sub(1) } else { *n + 1 };
        match name.to_ascii_lowercase().as_str() {
            "b" | "strong" => count(&mut self.bold),
            "i" | "em" => count(&mut self.italic),
            "s" | "del" => self.style.strike = !close,
            "br" | "p" | "div" | "li" | "tr" => self.end_line(),
            "ha-icon" if !close => {
                let icon = tag.split_once("icon=").and_then(|(_, v)| {
                    let quote = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
                    v[1..].split(quote).next()
                });
                if let Some(icon) = icon {
                    self.line.spans.push(Span {
                        icon: Some(icon.into()),
                        ..Span::default()
                    });
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines as text: `+` gap, kind, then spans with their styles in brackets.
    fn shown(content: &str) -> Vec<String> {
        let span = |s: &Span| {
            let style: String = [
                (s.bold, 'b'),
                (s.italic, 'i'),
                (s.strike, 's'),
                (s.code, 'c'),
                (s.link.is_some(), 'l'),
            ]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, c)| *c)
            .collect();
            match (&s.icon, style.as_str()) {
                (Some(i), _) => format!("({i})"),
                (_, "") => s.text.clone(),
                _ => format!("[{style}:{}]", s.text),
            }
        };
        let line = |l: &Line| {
            let kind = match &l.kind {
                LineKind::Text => String::new(),
                LineKind::Heading(n) => format!("h{n} "),
                LineKind::Item { depth, marker } => format!("{depth}{marker} "),
                LineKind::Quote => "> ".into(),
                LineKind::Code => "code ".into(),
                LineKind::Rule => "---".into(),
            };
            let spans: String = l.spans.iter().map(span).collect();
            format!("{}{kind}{spans}", if l.gap { "+" } else { "" })
        };
        parse(content).iter().map(line).collect()
    }

    #[test]
    fn lines_and_paragraphs() {
        assert_eq!(
            shown("one\ntwo\n\nthree<br>four"),
            ["one", "two", "+three", "four"]
        );
        assert_eq!(
            shown("## Two\nunder\n# One"),
            ["h2 Two", "+under", "+h1 One"]
        );
        assert_eq!(shown("a\n\n---\n\nb"), ["a", "+---", "+b"]);
        assert_eq!(shown("- a\n\n---\n> b"), ["1• a", "+---", "+> b"]);
        assert!(shown(" \n\n").is_empty());
    }

    #[test]
    fn a_quote_after_a_rule() {
        let all = shown("1. a\n2. b\n\n---\n> c\n> d\n\ne");
        assert_eq!(all, ["11. a", "12. b", "+---", "+> c", "> d", "+e"]);
    }

    #[test]
    fn styles() {
        assert_eq!(
            shown("a **b *c* d** ~~e~~ `f` [g](http://h)!"),
            ["a [b:b ][bi:c][b: d] [s:e] [c:f] [l:g]!"]
        );
        assert_eq!(shown("2 * 3 * 4, a_b_c"), ["2 * 3 * 4, a_b_c"]);
        assert_eq!(shown("<b>on</b> & <i>off</i>"), ["[b:on] & [i:off]"]);
    }

    #[test]
    fn a_link_alone_on_its_line() {
        let l = parse("[**NAS**](http://nas:5000)\nsee [it](http://x)");
        assert_eq!(l[0].url(), Some("http://nas:5000"));
        assert_eq!(l[0].text(), "NAS");
        assert_eq!(l[1].url(), None);
    }

    #[test]
    fn lists() {
        assert_eq!(
            shown("Buy:\n- milk\n  fresh\n- eggs\n  - six\n\n3. c\n4. d"),
            [
                "Buy:",
                "+1• milk",
                "1 fresh",
                "1• eggs",
                "2• six",
                "+13. c",
                "14. d"
            ]
        );
        assert_eq!(shown("- [x] done\n- [ ] not"), ["1☑ done", "1☐ not"]);
    }

    #[test]
    fn html_and_what_is_not_drawn() {
        assert_eq!(
            shown("<ha-icon icon=\"mdi:lamp\"></ha-icon> Lamp"),
            ["(mdi:lamp) Lamp"]
        );
        assert_eq!(
            shown("<ha-alert alert-type=\"warning\">Door <b>open</b></ha-alert>"),
            ["Door [b:open]"]
        );
        assert_eq!(
            shown("<font color='red'>hot</font> 1 &lt; 2"),
            ["hot 1 < 2"]
        );
        assert_eq!(shown("<!-- not shown -->\n\nshown"), ["shown"]);
        assert_eq!(shown("![Map](/local/map.png)"), ["Map"]);
        assert_eq!(shown("> said\n> twice"), ["> said", "> twice"]);
        assert_eq!(shown("```\na  b\n c\n```"), ["code a  b", "code  c"]);
        assert_eq!(
            shown("|A|B|\n|-|-|\n|1|2|"),
            ["[b:A]  [b:B]", "1  2"],
            "a table's rows"
        );
    }
}
