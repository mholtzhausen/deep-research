use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

pub fn markdown_to_lines(markdown: &str) -> Vec<Line<'static>> {
    let parser = Parser::new_ext(markdown, Options::empty());
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut current_spans: Vec<Span<'static>> = Vec::new();
    let mut list_depth: usize = 0;
    let mut in_code_block = false;

    let push_line = |lines: &mut Vec<Line<'static>>, spans: &mut Vec<Span<'static>>| {
        if spans.is_empty() {
            lines.push(Line::from(""));
        } else {
            lines.push(Line::from(std::mem::take(spans)));
        }
    };

    for event in parser {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                push_line(&mut lines, &mut current_spans);
                let style = match level {
                    HeadingLevel::H1 => Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                    HeadingLevel::H2 => Style::default()
                        .fg(Color::Blue)
                        .add_modifier(Modifier::BOLD),
                    _ => Style::default().add_modifier(Modifier::BOLD),
                };
                current_spans.push(Span::styled(
                    format!("{} ", heading_prefix(level)),
                    style,
                ));
            }
            Event::End(TagEnd::Heading(_)) => {
                push_line(&mut lines, &mut current_spans);
            }
            Event::Start(Tag::Paragraph) if !in_code_block => {}
            Event::End(TagEnd::Paragraph) if !in_code_block => {
                push_line(&mut lines, &mut current_spans);
            }
            Event::Start(Tag::List(_)) => {
                list_depth += 1;
            }
            Event::End(TagEnd::List(_)) => {
                list_depth = list_depth.saturating_sub(1);
            }
            Event::Start(Tag::Item) => {
                let indent = "  ".repeat(list_depth.saturating_sub(1));
                current_spans.push(Span::raw(format!("{indent}• ")));
            }
            Event::End(TagEnd::Item) => {
                push_line(&mut lines, &mut current_spans);
            }
            Event::Start(Tag::CodeBlock(_)) => {
                in_code_block = true;
                push_line(&mut lines, &mut current_spans);
            }
            Event::End(TagEnd::CodeBlock) => {
                in_code_block = false;
                push_line(&mut lines, &mut current_spans);
            }
            Event::Code(code) => {
                current_spans.push(Span::styled(
                    code.to_string(),
                    Style::default().fg(Color::Yellow),
                ));
            }
            Event::Start(Tag::Strong) => {
                current_spans.push(Span::styled(
                    String::new(),
                    Style::default().add_modifier(Modifier::BOLD),
                ));
            }
            Event::End(TagEnd::Strong) => {}
            Event::Start(Tag::Emphasis) => {
                current_spans.push(Span::styled(
                    String::new(),
                    Style::default().add_modifier(Modifier::ITALIC),
                ));
            }
            Event::End(TagEnd::Emphasis) => {}
            Event::Start(Tag::Link { dest_url, .. }) => {
                current_spans.push(Span::styled(
                    String::new(),
                    Style::default().fg(Color::LightBlue),
                ));
                let _ = dest_url;
            }
            Event::End(TagEnd::Link) => {}
            Event::SoftBreak | Event::HardBreak => {
                push_line(&mut lines, &mut current_spans);
            }
            Event::Text(text) => {
                let style = if in_code_block {
                    Style::default().fg(Color::DarkGray)
                } else {
                    Style::default()
                };
                current_spans.push(Span::styled(text.to_string(), style));
            }
            Event::Rule => {
                push_line(&mut lines, &mut current_spans);
                lines.push(Line::from(Span::styled(
                    "─".repeat(40),
                    Style::default().fg(Color::DarkGray),
                )));
            }
            _ => {}
        }
    }

    if !current_spans.is_empty() {
        push_line(&mut lines, &mut current_spans);
    }

    if lines.is_empty() {
        lines.push(Line::from(""));
    }

    lines
}

fn heading_prefix(level: HeadingLevel) -> &'static str {
    match level {
        HeadingLevel::H1 => "#",
        HeadingLevel::H2 => "##",
        HeadingLevel::H3 => "###",
        HeadingLevel::H4 => "####",
        HeadingLevel::H5 => "#####",
        HeadingLevel::H6 => "######",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_heading_and_bold() {
        let lines = markdown_to_lines("# Title\n\nSome **bold** text.");
        assert!(!lines.is_empty());
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.clone()))
            .collect();
        assert!(joined.contains("Title") || joined.contains("#"));
        assert!(joined.contains("bold"));
    }
}
