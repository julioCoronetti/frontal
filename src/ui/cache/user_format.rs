use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::cache::format::{sanitize_terminal_line, wrap_text_utf8};
use crate::ui::cache::LineExtractMeta;
use crate::ui::theme::{
    ACCENT_HIGHLIGHT, ACCENT_PRIMARY, ACCENT_RUBY, BG_USER_CONTAINER, TEXT_MUTED, TEXT_PRIMARY,
};

fn parse_image_marker_len(slice: &str) -> Option<usize> {
    let rest = slice.strip_prefix("[Image ")?;
    let rest = rest.strip_prefix('#').unwrap_or(rest);
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || rest.as_bytes().get(digits) != Some(&b']') {
        return None;
    }
    Some(slice.len() - rest.len() + digits + 1)
}

fn tokenize_user_line(line: &str) -> Vec<(bool, String)> {
    let mut tokens = Vec::new();
    let mut text_start = 0;
    let mut idx = 0;
    while idx < line.len() {
        if line.as_bytes()[idx] == b'[' {
            if let Some(marker_len) = parse_image_marker_len(&line[idx..]) {
                if idx > text_start {
                    tokens.push((false, line[text_start..idx].to_string()));
                }
                tokens.push((true, line[idx..idx + marker_len].to_string()));
                idx += marker_len;
                text_start = idx;
                continue;
            }
        }
        let ch_len = line[idx..].chars().next().map_or(1, char::len_utf8);
        idx += ch_len;
    }
    if text_start < line.len() {
        tokens.push((false, line[text_start..].to_string()));
    }
    tokens
}

struct UserWrapState {
    rows: Vec<Vec<(bool, String)>>,
    current_row: Vec<(bool, String)>,
    current_w: usize,
    just_soft_wrapped: bool,
    pushed_any: bool,
    max_w: usize,
}

impl UserWrapState {
    fn new(max_w: usize) -> Self {
        Self {
            rows: Vec::new(),
            current_row: Vec::new(),
            current_w: 0,
            just_soft_wrapped: false,
            pushed_any: false,
            max_w,
        }
    }

    fn reset_line(&mut self) {
        self.current_row.clear();
        self.current_w = 0;
        self.just_soft_wrapped = false;
        self.pushed_any = false;
    }

    fn flush_row(&mut self) {
        self.rows.push(std::mem::take(&mut self.current_row));
        self.current_w = 0;
        self.pushed_any = true;
    }

    fn push_piece(&mut self, is_marker: bool, text: &str) {
        if !is_marker {
            if let Some((false, buf)) = self.current_row.last_mut() {
                buf.push_str(text);
                return;
            }
        }
        self.current_row.push((is_marker, text.to_string()));
    }

    fn push_word_or_marker(&mut self, is_marker: bool, text: &str) {
        self.just_soft_wrapped = false;
        let tok_w = text.chars().count();
        if self.current_w + tok_w <= self.max_w {
            self.push_piece(is_marker, text);
            self.current_w += tok_w;
            return;
        }
        if self.current_w > 0 {
            self.flush_row();
        }
        if tok_w <= self.max_w {
            self.push_piece(is_marker, text);
            self.current_w = tok_w;
            return;
        }
        let mut chunk = String::new();
        let mut chunk_w = 0usize;
        for ch in text.chars() {
            if chunk_w == self.max_w {
                self.push_piece(is_marker, &chunk);
                self.flush_row();
                chunk.clear();
                chunk_w = 0;
            }
            chunk.push(ch);
            chunk_w += 1;
        }
        if !chunk.is_empty() {
            self.push_piece(is_marker, &chunk);
            self.current_w = chunk_w;
        }
    }

    fn push_segment(&mut self, is_marker: bool, seg: &str) {
        if is_marker {
            self.push_word_or_marker(true, seg);
            return;
        }
        let mut word = String::new();
        for ch in seg.chars() {
            if ch.is_whitespace() {
                if !word.is_empty() {
                    let w = std::mem::take(&mut word);
                    self.push_word_or_marker(false, &w);
                }
                if self.just_soft_wrapped {
                    continue;
                }
                if self.current_w < self.max_w {
                    let mut buf = [0u8; 4];
                    self.push_piece(false, ch.encode_utf8(&mut buf));
                    self.current_w += 1;
                } else if self.current_w > 0 {
                    self.flush_row();
                    self.just_soft_wrapped = true;
                }
            } else {
                word.push(ch);
            }
        }
        if !word.is_empty() {
            self.push_word_or_marker(false, &word);
        }
    }
}

fn wrap_user_body(body: &str, max_width: usize) -> Vec<Vec<(bool, String)>> {
    let mut state = UserWrapState::new(max_width.max(1));
    for raw_line in body.split('\n') {
        let clean = sanitize_terminal_line(raw_line);
        if clean.is_empty() {
            state.rows.push(Vec::new());
            continue;
        }
        state.reset_line();
        for (is_marker, seg) in tokenize_user_line(&clean) {
            state.push_segment(is_marker, &seg);
        }
        if !state.current_row.is_empty() || !state.pushed_any {
            state.flush_row();
        }
    }
    if state.rows.is_empty() {
        state.rows.push(Vec::new());
    }
    state.rows
}

fn split_user_attachment_footer(content: &str) -> (&str, Vec<&str>) {
    if let Some((body, tail)) = content.rsplit_once("\n\n") {
        if !tail.is_empty()
            && body.contains("[Image ")
            && tail.lines().all(|line| line.starts_with("[file] "))
        {
            let labels = tail
                .lines()
                .filter_map(|line| line.strip_prefix("[file] "))
                .collect();
            return (body, labels);
        }
    }
    (content, Vec::new())
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    if max_chars > 3 {
        let mut out: String = text.chars().take(max_chars - 3).collect();
        out.push_str("...");
        out
    } else {
        text.chars().take(max_chars).collect()
    }
}

pub(crate) fn format_user_block_lines(
    content: &str,
    width: u16,
) -> (Vec<Line<'static>>, Vec<LineExtractMeta>) {
    let mut result = Vec::new();
    let mut meta = Vec::new();
    let (body, footer_labels) = split_user_attachment_footer(content);
    let wrapped = wrap_user_body(body, width.saturating_sub(4) as usize);
    let pad_empty = (width as usize).saturating_sub(2);
    let bg_style = Style::default().bg(BG_USER_CONTAINER);
    let bar_style = Style::default()
        .fg(ACCENT_PRIMARY)
        .bg(BG_USER_CONTAINER)
        .add_modifier(Modifier::BOLD);
    let text_style = Style::default().fg(TEXT_PRIMARY).bg(BG_USER_CONTAINER);
    let marker_style = Style::default()
        .fg(ACCENT_HIGHLIGHT)
        .bg(BG_USER_CONTAINER)
        .add_modifier(Modifier::BOLD);
    let badge_style = Style::default()
        .fg(TEXT_PRIMARY)
        .bg(ACCENT_RUBY)
        .add_modifier(Modifier::BOLD);
    let muted_style = Style::default().fg(TEXT_MUTED).bg(BG_USER_CONTAINER);

    let blank_user_line = || {
        Line::from(vec![
            Span::styled("▌ ", bar_style),
            Span::styled(" ".repeat(pad_empty), bg_style),
        ])
    };
    let blank_user_meta = || LineExtractMeta::Text {
        prefix_cols: 2,
        text: String::new(),
    };

    result.push(blank_user_line());
    meta.push(blank_user_meta());

    for row in wrapped {
        let mut spans = Vec::with_capacity(row.len() + 2);
        spans.push(Span::styled("▌ ", bar_style));
        let mut row_len = 0;
        let mut plain = String::new();
        for (is_marker, seg) in row {
            row_len += seg.chars().count();
            plain.push_str(&seg);
            let style = if is_marker { marker_style } else { text_style };
            spans.push(Span::styled(seg, style));
        }
        let pad_len = (width as usize).saturating_sub(2 + row_len);
        spans.push(Span::styled(" ".repeat(pad_len), bg_style));
        result.push(Line::from(spans));
        meta.push(LineExtractMeta::Text {
            prefix_cols: 2,
            text: plain.trim_end().to_string(),
        });
    }

    if !footer_labels.is_empty() {
        result.push(blank_user_line());
        meta.push(blank_user_meta());
        let max_content_w = (width as usize).saturating_sub(2);
        for label in footer_labels {
            let clean_label = sanitize_terminal_line(label);
            if max_content_w >= 8 {
                let badge = " file ";
                let avail = max_content_w.saturating_sub(7);
                let label_text = format!(" {}", truncate_chars(&clean_label, avail));
                let used = 6 + label_text.chars().count();
                let pad_len = max_content_w.saturating_sub(used);
                let plain = format!("{}{}", badge, label_text);
                result.push(Line::from(vec![
                    Span::styled("▌ ", bar_style),
                    Span::styled(badge, badge_style),
                    Span::styled(label_text, muted_style),
                    Span::styled(" ".repeat(pad_len), bg_style),
                ]));
                meta.push(LineExtractMeta::Text {
                    prefix_cols: 2,
                    text: plain.trim_end().to_string(),
                });
            } else {
                let fallback = truncate_chars(&format!("file {}", clean_label), max_content_w);
                let used = fallback.chars().count();
                let pad_len = max_content_w.saturating_sub(used);
                let plain = fallback.clone();
                result.push(Line::from(vec![
                    Span::styled("▌ ", bar_style),
                    Span::styled(fallback, muted_style),
                    Span::styled(" ".repeat(pad_len), bg_style),
                ]));
                meta.push(LineExtractMeta::Text {
                    prefix_cols: 2,
                    text: plain.trim_end().to_string(),
                });
            }
        }
    }

    result.push(blank_user_line());
    meta.push(blank_user_meta());
    result.push(Line::from(""));
    meta.push(LineExtractMeta::Text {
        prefix_cols: 0,
        text: String::new(),
    });
    (result, meta)
}

pub(crate) fn format_terminal_banner_lines(
    content: &str,
    width: u16,
    margin: &str,
    margin_cols: usize,
    is_error: bool,
) -> (Vec<Line<'static>>, Vec<LineExtractMeta>) {
    let (first_prefix, first_cols, prefix_style, text_style) = if is_error {
        (
            "● Error: ",
            9usize,
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            Style::default().fg(Color::LightRed),
        )
    } else {
        (
            "● Info: ",
            8usize,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
            Style::default().fg(TEXT_PRIMARY),
        )
    };
    let mut result = Vec::new();
    let mut extract_meta = Vec::new();
    let wrapped = wrap_text_utf8(
        content,
        (width as usize).saturating_sub(first_cols + margin_cols),
    );
    for (i, row) in wrapped.into_iter().enumerate() {
        let text = row.trim_end().to_string();
        let (prefix, extra_cols) = if i == 0 {
            (first_prefix, first_cols)
        } else {
            ("│ ", 2)
        };
        let mut spans = Vec::with_capacity(3);
        if !margin.is_empty() {
            spans.push(Span::raw(margin.to_string()));
        }
        spans.push(Span::styled(prefix.to_string(), prefix_style));
        spans.push(Span::styled(row, text_style));
        result.push(Line::from(spans));
        extract_meta.push(LineExtractMeta::Text {
            prefix_cols: margin_cols + extra_cols,
            text,
        });
    }
    result.push(Line::from(""));
    extract_meta.push(LineExtractMeta::Text {
        prefix_cols: 0,
        text: String::new(),
    });
    (result, extract_meta)
}
