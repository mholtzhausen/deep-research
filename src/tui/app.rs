use crate::agent::ProgressEvent;
use crate::output;
use crate::tui::markdown::markdown_to_lines;
use crate::tui::save_dialog::{draw_save_dialog, ensure_save_dir, SaveDialog};
use crossterm::cursor::MoveTo;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use crossterm::queue;
use crossterm::style::{
    Attribute as CtAttribute, Color as CtColor, Print, ResetColor, SetAttribute, SetForegroundColor,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState};
use ratatui::Terminal;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct SearchRecord {
    pub query: String,
    pub hit_count: usize,
    pub cached: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UrlRecord {
    pub url: String,
    pub chars: usize,
    pub format: String,
    pub cached: bool,
    pub error: Option<String>,
}

/// A wrapped fragment of a URL and the full target it links to.
#[derive(Debug, Clone)]
struct UrlSegment {
    line_index: usize,
    text: String,
    target: String,
}

/// The sidebar rendered as wrapped lines plus the location of clickable URL fragments.
struct SidebarLayout {
    lines: Vec<Line<'static>>,
    url_segments: Vec<UrlSegment>,
}

/// An OSC 8 hyperlink to emit directly to the terminal after ratatui draws the frame.
#[derive(Debug, Clone)]
struct OverlayLink {
    x: u16,
    y: u16,
    text: String,
    url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Complete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overlay {
    None,
    ExitConfirm,
    SavePrompt,
}

#[derive(Debug, Clone, Copy)]
pub struct ResearchLimits {
    pub max_search_results: usize,
    pub max_searches: usize,
    pub max_url_reads: usize,
}

#[derive(Debug, Clone)]
pub struct PersistenceSettings {
    pub auto_save: bool,
    pub default_dir: Option<PathBuf>,
}

pub struct TuiOutcome {
    pub saved_path: Option<PathBuf>,
}

pub struct App {
    question: String,
    limits: ResearchLimits,
    search_provider: Option<String>,
    model_loading: bool,
    loading_model: Option<String>,
    spinner_frame: usize,
    phase: Phase,
    status: String,
    activity_log: Vec<Line<'static>>,
    searches: Vec<SearchRecord>,
    urls: Vec<UrlRecord>,
    answer: String,
    answer_lines: Vec<Line<'static>>,
    content_scroll: u16,
    sidebar_scroll: u16,
    sidebar_follow_bottom: bool,
    content_hit_rect: Rect,
    sidebar_hit_rect: Rect,
    overlay: Overlay,
    save_dialog: Option<SaveDialog>,
    should_quit: bool,
    pending_query: Option<String>,
    pending_url: Option<String>,
    persistence: PersistenceSettings,
    suggested_filename: Option<String>,
}

impl App {
    pub fn new(question: String, limits: ResearchLimits, persistence: PersistenceSettings) -> Self {
        Self {
            question,
            limits,
            persistence,
            suggested_filename: None,
            search_provider: None,
            model_loading: false,
            loading_model: None,
            spinner_frame: 0,
            phase: Phase::Running,
            status: "Starting research…".to_string(),
            activity_log: Vec::new(),
            searches: Vec::new(),
            urls: Vec::new(),
            answer: String::new(),
            answer_lines: Vec::new(),
            content_scroll: 0,
            sidebar_scroll: 0,
            sidebar_follow_bottom: true,
            content_hit_rect: Rect::default(),
            sidebar_hit_rect: Rect::default(),
            overlay: Overlay::None,
            save_dialog: None,
            should_quit: false,
            pending_query: None,
            pending_url: None,
        }
    }

    fn mark_sidebar_updated(&mut self) {
        self.sidebar_follow_bottom = true;
    }

    fn push_activity(&mut self, text: impl Into<String>) {
        self.activity_log.push(Line::from(Span::styled(
            text.into(),
            Style::default().fg(Color::DarkGray),
        )));
    }

    fn search_count(&self) -> usize {
        self.searches.len() + usize::from(self.pending_query.is_some())
    }

    fn url_failed_count(&self) -> usize {
        self.urls.iter().filter(|u| u.error.is_some()).count()
    }

    fn url_success_count(&self) -> usize {
        self.urls.iter().filter(|u| u.error.is_none()).count()
    }

    fn handle_event(&mut self, event: ProgressEvent) -> Option<PathBuf> {
        match event {
            ProgressEvent::Thinking { reasoning, text } => {
                self.status = "Thinking…".to_string();
                if !reasoning.is_empty() {
                    self.push_activity(format!("Thinking: {reasoning}"));
                }
                if !text.is_empty() {
                    self.push_activity(text);
                }
            }
            ProgressEvent::SearchStarted { query, limit } => {
                self.status = format!("Searching: {query}");
                self.pending_query = Some(query.clone());
                self.push_activity(format!("Search: {query} (limit {limit})"));
            }
            ProgressEvent::SearchProvider {
                name,
                max_search_results,
                max_searches,
            } => {
                self.search_provider = Some(name);
                self.limits.max_search_results = max_search_results;
                self.limits.max_searches = max_searches;
            }
            ProgressEvent::ModelLoadStarted { model } => {
                self.model_loading = true;
                self.loading_model = Some(model);
                self.status = "Loading model…".to_string();
                self.push_activity(
                    "Loading local model (this may take several minutes)…".to_string(),
                );
            }
            ProgressEvent::ModelLoadFinished => {
                self.model_loading = false;
                self.loading_model = None;
                self.status = "Starting research…".to_string();
                self.push_activity("Model loaded.".to_string());
            }
            ProgressEvent::SearchFinished {
                query,
                hits,
                cached_until,
                error,
            } => {
                let q = if query.is_empty() {
                    self.pending_query.take().unwrap_or_else(|| "<unknown>".to_string())
                } else {
                    query
                };
                self.pending_query = None;
                if let Some(err) = &error {
                    self.push_activity(format!("Search failed ({q}): {err}"));
                    self.searches.push(SearchRecord {
                        query: q,
                        hit_count: 0,
                        cached: false,
                        error: Some(err.clone()),
                    });
                    self.mark_sidebar_updated();
                } else {
                    self.push_activity(format!("Search done ({q}): {} hit(s)", hits.len()));
                    for hit in &hits {
                        let title = if hit.title.is_empty() {
                            hit.url.clone()
                        } else {
                            hit.title.clone()
                        };
                        self.push_activity(format!("  • {title}"));
                    }
                    self.searches.push(SearchRecord {
                        query: q,
                        hit_count: hits.len(),
                        cached: cached_until.is_some(),
                        error: None,
                    });
                    self.mark_sidebar_updated();
                }
                self.status = "Waiting for model…".to_string();
            }
            ProgressEvent::FetchStarted { url } => {
                self.status = format!("Reading: {url}");
                self.pending_url = Some(url.clone());
                self.push_activity(format!("Reading: {url}"));
            }
            ProgressEvent::FetchFinished {
                url,
                chars,
                format,
                cached_until,
                error,
            } => {
                let u = if url.is_empty() {
                    self.pending_url.take().unwrap_or_else(|| "<unknown>".to_string())
                } else {
                    url
                };
                self.pending_url = None;
                if let Some(err) = &error {
                    self.push_activity(format!("Read failed ({u}): {err}"));
                    self.urls.push(UrlRecord {
                        url: u,
                        chars: 0,
                        format: String::new(),
                        cached: false,
                        error: Some(err.clone()),
                    });
                    self.mark_sidebar_updated();
                } else {
                    self.push_activity(format!("Read {chars} chars ({format}) from {u}"));
                    self.urls.push(UrlRecord {
                        url: u,
                        chars,
                        format,
                        cached: cached_until.is_some(),
                        error: None,
                    });
                    self.mark_sidebar_updated();
                }
                self.status = "Waiting for model…".to_string();
            }
            ProgressEvent::ToolStarted { name } => {
                self.status = format!("Running tool: {name}");
                self.push_activity(format!("Tool: {name}"));
            }
            ProgressEvent::Synthesizing => {
                self.status = "Synthesizing answer…".to_string();
                self.push_activity("Synthesizing final answer…".to_string());
            }
            ProgressEvent::BudgetWarning { remaining } => {
                self.push_activity(format!(
                    "Budget warning: {remaining} tool call(s) remaining"
                ));
            }
            ProgressEvent::Complete {
                answer,
                suggested_filename,
            } => {
                self.answer = answer;
                self.answer_lines = markdown_to_lines(&self.answer);
                self.phase = Phase::Complete;
                self.content_scroll = 0;
                self.suggested_filename = Some(suggested_filename.clone());
                if self.persistence.auto_save && !self.answer.is_empty() {
                    return self.auto_save(&suggested_filename);
                }
                self.status = "Research complete — Esc to exit, Ctrl+S to save".to_string();
            }
            ProgressEvent::Error { message } => {
                self.push_activity(format!("Error: {message}"));
                self.status = format!("Error: {message}");
            }
            ProgressEvent::Fatal { message } => {
                // Force a clean shutdown so the terminal is restored before the caller
                // reports the failure on the normal screen.
                self.push_activity(format!("Fatal error: {message}"));
                self.status = format!("Fatal error: {message}");
                self.should_quit = true;
            }
        }
        None
    }

    fn auto_save(&mut self, suggested_filename: &str) -> Option<PathBuf> {
        self.status = "Saving…".to_string();
        let dir = match ensure_save_dir(self.persistence.default_dir.as_ref()) {
            Ok(dir) => dir,
            Err(e) => {
                self.status = format!("Save failed: {e}");
                return None;
            }
        };

        let path = dir.join(suggested_filename);
        match output::write_markdown_output(&path, &self.question, &self.answer) {
            Ok(written) => {
                self.status = format!("Saved to {}", written.display());
                Some(written)
            }
            Err(e) => {
                self.status = format!("Save failed: {e}");
                None
            }
        }
    }

    fn scroll_content(&mut self, delta: i16, viewport_lines: u16, content_width: u16) {
        let line_count = wrap_lines(&self.main_content_lines(), content_width).len();
        let max = max_scroll(line_count, viewport_lines);
        let next = self.content_scroll as i16 + delta;
        self.content_scroll = next.clamp(0, max as i16) as u16;
    }

    fn scroll_sidebar(&mut self, delta: i16, viewport_lines: u16, sidebar_width: u16) {
        self.sidebar_follow_bottom = false;
        let line_count = self.sidebar_layout(sidebar_width).lines.len();
        let max = max_scroll(line_count, viewport_lines);
        let next = self.sidebar_scroll as i16 + delta;
        self.sidebar_scroll = next.clamp(0, max as i16) as u16;
    }

    fn prepare_scroll_for_viewport(
        &mut self,
        content_viewport: u16,
        sidebar_viewport: u16,
        content_width: u16,
        sidebar_width: u16,
    ) {
        let content_line_count = wrap_lines(&self.main_content_lines(), content_width).len();
        let content_max = max_scroll(content_line_count, content_viewport);
        self.content_scroll = self.content_scroll.min(content_max);

        let sidebar_line_count = self.sidebar_layout(sidebar_width).lines.len();
        let sidebar_max = max_scroll(sidebar_line_count, sidebar_viewport);
        if self.sidebar_follow_bottom {
            self.sidebar_scroll = sidebar_max;
        } else {
            self.sidebar_scroll = self.sidebar_scroll.min(sidebar_max);
        }
    }

    fn main_content_lines(&self) -> Vec<Line<'static>> {
        match self.phase {
            Phase::Running => self.activity_log.clone(),
            Phase::Complete => self.answer_lines.clone(),
        }
    }

    /// Builds the sidebar as pre-wrapped lines. URL fragments are tracked so they can be
    /// re-rendered as OSC 8 hyperlinks after ratatui draws, keeping the full URL clickable
    /// even when it wraps across several rows.
    fn sidebar_layout(&self, width: u16) -> SidebarLayout {
        let w = width.max(1) as usize;
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut url_segments: Vec<UrlSegment> = Vec::new();

        let header = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        let dim = Style::default().fg(Color::DarkGray);
        let red = Style::default().fg(Color::Red);
        let link = Style::default()
            .fg(Color::Blue)
            .add_modifier(Modifier::UNDERLINED);

        wrap_styled("Searches", header, w, &mut lines);
        if self.searches.is_empty() {
            wrap_styled("  (none yet)", dim, w, &mut lines);
        } else {
            for s in &self.searches {
                if let Some(err) = &s.error {
                    wrap_styled(&format!("✗ {}", s.query), red, w, &mut lines);
                    wrap_styled(&format!("    {err}"), red, w, &mut lines);
                } else {
                    wrap_styled(
                        &format!(
                            "• {} ({} hits{})",
                            s.query,
                            s.hit_count,
                            if s.cached { ", cached" } else { "" }
                        ),
                        Style::default(),
                        w,
                        &mut lines,
                    );
                }
            }
        }

        lines.push(Line::from(""));
        wrap_styled("URLs read", header, w, &mut lines);
        let successful_urls: Vec<_> = self.urls.iter().filter(|u| u.error.is_none()).collect();
        if successful_urls.is_empty() {
            wrap_styled("  (none yet)", dim, w, &mut lines);
        } else {
            for u in successful_urls {
                for chunk in textwrap::wrap(&u.url, w) {
                    let line_index = lines.len();
                    let text = chunk.into_owned();
                    lines.push(Line::from(Span::styled(text.clone(), link)));
                    url_segments.push(UrlSegment {
                        line_index,
                        text,
                        target: u.url.clone(),
                    });
                }
                wrap_styled(
                    &format!(
                        "  {} chars, {}{}",
                        u.chars,
                        u.format,
                        if u.cached { ", cached" } else { "" }
                    ),
                    dim,
                    w,
                    &mut lines,
                );
            }
        }

        SidebarLayout {
            lines,
            url_segments,
        }
    }

    fn open_save_dialog(&mut self, suggested_filename: &str) {
        let initial_dir = match ensure_save_dir(self.persistence.default_dir.as_ref()) {
            Ok(dir) => dir,
            Err(e) => {
                self.status = format!("Cannot open save dialog: {e}");
                return;
            }
        };
        self.save_dialog = Some(SaveDialog::open(
            initial_dir,
            suggested_filename.to_string(),
        ));
        self.overlay = Overlay::SavePrompt;
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        content_viewport: u16,
        sidebar_viewport: u16,
        content_width: u16,
        sidebar_width: u16,
    ) -> Option<PathBuf> {
        if self.overlay == Overlay::SavePrompt {
            return self.handle_save_key(key);
        }

        if self.overlay == Overlay::ExitConfirm {
            return self.handle_exit_confirm_key(key);
        }

        match key.code {
            KeyCode::Esc => {
                self.overlay = Overlay::ExitConfirm;
            }
            KeyCode::Char('s')
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && self.phase == Phase::Complete
                    && !self.answer.is_empty() =>
            {
                let suggested = self
                    .suggested_filename
                    .clone()
                    .unwrap_or_else(|| output::default_save_filename("research"));
                self.open_save_dialog(&suggested);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.scroll_content(-1, content_viewport, content_width)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll_content(1, content_viewport, content_width)
            }
            KeyCode::PageUp => self.scroll_content(-10, content_viewport, content_width),
            KeyCode::PageDown => self.scroll_content(10, content_viewport, content_width),
            KeyCode::Char('K') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.scroll_sidebar(-1, sidebar_viewport, sidebar_width);
            }
            KeyCode::Char('J') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.scroll_sidebar(1, sidebar_viewport, sidebar_width);
            }
            _ => {}
        }

        None
    }

    fn handle_mouse(
        &mut self,
        mouse: MouseEvent,
        content_viewport: u16,
        sidebar_viewport: u16,
        content_width: u16,
        sidebar_width: u16,
    ) {
        if self.overlay == Overlay::SavePrompt {
            if let Some(dialog) = self.save_dialog.as_mut() {
                dialog.handle_mouse(mouse);
            }
            return;
        }

        if self.overlay != Overlay::None {
            return;
        }

        let delta = match mouse.kind {
            MouseEventKind::ScrollUp => -3,
            MouseEventKind::ScrollDown => 3,
            _ => return,
        };

        if rect_contains(self.sidebar_hit_rect, mouse.column, mouse.row) {
            self.scroll_sidebar(delta, sidebar_viewport, sidebar_width);
        } else if rect_contains(self.content_hit_rect, mouse.column, mouse.row) {
            self.scroll_content(delta, content_viewport, content_width);
        }
    }

    fn handle_exit_confirm_key(&mut self, key: KeyEvent) -> Option<PathBuf> {
        match key.code {
            KeyCode::Esc => {
                self.should_quit = true;
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Enter => {
                self.overlay = Overlay::None;
            }
            _ => {}
        }
        None
    }

    fn handle_save_key(&mut self, key: KeyEvent) -> Option<PathBuf> {
        let Some(dialog) = self.save_dialog.as_mut() else {
            self.overlay = Overlay::None;
            return None;
        };

        let outcome = dialog.handle_key(key, &self.question, &self.answer);
        if let Some(path) = &outcome.saved_path {
            self.status = format!("Saved to {}", path.display());
        }
        if !outcome.open {
            self.overlay = Overlay::None;
            self.save_dialog = None;
        }
        outcome.saved_path
    }
}

fn max_scroll(line_count: usize, viewport_lines: u16) -> u16 {
    line_count
        .saturating_sub(viewport_lines.max(1) as usize)
        .try_into()
        .unwrap_or(0)
}

fn inner_height(area: Rect) -> u16 {
    area.height.saturating_sub(2)
}

fn inner_width(area: Rect) -> u16 {
    area.width.saturating_sub(2)
}

fn panel_text_area(area: Rect) -> Rect {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(0), Constraint::Length(1)])
        .split(area);
    chunks[0]
}

fn rect_contains(rect: Rect, x: u16, y: u16) -> bool {
    rect.width > 0
        && rect.height > 0
        && x >= rect.x
        && x < rect.x.saturating_add(rect.width)
        && y >= rect.y
        && y < rect.y.saturating_add(rect.height)
}

/// Pre-wrap lines so one `Line` ≈ one terminal row; scroll math then matches what Paragraph renders.
fn wrap_lines(lines: &[Line<'static>], width: u16) -> Vec<Line<'static>> {
    let width = width.max(1) as usize;
    let mut wrapped = Vec::new();

    for line in lines {
        wrapped.extend(wrap_line_styled(line, width));
    }

    wrapped
}

#[derive(Clone)]
struct StyledWord {
    text: String,
    style: Style,
}

fn words_from_line(line: &Line<'static>) -> Vec<StyledWord> {
    let mut words = Vec::new();
    for span in &line.spans {
        for word in span.content.split_whitespace() {
            words.push(StyledWord {
                text: word.to_string(),
                style: span.style,
            });
        }
    }
    words
}

fn char_count(text: &str) -> usize {
    text.chars().count()
}

fn split_at_chars(text: &str, max_chars: usize) -> (&str, &str) {
    if max_chars == 0 {
        return ("", text);
    }
    if char_count(text) <= max_chars {
        return (text, "");
    }
    let byte_idx = text
        .char_indices()
        .nth(max_chars)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    (&text[..byte_idx], &text[byte_idx..])
}

fn push_span(spans: &mut Vec<Span<'static>>, text: &str, style: Style) -> usize {
    if text.is_empty() {
        return 0;
    }
    let len = char_count(text);
    if let Some(last) = spans.last_mut() {
        if last.style == style {
            let merged = format!("{}{}", last.content, text);
            last.content = merged.into();
            return len;
        }
    }
    spans.push(Span::styled(text.to_string(), style));
    len
}

fn flush_wrapped_line(
    spans: &mut Vec<Span<'static>>,
    len: &mut usize,
    out: &mut Vec<Line<'static>>,
) {
    if spans.is_empty() {
        return;
    }
    out.push(Line::from(std::mem::take(spans)));
    *len = 0;
}

fn append_chunk_to_line(
    text: &str,
    style: Style,
    width: usize,
    spans: &mut Vec<Span<'static>>,
    len: &mut usize,
    out: &mut Vec<Line<'static>>,
) {
    let mut rest = text;
    while !rest.is_empty() {
        let available = width.saturating_sub(*len);
        if available == 0 {
            flush_wrapped_line(spans, len, out);
            continue;
        }

        let (chunk, remainder) = split_at_chars(rest, available);
        *len += push_span(spans, chunk, style);
        rest = remainder;
        if !rest.is_empty() {
            flush_wrapped_line(spans, len, out);
        }
    }
}

/// Word-wrap a styled line while preserving per-span ratatui styles.
fn wrap_line_styled(line: &Line<'static>, width: usize) -> Vec<Line<'static>> {
    let words = words_from_line(line);
    if words.is_empty() {
        return vec![Line::from("")];
    }

    let mut wrapped = Vec::new();
    let mut current_spans: Vec<Span<'static>> = Vec::new();
    let mut current_len = 0usize;

    for word in words {
        let word_len = char_count(&word.text);

        if current_len > 0 {
            if current_len + 1 + word_len > width {
                flush_wrapped_line(&mut current_spans, &mut current_len, &mut wrapped);
            } else {
                let space_style = current_spans
                    .last()
                    .map(|span| span.style)
                    .unwrap_or_default();
                current_len += push_span(&mut current_spans, " ", space_style);
            }
        }

        if word_len > width {
            flush_wrapped_line(&mut current_spans, &mut current_len, &mut wrapped);
            append_chunk_to_line(
                &word.text,
                word.style,
                width,
                &mut current_spans,
                &mut current_len,
                &mut wrapped,
            );
            continue;
        }

        if current_len + word_len > width {
            flush_wrapped_line(&mut current_spans, &mut current_len, &mut wrapped);
        }
        current_len += push_span(&mut current_spans, &word.text, word.style);
    }

    flush_wrapped_line(&mut current_spans, &mut current_len, &mut wrapped);
    wrapped
}

/// Word-wraps `text` to `width` columns, applying `style` to each resulting line.
fn wrap_styled(text: &str, style: Style, width: usize, out: &mut Vec<Line<'static>>) {
    if text.is_empty() {
        out.push(Line::from(""));
        return;
    }
    for chunk in textwrap::wrap(text, width.max(1)) {
        out.push(Line::from(Span::styled(chunk.into_owned(), style)));
    }
}

/// Wraps `text` in an OSC 8 hyperlink escape sequence targeting `url`.
fn osc8(url: &str, text: &str) -> String {
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

fn render_scrollable_panel(
    frame: &mut ratatui::Frame,
    area: Rect,
    title: &str,
    lines: Vec<Line<'static>>,
    scroll: u16,
) {
    let panel = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(0), Constraint::Length(1)])
        .split(area);

    let viewport = inner_height(panel[0]);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .title_style(Style::default().fg(Color::Cyan));
    let paragraph = Paragraph::new(lines.clone())
        .block(block)
        .scroll((scroll, 0));
    frame.render_widget(paragraph, panel[0]);

    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(Some("↑"))
        .end_symbol(Some("↓"))
        .thumb_symbol("█")
        .track_symbol(Some("│"));
    // ratatui maps `position` over `0..=content_length-1`, treating the bottom of the
    // track as "last line at top of viewport". A Paragraph instead stops at
    // `lines - viewport` (last line at bottom), so we size content_length to that max
    // (+1) to make the thumb reach the bottom exactly when the content is fully scrolled.
    let scrollbar_content_length = max_scroll(lines.len(), viewport) as usize + 1;
    let mut state = ScrollbarState::new(scrollbar_content_length)
        .position(scroll as usize)
        .viewport_content_length(viewport as usize);
    frame.render_stateful_widget(scrollbar, panel[1], &mut state);
}

struct PanelLayout {
    content_area: Rect,
    sidebar_area: Rect,
    content_viewport: u16,
    sidebar_viewport: u16,
    content_width: u16,
    sidebar_width: u16,
}

fn panel_layout(frame_area: Rect) -> PanelLayout {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .split(frame_area);

    let main_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(70), Constraint::Percentage(30)])
        .split(chunks[1]);

    let content_text = panel_text_area(main_chunks[0]);
    let sidebar_text = panel_text_area(main_chunks[1]);

    PanelLayout {
        content_area: main_chunks[0],
        sidebar_area: main_chunks[1],
        content_viewport: inner_height(content_text),
        sidebar_viewport: inner_height(sidebar_text),
        content_width: inner_width(content_text),
        sidebar_width: inner_width(sidebar_text),
    }
}

fn spinner_char(frame: usize) -> char {
    const FRAMES: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    FRAMES[frame % FRAMES.len()]
}

fn status_line(app: &App) -> String {
    if app.model_loading {
        let model = app
            .loading_model
            .as_deref()
            .unwrap_or("<unknown>");
        format!(
            "Loading model {model} (this may take several minutes) {}",
            spinner_char(app.spinner_frame)
        )
    } else {
        app.status.clone()
    }
}

fn draw_ui(frame: &mut ratatui::Frame, app: &mut App, links: &mut Vec<OverlayLink>) {
    let layout = panel_layout(frame.area());

    app.content_hit_rect = layout.content_area;
    app.sidebar_hit_rect = layout.sidebar_area;

    app.prepare_scroll_for_viewport(
        layout.content_viewport,
        layout.sidebar_viewport,
        layout.content_width,
        layout.sidebar_width,
    );

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .split(frame.area());

    let status_block = Block::default()
        .borders(Borders::ALL)
        .title(" deep-research ")
        .title_style(Style::default().add_modifier(Modifier::BOLD));
    let provider_label = app
        .search_provider
        .as_deref()
        .unwrap_or("connecting…");

    // Numeric values share the accent colour of the search provider; failed/successful read
    // counts are colour-coded so the reliability of the run is visible at a glance.
    let label = Style::default().fg(Color::DarkGray);
    let accent = Style::default().fg(Color::LightBlue);
    let provider_style = accent.add_modifier(Modifier::BOLD);
    let failed_reads = app.url_failed_count();
    let successful_reads = app.url_success_count();
    let total_reads = failed_reads + successful_reads;

    let status = Paragraph::new(vec![
        Line::from(vec![
            Span::styled("Search: ", label),
            Span::styled(provider_label.to_string(), provider_style),
            Span::styled(" | max results: ", label),
            Span::styled(app.limits.max_search_results.to_string(), accent),
            Span::styled(" | searches: ", label),
            Span::styled(
                format!("{}/{}", app.search_count(), app.limits.max_searches),
                accent,
            ),
            Span::styled(" | read: ", label),
            Span::styled(failed_reads.to_string(), Style::default().fg(Color::Red)),
            Span::styled(" + ", label),
            Span::styled(
                successful_reads.to_string(),
                Style::default().fg(Color::Green),
            ),
            Span::styled(" = ", label),
            Span::styled(
                format!("{}/{}", total_reads, app.limits.max_url_reads),
                accent,
            ),
        ]),
        Line::from(status_line(app)),
    ])
    .block(status_block);
    frame.render_widget(status, chunks[0]);

    let main_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(70), Constraint::Percentage(30)])
        .split(chunks[1]);

    let content_title = match app.phase {
        Phase::Running => " Activity ",
        Phase::Complete => " Answer ",
    };
    let content_lines = wrap_lines(&app.main_content_lines(), layout.content_width);
    render_scrollable_panel(
        frame,
        main_chunks[0],
        content_title,
        content_lines,
        app.content_scroll,
    );

    let sidebar = app.sidebar_layout(layout.sidebar_width);

    links.clear();
    // Only overlay hyperlinks when no popup covers the sidebar, so escape writes never
    // corrupt the popup contents.
    if app.overlay == Overlay::None {
        let inner_x = layout.sidebar_area.x + 1;
        let inner_y = layout.sidebar_area.y + 1;
        let inner_h = layout.sidebar_viewport as usize;
        let scroll = app.sidebar_scroll as usize;
        for seg in &sidebar.url_segments {
            if seg.line_index >= scroll && seg.line_index < scroll + inner_h {
                let row = inner_y + (seg.line_index - scroll) as u16;
                links.push(OverlayLink {
                    x: inner_x,
                    y: row,
                    text: seg.text.clone(),
                    url: seg.target.clone(),
                });
            }
        }
    }

    render_scrollable_panel(
        frame,
        main_chunks[1],
        " Sources ",
        sidebar.lines,
        app.sidebar_scroll,
    );

    let help = match app.phase {
        Phase::Running => "↑/↓ or wheel: activity  Shift+J/K or wheel: sources  Esc exit",
        Phase::Complete => "↑/↓ or wheel: answer  Shift+J/K or wheel: sources  Ctrl+S save  Esc exit",
    };
    let footer = Paragraph::new(help).style(Style::default().fg(Color::DarkGray));
    frame.render_widget(footer, chunks[2]);

    match app.overlay {
        Overlay::ExitConfirm => draw_exit_confirm(frame),
        Overlay::SavePrompt => {
            if let Some(dialog) = app.save_dialog.as_mut() {
                draw_save_dialog(frame, dialog);
            }
        }
        Overlay::None => {}
    }
}

/// Emits OSC 8 hyperlinks over the URL fragments drawn in the sources panel. Re-drawn every
/// frame so the link association survives ratatui's cell diffing.
fn emit_overlay_links<W: Write>(writer: &mut W, links: &[OverlayLink]) -> io::Result<()> {
    if links.is_empty() {
        return Ok(());
    }
    for link in links {
        queue!(
            writer,
            MoveTo(link.x, link.y),
            SetForegroundColor(CtColor::Blue),
            SetAttribute(CtAttribute::Underlined),
            Print(osc8(&link.url, &link.text)),
            SetAttribute(CtAttribute::NoUnderline),
            ResetColor,
        )?;
    }
    writer.flush()
}

fn draw_exit_confirm(frame: &mut ratatui::Frame) {
    let area = centered_rect(50, 20, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Exit? ")
        .title_style(Style::default().fg(Color::Yellow));
    let text = Paragraph::new("Press Esc again to quit, or Enter/N to stay.").block(block);
    frame.render_widget(text, area);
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

/// RAII guard that puts the terminal into raw/alternate-screen/mouse-capture mode on
/// creation and unconditionally restores it on drop — including during panic unwinding or
/// any early return — so the terminal is never left emitting mouse control codes.
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        crossterm::execute!(
            io::stdout(),
            crossterm::terminal::EnterAlternateScreen,
            crossterm::event::EnableMouseCapture
        )?;
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(
            io::stdout(),
            crossterm::event::DisableMouseCapture,
            crossterm::terminal::LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

pub fn run(
    rx: Receiver<ProgressEvent>,
    question: String,
    limits: ResearchLimits,
    persistence: PersistenceSettings,
) -> io::Result<TuiOutcome> {
    let _guard = TerminalGuard::enter()?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new(question, limits, persistence);
    let mut saved_path = None;
    let mut layout = PanelLayout {
        content_area: Rect::default(),
        sidebar_area: Rect::default(),
        content_viewport: 1,
        sidebar_viewport: 1,
        content_width: 1,
        sidebar_width: 1,
    };
    let mut overlay_links: Vec<OverlayLink> = Vec::new();

    let result = (|| -> io::Result<()> {
        loop {
            if app.model_loading {
                app.spinner_frame = app.spinner_frame.wrapping_add(1);
            }

            terminal.draw(|f| {
                layout = panel_layout(f.area());
                draw_ui(f, &mut app, &mut overlay_links);
            })?;
            emit_overlay_links(terminal.backend_mut(), &overlay_links)?;

            if event::poll(Duration::from_millis(100))? {
                match event::read()? {
                    Event::Key(key) => {
                        if let Some(path) = app.handle_key(
                            key,
                            layout.content_viewport,
                            layout.sidebar_viewport,
                            layout.content_width,
                            layout.sidebar_width,
                        ) {
                            saved_path = Some(path);
                        }
                    }
                    Event::Mouse(mouse) => app.handle_mouse(
                        mouse,
                        layout.content_viewport,
                        layout.sidebar_viewport,
                        layout.content_width,
                        layout.sidebar_width,
                    ),
                    _ => {}
                }
            }

            while let Ok(event) = rx.try_recv() {
                if let Some(path) = app.handle_event(event) {
                    saved_path = Some(path);
                }
            }

            if app.should_quit {
                break;
            }
        }
        Ok(())
    })();

    // `_guard` restores the terminal on drop (here, on early return, or on panic).
    result?;
    Ok(TuiOutcome { saved_path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_scroll_allows_reaching_bottom() {
        assert_eq!(max_scroll(100, 20), 80);
        assert_eq!(max_scroll(10, 20), 0);
    }

    #[test]
    fn wrap_lines_splits_long_content() {
        let lines = vec![Line::from("a".repeat(80))];
        let wrapped = wrap_lines(&lines, 20);
        assert!(wrapped.len() >= 4);
    }

    #[test]
    fn wrap_lines_preserves_inline_styles() {
        let line = Line::from(vec![
            Span::raw("plain "),
            Span::styled("bold".to_string(), Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(" tail"),
        ]);
        let wrapped = wrap_lines(&[line], 12);
        let has_bold = wrapped.iter().any(|row| {
            row.spans.iter().any(|span| {
                span.content.contains("bold") && span.style.add_modifier.contains(Modifier::BOLD)
            })
        });
        assert!(has_bold, "bold span style should survive wrapping");
    }
}
