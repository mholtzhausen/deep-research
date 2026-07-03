use crate::output::{normalize_markdown_filename, write_markdown_output};
use crate::error::{AgentError, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Browser,
    Filename,
}

#[derive(Debug, Clone)]
struct DirEntry {
    name: String,
    is_parent: bool,
}

/// Editable single-line text with a movable cursor (char indices).
#[derive(Debug, Clone)]
struct TextInput {
    text: String,
    cursor: usize,
}

impl TextInput {
    fn new(text: String) -> Self {
        let cursor = text.chars().count();
        Self { text, cursor }
    }

    fn insert_char(&mut self, ch: char) {
        let byte_idx = self.byte_index_at_cursor();
        self.text.insert(byte_idx, ch);
        self.cursor += 1;
    }

    fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let byte_idx = self.byte_index_at_cursor();
        let prev = self.text[..byte_idx]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0);
        self.text.replace_range(prev..byte_idx, "");
        self.cursor -= 1;
    }

    fn delete(&mut self) {
        let byte_idx = self.byte_index_at_cursor();
        if byte_idx >= self.text.len() {
            return;
        }
        let next = self
            .text
            .char_indices()
            .skip_while(|(i, _)| *i < byte_idx)
            .nth(1)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len());
        self.text.replace_range(byte_idx..next, "");
    }

    fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    fn move_right(&mut self) {
        let len = self.text.chars().count();
        if self.cursor < len {
            self.cursor += 1;
        }
    }

    fn move_home(&mut self) {
        self.cursor = 0;
    }

    fn move_end(&mut self) {
        self.cursor = self.text.chars().count();
    }

    fn byte_index_at_cursor(&self) -> usize {
        self.text
            .char_indices()
            .nth(self.cursor)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len())
    }
}

pub struct SaveDialog {
    current_dir: PathBuf,
    entries: Vec<DirEntry>,
    list_state: ListState,
    filename: TextInput,
    focus: Focus,
    message: Option<String>,
    browser_hit_rect: Rect,
    filename_hit_rect: Rect,
}

pub struct SaveDialogOutcome {
    pub saved_path: Option<PathBuf>,
    pub open: bool,
}

impl SaveDialog {
    pub fn open(initial_dir: PathBuf, suggested_filename: String) -> Self {
        let mut dialog = Self {
            current_dir: initial_dir,
            entries: Vec::new(),
            list_state: ListState::default(),
            filename: TextInput::new(suggested_filename),
            focus: Focus::Filename,
            message: None,
            browser_hit_rect: Rect::default(),
            filename_hit_rect: Rect::default(),
        };
        dialog.reload_entries();
        dialog
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::ScrollUp if rect_contains(self.browser_hit_rect, mouse.column, mouse.row) => {
                self.focus = Focus::Browser;
                self.list_state.scroll_up_by(1);
            }
            MouseEventKind::ScrollDown
                if rect_contains(self.browser_hit_rect, mouse.column, mouse.row) =>
            {
                self.focus = Focus::Browser;
                self.list_state.scroll_down_by(1);
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if rect_contains(self.browser_hit_rect, mouse.column, mouse.row) {
                    self.focus = Focus::Browser;
                    self.select_row_at(mouse.row);
                } else if rect_contains(self.filename_hit_rect, mouse.column, mouse.row) {
                    self.focus = Focus::Filename;
                    self.set_cursor_at_column(mouse.column);
                }
            }
            _ => {}
        }
    }

    pub fn handle_key(
        &mut self,
        key: KeyEvent,
        question: &str,
        answer: &str,
    ) -> SaveDialogOutcome {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
            return self.try_save(question, answer);
        }

        match key.code {
            KeyCode::Esc => SaveDialogOutcome {
                saved_path: None,
                open: false,
            },
            KeyCode::Tab => {
                self.focus = match self.focus {
                    Focus::Browser => Focus::Filename,
                    Focus::Filename => Focus::Browser,
                };
                SaveDialogOutcome::none()
            }
            KeyCode::Enter => match self.focus {
                Focus::Browser => {
                    self.activate_selection();
                    SaveDialogOutcome::none()
                }
                Focus::Filename => self.try_save(question, answer),
            },
            _ => {
                match self.focus {
                    Focus::Browser => self.handle_browser_key(key),
                    Focus::Filename => self.handle_filename_key(key),
                }
                SaveDialogOutcome::none()
            }
        }
    }

    fn handle_browser_key(&mut self, key: KeyEvent) {
        let count = self.entries.len();
        if count == 0 {
            return;
        }

        let selected = self.list_state.selected().unwrap_or(0);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                let next = if selected == 0 { count - 1 } else { selected - 1 };
                self.list_state.select(Some(next));
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let next = (selected + 1) % count;
                self.list_state.select(Some(next));
            }
            KeyCode::Home => self.list_state.select(Some(0)),
            KeyCode::End => self.list_state.select(Some(count - 1)),
            KeyCode::PageUp => {
                let next = selected.saturating_sub(5);
                self.list_state.select(Some(next));
            }
            KeyCode::PageDown => {
                let next = (selected + 5).min(count - 1);
                self.list_state.select(Some(next));
            }
            _ => {}
        }
    }

    fn handle_filename_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Left | KeyCode::Char('h') => self.filename.move_left(),
            KeyCode::Right | KeyCode::Char('l') => self.filename.move_right(),
            KeyCode::Home => self.filename.move_home(),
            KeyCode::End => self.filename.move_end(),
            KeyCode::Backspace => self.filename.backspace(),
            KeyCode::Delete => self.filename.delete(),
            KeyCode::Char(c) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                self.filename.insert_char(c);
            }
            _ => {}
        }
    }

    fn select_row_at(&mut self, row: u16) {
        if self.entries.is_empty() {
            return;
        }
        let inner_y = self.browser_hit_rect.y.saturating_add(1);
        let viewport = self.browser_hit_rect.height.saturating_sub(2).max(1) as usize;
        let rel = row.saturating_sub(inner_y) as usize;
        if rel >= viewport {
            return;
        }
        let idx = self.list_state.offset() + rel;
        if idx < self.entries.len() {
            self.list_state.select(Some(idx));
        }
    }

    fn set_cursor_at_column(&mut self, column: u16) {
        let inner_x = self.filename_hit_rect.x.saturating_add(1);
        let rel = column.saturating_sub(inner_x) as usize;
        let char_count = self.filename.text.chars().count();
        self.filename.cursor = rel.min(char_count);
    }

    fn activate_selection(&mut self) {
        let Some(idx) = self.list_state.selected() else {
            return;
        };
        let Some(entry) = self.entries.get(idx) else {
            return;
        };

        if entry.is_parent {
            if let Some(parent) = self.current_dir.parent() {
                self.current_dir = parent.to_path_buf();
                self.reload_entries();
            }
            return;
        }

        let next = self.current_dir.join(&entry.name);
        if next.is_dir() {
            self.current_dir = next;
            self.reload_entries();
        }
    }

    fn try_save(&mut self, question: &str, answer: &str) -> SaveDialogOutcome {
        let filename = normalize_markdown_filename(&self.filename.text);
        if filename.trim().is_empty() || filename == ".md" {
            self.message = Some("Filename cannot be empty".to_string());
            return SaveDialogOutcome::none();
        }

        let path = self.current_dir.join(&filename);
        match write_markdown_output(&path, question, answer) {
            Ok(written) => SaveDialogOutcome {
                saved_path: Some(written),
                open: false,
            },
            Err(e) => {
                self.message = Some(e.to_string());
                SaveDialogOutcome::none()
            }
        }
    }

    fn reload_entries(&mut self) {
        self.entries.clear();
        if self.current_dir.parent().is_some() {
            self.entries.push(DirEntry {
                name: "..".to_string(),
                is_parent: true,
            });
        }

        if let Ok(read_dir) = std::fs::read_dir(&self.current_dir) {
            let mut dirs: Vec<String> = read_dir
                .filter_map(|entry| entry.ok())
                .filter(|entry| {
                    entry
                        .file_type()
                        .map(|ft| ft.is_dir())
                        .unwrap_or(false)
                })
                .filter_map(|entry| entry.file_name().into_string().ok())
                .collect();
            dirs.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));

            for name in dirs {
                self.entries.push(DirEntry {
                    name,
                    is_parent: false,
                });
            }
        }

        if self.entries.is_empty() {
            self.list_state.select(None);
        } else {
            self.list_state.select(Some(0));
        }
        self.message = None;
    }
}

impl SaveDialogOutcome {
    fn none() -> Self {
        Self {
            saved_path: None,
            open: true,
        }
    }
}

pub fn ensure_save_dir(configured: Option<&PathBuf>) -> Result<PathBuf> {
    let dir = configured
        .cloned()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")));

    if dir.is_dir() {
        return Ok(dir);
    }

    std::fs::create_dir_all(&dir).map_err(|e| {
        AgentError::Output(format!(
            "failed to create save directory `{}`: {e}",
            dir.display()
        ))
    })?;

    Ok(dir)
}

pub fn draw_save_dialog(frame: &mut ratatui::Frame, dialog: &mut SaveDialog) {
    let area = centered_rect(75, 70, frame.area());
    frame.render_widget(Clear, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Length(1),
        ])
        .split(area);

    let path_line = Paragraph::new(Line::from(vec![
        Span::styled("Folder: ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            dialog.current_dir.display().to_string(),
            Style::default().fg(Color::Cyan),
        ),
    ]));

    frame.render_widget(path_line, chunks[0]);

    dialog.browser_hit_rect = chunks[1];
    dialog.filename_hit_rect = chunks[3];

    let browser_block = Block::default()
        .borders(Borders::ALL)
        .title(" Browse ")
        .border_style(if dialog.focus == Focus::Browser {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let items: Vec<ListItem> = dialog
        .entries
        .iter()
        .map(|entry| {
            let label = if entry.is_parent {
                format!("{}  (parent)", entry.name)
            } else {
                format!("{}/", entry.name)
            };
            let style = if entry.is_parent {
                Style::default().fg(Color::DarkGray)
            } else {
                Style::default().fg(Color::LightBlue)
            };
            ListItem::new(Line::from(Span::styled(label, style)))
        })
        .collect();

    let list = List::new(items)
        .block(browser_block)
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    frame.render_stateful_widget(list, chunks[1], &mut dialog.list_state);

    let filename_block = Block::default()
        .borders(Borders::ALL)
        .title(" Filename ")
        .border_style(if dialog.focus == Focus::Filename {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let filename_line = render_filename_line(&dialog.filename, dialog.focus == Focus::Filename);
    frame.render_widget(
        Paragraph::new(filename_line).block(filename_block),
        chunks[3],
    );

    let mut footer = vec![
        Line::from(Span::styled(
            "Tab: switch  click: focus  wheel: scroll folders  Enter: open/save  Esc: cancel",
            Style::default().fg(Color::DarkGray),
        )),
    ];
    if let Some(msg) = &dialog.message {
        footer.push(Line::from(Span::styled(
            msg.clone(),
            Style::default().fg(Color::Yellow),
        )));
    }

    frame.render_widget(Paragraph::new(footer), chunks[4]);

    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Save ")
        .title_style(Style::default().fg(Color::Green));
    frame.render_widget(block, area);
}

fn render_filename_line(input: &TextInput, focused: bool) -> Line<'static> {
    let chars: Vec<char> = input.text.chars().collect();
    let cursor = input.cursor.min(chars.len());
    let mut spans = Vec::new();

    for (i, ch) in chars.iter().enumerate() {
        let style = if focused && i == cursor {
            Style::default()
                .fg(Color::Black)
                .bg(Color::White)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        spans.push(Span::styled(ch.to_string(), style));
    }

    if focused && cursor == chars.len() {
        spans.push(Span::styled(
            " ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
    }

    if spans.is_empty() && !focused {
        spans.push(Span::raw(""));
    }

    Line::from(spans)
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn rect_contains(rect: Rect, x: u16, y: u16) -> bool {
    rect.width > 0
        && rect.height > 0
        && x >= rect.x
        && x < rect.x.saturating_add(rect.width)
        && y >= rect.y
        && y < rect.y.saturating_add(rect.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_save_dir_creates_missing_directory() {
        let dir = tempfile::TempDir::new().unwrap();
        let target = dir.path().join("nested").join("reports");
        assert!(!target.exists());

        let resolved = ensure_save_dir(Some(&target)).unwrap();
        assert_eq!(resolved, target);
        assert!(target.is_dir());
    }

    #[test]
    fn ensure_save_dir_uses_existing_directory() {
        let dir = tempfile::TempDir::new().unwrap();
        let resolved = ensure_save_dir(Some(&dir.path().to_path_buf())).unwrap();
        assert_eq!(resolved, dir.path());
    }

    #[test]
    fn text_input_supports_mid_string_edits() {
        let mut input = TextInput::new("abcd".to_string());
        input.cursor = 2;
        input.insert_char('X');
        assert_eq!(input.text, "abXcd");
        input.cursor = 2;
        input.backspace();
        assert_eq!(input.text, "aXcd");
        input.cursor = 2;
        input.delete();
        assert_eq!(input.text, "aXd");
    }
}
