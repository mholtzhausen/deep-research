use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui_core::style::{Color as CoreColor, Style as CoreStyle};
use tui_markdown::{from_str_with_options, Options, StyleSheet};

/// Theme aligned with the rest of the deep-research TUI.
#[derive(Clone, Copy, Debug, Default)]
struct TuiStyleSheet;

impl StyleSheet for TuiStyleSheet {
    fn heading(&self, level: u8) -> CoreStyle {
        match level {
            1 => CoreStyle::new().fg(CoreColor::Cyan).bold(),
            2 => CoreStyle::new().fg(CoreColor::Blue).bold(),
            3 => CoreStyle::new().bold(),
            _ => CoreStyle::new().fg(CoreColor::DarkGray).bold(),
        }
    }

    fn code(&self) -> CoreStyle {
        CoreStyle::new().fg(CoreColor::Yellow)
    }

    fn link(&self) -> CoreStyle {
        CoreStyle::new().fg(CoreColor::LightBlue).underlined()
    }

    fn blockquote(&self) -> CoreStyle {
        CoreStyle::new().fg(CoreColor::DarkGray).italic()
    }

    fn heading_meta(&self) -> CoreStyle {
        CoreStyle::new().fg(CoreColor::DarkGray).dim()
    }

    fn metadata_block(&self) -> CoreStyle {
        CoreStyle::new().fg(CoreColor::DarkGray)
    }
}

fn convert_color(color: CoreColor) -> Color {
    format!("{color:?}")
        .parse()
        .unwrap_or(Color::Reset)
}

fn convert_style(style: CoreStyle) -> Style {
    let mut out = Style::default();
    if let Some(fg) = style.fg {
        out = out.fg(convert_color(fg));
    }
    if let Some(bg) = style.bg {
        out = out.bg(convert_color(bg));
    }
    if let Some(bits) = Modifier::from_bits(style.add_modifier.bits()) {
        out = out.add_modifier(bits);
    }
    if let Some(bits) = Modifier::from_bits(style.sub_modifier.bits()) {
        out = out.remove_modifier(bits);
    }
    out
}

pub fn markdown_to_lines(markdown: &str) -> Vec<Line<'static>> {
    let options = Options::new(TuiStyleSheet);
    let text = from_str_with_options(markdown, &options);
    text.lines
        .into_iter()
        .map(|line| {
            Line::from(
                line.spans
                    .into_iter()
                    .map(|span| {
                        Span::styled(span.content.into_owned(), convert_style(span.style))
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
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
        assert!(joined.contains("Title"));
        assert!(joined.contains("bold"));
        let has_bold = lines.iter().any(|line| {
            line.spans.iter().any(|span| {
                span.content.contains("bold") && span.style.add_modifier.contains(Modifier::BOLD)
            })
        });
        assert!(has_bold, "expected bold styling on 'bold'");
    }

    #[test]
    fn renders_list_items() {
        let lines = markdown_to_lines("- one\n- two");
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.clone()))
            .collect();
        assert!(joined.contains("one"));
        assert!(joined.contains("two"));
    }
}
