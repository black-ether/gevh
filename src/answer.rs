//! Project model markup onto terminal text and styles.

use pulldown_cmark::{Event, Options, Parser, Tag as MarkdownTag, TagEnd};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::data::Answer;

pub fn render(answer: &Answer) -> Vec<Line<'static>> {
    let mut text = StyledText::default();
    match answer {
        Answer::Markdown(markdown) => text.markdown(markdown),
        Answer::Html(html) => text.html(html),
    }
    text.finish_line();
    while text.lines.last().is_some_and(|line| line.spans.is_empty()) {
        text.lines.pop();
    }
    text.lines
}

#[derive(Default)]
struct StyledText {
    lines: Vec<Line<'static>>,
    line: Vec<Span<'static>>,
    tags: Vec<Tag>,
    space: bool,
    verbatim: bool,
    ignored: Option<String>,
}

struct Tag {
    name: String,
    style: Style,
    next_number: u64,
}

impl StyledText {
    fn markdown(&mut self, source: &str) {
        let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
        for event in Parser::new_ext(source, options) {
            match event {
                Event::InlineHtml(html) | Event::Html(html) => self.html(&html),
                _ if self.ignored.is_some() => {}
                Event::Start(tag) => {
                    if let Some(name) = markdown_tag(tag.to_end()) {
                        self.open(name, false);
                        if let (MarkdownTag::List(Some(start)), Some(list)) =
                            (tag, self.tags.last_mut())
                        {
                            list.next_number = start;
                        }
                    }
                }
                Event::End(tag) => {
                    if let Some(name) = markdown_tag(tag) {
                        self.close(name);
                    }
                }
                Event::Text(text) => self.text(&text),
                Event::Code(code) => {
                    self.open("code", false);
                    self.text(&code);
                    self.close("code");
                }
                Event::SoftBreak => self.text(" "),
                Event::HardBreak => self.break_line(),
                Event::Rule => self.open("hr", true),
                _ => {}
            }
        }
    }

    fn html(&mut self, mut source: &str) {
        while let Some(at) = source.find('<') {
            let (text, rest) = source.split_at(at);
            if self.ignored.is_none() {
                self.text(&decode_entities(text));
            }
            if let Some(comment) = rest.strip_prefix("<!--") {
                source = comment.split_once("-->").map_or("", |(_, tail)| tail);
                continue;
            }
            if let Some((tag, tail)) = split_tag(rest) {
                source = tail;
                let closing = tag.starts_with('/');
                let name = tag
                    .trim_start_matches('/')
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("");
                let name = name.to_ascii_lowercase();
                if self.ignored.as_deref() == Some(name.as_str()) && closing {
                    self.ignored = None;
                } else if self.ignored.is_none()
                    && !closing
                    && matches!(name.as_str(), "script" | "style" | "head" | "template")
                {
                    self.ignored = Some(name);
                } else if self.ignored.is_none() && closing {
                    self.close(&name);
                } else if self.ignored.is_none() {
                    self.open(&name, tag.ends_with('/'));
                }
            } else {
                if self.ignored.is_none() {
                    self.text("<");
                }
                source = &rest[1..];
            }
        }
        if self.ignored.is_none() {
            self.text(&decode_entities(source));
        }
    }

    fn open(&mut self, name: &str, self_closing: bool) {
        match name {
            "br" => {
                self.break_line();
                return;
            }
            "hr" => {
                self.separate();
                self.push("────".into());
                self.separate();
                return;
            }
            "pre" => {
                self.separate();
                self.verbatim = true;
            }
            "li" => {
                self.finish_line();
                let marker = match self
                    .tags
                    .iter_mut()
                    .rev()
                    .find(|tag| matches!(tag.name.as_str(), "ol" | "ul"))
                {
                    Some(tag) if tag.name == "ol" => {
                        let number = tag.next_number;
                        tag.next_number = number.saturating_add(1);
                        format!("{number}. ")
                    }
                    _ => "• ".into(),
                };
                self.push(marker);
            }
            "tr" => self.finish_line(),
            "td" | "th" if !self.line.is_empty() => self.push(" │ ".into()),
            "blockquote" => {
                self.separate();
                self.push("│ ".into());
            }
            name if is_block(name) => self.separate(),
            _ => {}
        }
        if !self_closing
            && !matches!(
                name,
                "img" | "input" | "link" | "meta" | "source" | "wbr" | "col" | "!doctype"
            )
        {
            let style = self.style().patch(tag_style(name));
            self.tags.push(Tag {
                name: name.into(),
                style,
                next_number: 1,
            });
        }
    }

    fn close(&mut self, name: &str) {
        if let Some(index) = self.tags.iter().rposition(|tag| tag.name == name) {
            self.tags.truncate(index);
            if matches!(name, "li" | "tr") {
                self.finish_line();
            } else if is_block(name) {
                self.separate();
            }
            self.verbatim = self.tags.iter().any(|tag| tag.name == "pre");
        }
    }

    fn text(&mut self, text: &str) {
        if self.verbatim {
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    self.break_line();
                }
                let line = line.replace('\t', "    ");
                self.push(line.chars().filter(|c| !c.is_control()).collect());
            }
            return;
        }
        let mut visible = String::new();
        for c in text.chars() {
            if c.is_whitespace() {
                self.space = true;
            } else if !c.is_control() {
                let follows_text = !visible.is_empty()
                    || self
                        .line
                        .last()
                        .is_some_and(|span| !span.content.ends_with(char::is_whitespace));
                if self.space && follows_text {
                    visible.push(' ');
                }
                self.space = false;
                visible.push(c);
            }
        }
        self.push(visible);
    }

    fn style(&self) -> Style {
        self.tags.last().map_or(Style::default(), |tag| tag.style)
    }

    fn push(&mut self, text: String) {
        if !text.is_empty() {
            self.line.push(Span::styled(text, self.style()));
        }
    }

    fn break_line(&mut self) {
        self.lines.push(Line::from(std::mem::take(&mut self.line)));
        self.space = false;
    }

    fn finish_line(&mut self) {
        if !self.line.is_empty() {
            self.break_line();
        } else {
            self.space = false;
        }
    }

    fn separate(&mut self) {
        self.finish_line();
        if self.lines.last().is_some_and(|line| !line.spans.is_empty()) {
            self.lines.push(Line::default());
        }
    }
}

fn markdown_tag(tag: TagEnd) -> Option<&'static str> {
    Some(match tag {
        TagEnd::Paragraph => "p",
        TagEnd::Heading(_) => "h2",
        TagEnd::BlockQuote(_) => "blockquote",
        TagEnd::CodeBlock => "pre",
        TagEnd::List(true) => "ol",
        TagEnd::List(false) => "ul",
        TagEnd::Item => "li",
        TagEnd::Table => "table",
        TagEnd::TableHead => "thead",
        TagEnd::TableRow => "tr",
        TagEnd::TableCell => "td",
        TagEnd::Emphasis => "em",
        TagEnd::Strong => "strong",
        TagEnd::Strikethrough => "del",
        TagEnd::Link => "a",
        _ => return None,
    })
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "h1" | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "p"
            | "div"
            | "section"
            | "article"
            | "blockquote"
            | "ol"
            | "ul"
            | "pre"
            | "table"
    )
}

fn tag_style(name: &str) -> Style {
    match name {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Style::new()
            .fg(Color::LightCyan)
            .add_modifier(Modifier::BOLD),
        "b" | "strong" | "th" | "thead" => Style::new().add_modifier(Modifier::BOLD),
        "em" | "i" => Style::new().add_modifier(Modifier::ITALIC),
        "s" | "del" => Style::new().add_modifier(Modifier::CROSSED_OUT),
        "a" | "u" => Style::new()
            .fg(Color::LightBlue)
            .add_modifier(Modifier::UNDERLINED),
        "pre" | "code" => Style::new()
            .fg(Color::LightYellow)
            .bg(Color::Rgb(27, 29, 38)),
        "blockquote" => Style::new().fg(Color::Gray).add_modifier(Modifier::ITALIC),
        _ => Style::default(),
    }
}

/// Split one tag, respecting quoted attributes. The renderer reads tag names and leaves
/// attributes inert, so links and embedded resources are never opened from model output.
fn split_tag(source: &str) -> Option<(&str, &str)> {
    let inner = source.strip_prefix('<')?;
    let first = *inner.trim_start_matches('/').as_bytes().first()?;
    if !first.is_ascii_alphabetic() && first != b'!' {
        return None;
    }
    let mut quote = None;
    for (index, byte) in inner.bytes().enumerate() {
        match (quote, byte) {
            (Some(open), close) if open == close => quote = None,
            (None, b'\'' | b'"') => quote = Some(byte),
            (None, b'>') => return Some((&inner[..index], &inner[index + 1..])),
            (None, b'<') => return None,
            _ => {}
        }
    }
    None
}

fn decode_entities(mut text: &str) -> String {
    let mut decoded = String::new();
    while let Some(index) = text.find('&') {
        decoded.push_str(&text[..index]);
        text = &text[index + 1..];
        if let Some(end) = text.bytes().take(16).position(|byte| byte == b';') {
            let name = &text[..end];
            let character = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                name => {
                    let number = name.strip_prefix('#').and_then(|digits| {
                        if let Some(hex) = digits.strip_prefix(['x', 'X']) {
                            u32::from_str_radix(hex, 16).ok()
                        } else {
                            digits.parse().ok()
                        }
                    });
                    number.and_then(char::from_u32)
                }
            };
            if let Some(c) = character {
                decoded.push(c);
                text = &text[name.len() + 1..];
                continue;
            }
        }
        decoded.push('&');
    }
    decoded.push_str(text);
    decoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_renders_headings_lists_and_code() {
        let lines = render(&Answer::Markdown(
            "## Summary\n\n3. **Important**\n4. `code`\n\n```\n  indented\n```".into(),
        ));
        assert_eq!(lines[0].spans[0].content, "Summary");
        assert!(lines[0].spans[0]
            .style
            .add_modifier
            .contains(Modifier::BOLD));
        assert_eq!(lines[2].spans[0].content, "3. ");
        assert!(lines[2].spans[1]
            .style
            .add_modifier
            .contains(Modifier::BOLD));
        assert_eq!(lines[3].spans[1].style.fg, Some(Color::LightYellow));
        assert!(lines.iter().any(|line| line.to_string() == "  indented"));
    }

    #[test]
    fn html_renders_static_content_and_skips_script_and_style() {
        let lines = render(&Answer::Html(
            "<h2>Heading</h2><p title='x > y'>A &amp; <em>B</em><br>Next</p><script>hidden</script><style>hidden</style>".into(),
        ));
        assert_eq!(lines[0].to_string(), "Heading");
        assert_eq!(lines[2].to_string(), "A & B");
        assert!(lines[2].spans[1]
            .style
            .add_modifier
            .contains(Modifier::ITALIC));
        assert_eq!(lines[3].to_string(), "Next");
        assert_eq!(lines.len(), 4);
    }
}
