use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::protocol::StepState;
use crate::ui::cache::streaming::{
    finalize_assistant_ast, render_assistant_streaming_lines, ParseMetrics,
};
use crate::ui::cache::user_format::format_user_block_lines;
use crate::ui::cache::{BlockKind, CachedBlockLines, LineExtractMeta, MessageBlock, RenderCache};
use crate::ui::markdown::render_segments_to_lines;
use crate::ui::theme::{ACCENT_HIGHLIGHT, ACCENT_PRIMARY, BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY};

pub const TOOL_OUTPUT_HEAD_LINES: usize = 100;
pub const TOOL_OUTPUT_TAIL_LINES: usize = 50;
pub const TOOL_OUTPUT_MAX_LINE_CHARS: usize = 2048;

fn clamp_single_line(line: &str, max_chars: usize) -> std::borrow::Cow<'_, str> {
    if line.len() <= max_chars {
        return std::borrow::Cow::Borrowed(line);
    }
    if let Some((byte_idx, _)) = line.char_indices().nth(max_chars) {
        std::borrow::Cow::Owned(format!("{}… [line truncated]", &line[..byte_idx]))
    } else {
        std::borrow::Cow::Borrowed(line)
    }
}

pub fn clamp_tool_output(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let max_lines = TOOL_OUTPUT_HEAD_LINES + TOOL_OUTPUT_TAIL_LINES;
    let mut head: Vec<std::borrow::Cow<'_, str>> = Vec::with_capacity(TOOL_OUTPUT_HEAD_LINES);
    let mut tail: std::collections::VecDeque<&str> =
        std::collections::VecDeque::with_capacity(TOOL_OUTPUT_TAIL_LINES);
    let mut total_lines = 0usize;
    let mut modified = false;

    for line in raw.lines() {
        total_lines += 1;
        if head.len() < TOOL_OUTPUT_HEAD_LINES {
            let clamped = clamp_single_line(line, TOOL_OUTPUT_MAX_LINE_CHARS);
            if matches!(clamped, std::borrow::Cow::Owned(_)) {
                modified = true;
            }
            head.push(clamped);
        } else {
            if tail.len() == TOOL_OUTPUT_TAIL_LINES {
                tail.pop_front();
            }
            tail.push_back(line);
        }
    }

    if total_lines <= max_lines {
        let mut clamped_tail = Vec::with_capacity(tail.len());
        for line in tail {
            let clamped = clamp_single_line(line, TOOL_OUTPUT_MAX_LINE_CHARS);
            if matches!(clamped, std::borrow::Cow::Owned(_)) {
                modified = true;
            }
            clamped_tail.push(clamped);
        }
        if !modified {
            return raw.to_string();
        }
        head.extend(clamped_tail);
        return head.join("\n");
    }

    let elided = total_lines - max_lines;
    let mut out = Vec::with_capacity(max_lines + 1);
    out.extend(head);
    out.push(std::borrow::Cow::Owned(format!(
        "[... {} lines elided in UI ...]",
        elided
    )));
    for line in tail {
        out.push(clamp_single_line(line, TOOL_OUTPUT_MAX_LINE_CHARS));
    }
    out.join("\n")
}

pub fn sanitize_terminal_line(line: &str) -> String {
    let mut raw = line.trim_end_matches('\r');
    if let Some(pos) = raw.rfind('\r') {
        raw = &raw[pos + 1..];
    }
    let mut expanded = String::with_capacity(raw.len());
    let mut col = 0;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if let Some(&'[') = chars.peek() {
                chars.next();
                while let Some(&c) = chars.peek() {
                    chars.next();
                    if c.is_ascii_alphabetic() || c == '@' || c == 'm' {
                        break;
                    }
                }
            }
        } else if ch == '\t' {
            let spaces = 4 - (col % 4);
            for _ in 0..spaces {
                expanded.push(' ');
                col += 1;
            }
        } else if !ch.is_control() || ch == ' ' {
            expanded.push(ch);
            col += 1;
        }
    }
    expanded
}

fn with_left_margin(margin: &'static str, spans: Vec<Span<'static>>) -> Line<'static> {
    if margin.is_empty() || spans.iter().all(|s| s.content.is_empty()) {
        return Line::from(spans);
    }
    let mut out = Vec::with_capacity(spans.len() + 1);
    out.push(Span::raw(margin));
    out.extend(spans);
    Line::from(out)
}

fn format_duration(seconds: f64) -> String {
    if seconds >= 60.0 {
        let total = seconds.round() as u64;
        format!("{}m {}s", total / 60, total % 60)
    } else {
        format!("{:.1}s", seconds)
    }
}

pub fn wrap_text_utf8(text: &str, max_width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let max_w = max_width.max(1);
    for raw_line in text.split('\n') {
        let clean = sanitize_terminal_line(raw_line);
        if clean.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current_line = String::new();
        let mut current_width = 0;
        for ch in clean.chars() {
            let ch_w = 1;
            if current_width + ch_w > max_w && !current_line.is_empty() {
                lines.push(current_line);
                current_line = String::new();
                current_width = 0;
            }
            current_line.push(ch);
            current_width += ch_w;
        }
        lines.push(current_line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

impl RenderCache {
    pub fn ensure_visual_lines(&mut self, width: u16) -> usize {
        let safe_width = width.max(1);
        if self.last_width != safe_width {
            self.l2_cache.clear();
            self.last_width = safe_width;
        }
        let mut total = 0;
        let mut metrics = ParseMetrics::default();
        self.cumulative_lines.clear();
        self.cumulative_lines.reserve(self.blocks.len());

        for block in &mut self.blocks {
            if let Some(cached_len) = self
                .l2_cache
                .get(&block.id)
                .filter(|entry| entry.width == safe_width && entry.revision == block.revision)
                .map(|entry| entry.lines.len())
            {
                self.cache_hits += 1;
                total += cached_len;
            } else {
                self.cache_misses += 1;
                let (generated_lines, extract_meta) =
                    Self::format_block_lines(block, safe_width, &mut metrics);
                total += generated_lines.len();
                self.l2_cache.insert(
                    block.id,
                    CachedBlockLines {
                        width: safe_width,
                        revision: block.revision,
                        lines: generated_lines,
                        extract_meta,
                    },
                );
            }
            self.cumulative_lines.push(total);
        }

        self.l2_cache.retain(|_, entry| entry.width == safe_width);
        self.markdown_parse_count += metrics.parse_count;
        self.markdown_parsed_bytes += metrics.parsed_bytes;

        total
    }

    pub(crate) fn format_block_lines(
        block: &mut MessageBlock,
        width: u16,
        metrics: &mut ParseMetrics,
    ) -> (Vec<Line<'static>>, Vec<LineExtractMeta>) {
        let mut result = Vec::new();
        let mut extract_meta = Vec::new();
        let margin = if width > 4 { "  " } else { "" };
        let margin_cols = margin.len();
        let blank_meta = || LineExtractMeta::Text {
            prefix_cols: 0,
            text: String::new(),
        };
        match &block.kind {
            BlockKind::User => {
                let (lines, meta) = format_user_block_lines(&block.content, width);
                result.extend(lines);
                extract_meta.extend(meta);
            }
            BlockKind::Assistant => {
                let content_width = (width as usize).saturating_sub(margin_cols);
                let lines = if block.consolidated {
                    finalize_assistant_ast(block, metrics);
                    let rendered = block
                        .markdown_ast
                        .as_ref()
                        .map(|ast| {
                            render_segments_to_lines(
                                ast,
                                content_width,
                                &mut block.code_highlighters,
                            )
                        })
                        .unwrap_or_default();
                    if !block.code_highlighters.is_empty() {
                        block.code_highlighters.clear();
                        block.code_highlighters.shrink_to_fit();
                    }
                    rendered
                } else {
                    render_assistant_streaming_lines(block, content_width, metrics)
                };
                for line in lines {
                    let plain: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
                    let is_blank = line.spans.iter().all(|s| s.content.is_empty());
                    result.push(with_left_margin(margin, line.spans));
                    extract_meta.push(LineExtractMeta::Text {
                        prefix_cols: if is_blank { 0 } else { margin_cols },
                        text: plain.trim_end().to_string(),
                    });
                }
                if block.consolidated {
                    if let Some(meta) = &block.turn_meta {
                        let display = crate::ui::labels::model_display_name(&meta.model);
                        let model_label = if display.is_empty() {
                            meta.model.clone()
                        } else {
                            display
                        };
                        let mut meta_parts = Vec::new();
                        if !model_label.is_empty() {
                            meta_parts.push(model_label);
                        }
                        if let Some(d) = meta.duration_seconds.filter(|&d| d > 0.0) {
                            meta_parts.push(format_duration(d));
                            if let Some(tok) = meta.output_tokens.filter(|&t| t > 0) {
                                meta_parts.push(format!("{:.1} tok/s", (tok as f64) / d));
                            }
                        } else if let Some(tok) = meta.output_tokens.filter(|&t| t > 0) {
                            meta_parts.push(format!("{} tok", tok));
                        }
                        if !meta_parts.is_empty() {
                            let meta_text = meta_parts.join(" · ");
                            result.push(Line::from(""));
                            extract_meta.push(blank_meta());
                            result.push(with_left_margin(
                                margin,
                                vec![Span::styled(
                                    meta_text.clone(),
                                    Style::default().fg(TEXT_MUTED),
                                )],
                            ));
                            extract_meta.push(LineExtractMeta::Text {
                                prefix_cols: margin_cols,
                                text: meta_text,
                            });
                        }
                    }
                    result.push(Line::from(""));
                    extract_meta.push(blank_meta());
                }
            }
            BlockKind::Thought => {
                if block.collapsed {
                    result.push(with_left_margin(
                        margin,
                        vec![Span::styled("+ Thought", Style::default().fg(TEXT_MUTED))],
                    ));
                    extract_meta.push(LineExtractMeta::Metadata);
                } else {
                    result.push(with_left_margin(
                        margin,
                        vec![Span::styled("- Thought", Style::default().fg(TEXT_MUTED))],
                    ));
                    extract_meta.push(LineExtractMeta::Metadata);
                    result.push(Line::from(""));
                    extract_meta.push(blank_meta());
                    let wrapped = wrap_text_utf8(
                        &block.content,
                        (width as usize).saturating_sub(4 + margin_cols),
                    );
                    for row in wrapped {
                        let text = row.trim_end().to_string();
                        result.push(with_left_margin(
                            margin,
                            vec![
                                Span::styled("│ ", Style::default().fg(BORDER_SUBTLE)),
                                Span::styled(
                                    row,
                                    Style::default()
                                        .fg(TEXT_MUTED)
                                        .add_modifier(Modifier::ITALIC),
                                ),
                            ],
                        ));
                        extract_meta.push(LineExtractMeta::Text {
                            prefix_cols: margin_cols + 2,
                            text,
                        });
                    }
                }
                result.push(Line::from(""));
                extract_meta.push(blank_meta());
            }
            BlockKind::Tool { name, state } => {
                let max_args_len =
                    (width as usize).saturating_sub(name.chars().count() + 25 + margin_cols);
                let clean_args = block
                    .tool_args
                    .as_deref()
                    .map(sanitize_terminal_line)
                    .unwrap_or_default();
                let clamped_args = if clean_args.is_empty() {
                    String::new()
                } else if clean_args.chars().count() > max_args_len && max_args_len > 4 {
                    format!(
                        " ({}...)",
                        clean_args
                            .chars()
                            .take(max_args_len.saturating_sub(4))
                            .collect::<String>()
                    )
                } else {
                    format!(" ({})", clean_args)
                };

                let mut header_spans = Vec::new();
                match state {
                    StepState::Active => {
                        header_spans
                            .push(Span::styled("● ", Style::default().fg(ACCENT_HIGHLIGHT)));
                        header_spans
                            .push(Span::styled("Running ", Style::default().fg(TEXT_MUTED)));
                        header_spans.push(Span::styled(
                            name.clone(),
                            Style::default().fg(TEXT_PRIMARY),
                        ));
                        header_spans.push(Span::styled(
                            format!("{}...", clamped_args),
                            Style::default().fg(TEXT_MUTED),
                        ));
                    }
                    StepState::Done => {
                        header_spans.push(Span::styled("● ", Style::default().fg(ACCENT_PRIMARY)));
                        header_spans.push(Span::styled(
                            name.clone(),
                            Style::default().fg(TEXT_PRIMARY),
                        ));
                        if !clamped_args.is_empty() {
                            header_spans
                                .push(Span::styled(clamped_args, Style::default().fg(TEXT_MUTED)));
                        }
                    }
                    StepState::Error => {
                        header_spans.push(Span::styled("● ", Style::default().fg(Color::Red)));
                        header_spans.push(Span::styled(
                            name.clone(),
                            Style::default().fg(TEXT_PRIMARY),
                        ));
                        if !clamped_args.is_empty() {
                            header_spans
                                .push(Span::styled(clamped_args, Style::default().fg(TEXT_MUTED)));
                        }
                    }
                    StepState::Other => {
                        header_spans.push(Span::styled("● ", Style::default().fg(TEXT_MUTED)));
                        header_spans.push(Span::styled(
                            name.clone(),
                            Style::default().fg(TEXT_PRIMARY),
                        ));
                        if !clamped_args.is_empty() {
                            header_spans
                                .push(Span::styled(clamped_args, Style::default().fg(TEXT_MUTED)));
                        }
                    }
                }
                result.push(with_left_margin(margin, header_spans));
                extract_meta.push(LineExtractMeta::Metadata);

                if !block.collapsed && !block.content.is_empty() {
                    let wrapped = wrap_text_utf8(
                        &block.content,
                        (width as usize).saturating_sub(4 + margin_cols),
                    );
                    for row in wrapped {
                        let text = row.trim_end().to_string();
                        let text_style = if matches!(state, StepState::Error) {
                            Style::default().fg(Color::LightRed)
                        } else {
                            Style::default().fg(TEXT_MUTED)
                        };
                        result.push(with_left_margin(
                            margin,
                            vec![
                                Span::styled("│ ", Style::default().fg(BORDER_SUBTLE)),
                                Span::styled(row, text_style),
                            ],
                        ));
                        extract_meta.push(LineExtractMeta::Text {
                            prefix_cols: margin_cols + 2,
                            text,
                        });
                    }
                }
                result.push(Line::from(""));
                extract_meta.push(blank_meta());
            }
            BlockKind::Error => {
                let wrapped = wrap_text_utf8(
                    &block.content,
                    (width as usize).saturating_sub(9 + margin_cols),
                );
                for (i, row) in wrapped.into_iter().enumerate() {
                    let text = row.trim_end().to_string();
                    let (prefix, extra_cols) = if i == 0 {
                        ("● Error: ", 9)
                    } else {
                        ("│ ", 2)
                    };
                    result.push(with_left_margin(
                        margin,
                        vec![
                            Span::styled(
                                prefix.to_string(),
                                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(row, Style::default().fg(Color::LightRed)),
                        ],
                    ));
                    extract_meta.push(LineExtractMeta::Text {
                        prefix_cols: margin_cols + extra_cols,
                        text,
                    });
                }
                result.push(Line::from(""));
                extract_meta.push(blank_meta());
            }
            BlockKind::Interrupted => {
                result.push(with_left_margin(
                    margin,
                    vec![Span::styled(
                        block.content.clone(),
                        Style::default().fg(TEXT_MUTED),
                    )],
                ));
                extract_meta.push(LineExtractMeta::Text {
                    prefix_cols: margin_cols,
                    text: block.content.trim_end().to_string(),
                });
                result.push(Line::from(""));
                extract_meta.push(blank_meta());
            }
        }
        (result, extract_meta)
    }
}
