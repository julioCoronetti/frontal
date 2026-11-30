use ratatui::text::Line;

use crate::ui::cache::MessageBlock;
use crate::ui::markdown::{
    parse_markdown_segments, render_segments_to_lines_from, MarkdownSegment,
};

#[derive(Clone, Default)]
pub struct StreamingMarkdownState {
    pub(crate) frozen_byte_len: usize,
    pub(crate) frozen_segments: Vec<MarkdownSegment>,
    pub(crate) frozen_lines: Vec<Line<'static>>,
    pub(crate) frozen_lines_width: usize,
    pub(crate) frozen_code_blocks: usize,
}

#[derive(Default)]
pub(crate) struct ParseMetrics {
    pub(crate) parse_count: u64,
    pub(crate) parsed_bytes: u64,
}

fn parse_fence_marker(line: &str) -> Option<(char, usize, bool)> {
    let mut leading_spaces = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch == ' ' && leading_spaces < 3 {
            leading_spaces += 1;
            chars.next();
        } else {
            break;
        }
    }
    let fence_ch = match chars.peek().copied() {
        Some('`') => '`',
        Some('~') => '~',
        _ => return None,
    };
    let mut count = 0usize;
    while let Some(&ch) = chars.peek() {
        if ch == fence_ch {
            count += 1;
            chars.next();
        } else {
            break;
        }
    }
    if count < 3 {
        return None;
    }
    let rest: String = chars.collect();
    let rest_trimmed = rest.trim();
    let is_closing_only = rest_trimmed.is_empty();
    if fence_ch == '`' && rest_trimmed.contains('`') {
        return None;
    }
    Some((fence_ch, count, is_closing_only))
}

fn is_safe_top_level_start(line: &str) -> bool {
    let trimmed_end = line.trim_end_matches(['\r', '\n']);
    if trimmed_end.is_empty() {
        return false;
    }
    let first = match trimmed_end.chars().next() {
        Some(c) => c,
        None => return false,
    };
    if matches!(first, ' ' | '\t' | '>' | '|') {
        return false;
    }
    if trimmed_end.starts_with("- ")
        || trimmed_end.starts_with("-\t")
        || trimmed_end.starts_with("* ")
        || trimmed_end.starts_with("*\t")
        || trimmed_end.starts_with("+ ")
        || trimmed_end.starts_with("+\t")
        || trimmed_end == "-"
        || trimmed_end == "*"
        || trimmed_end == "+"
    {
        return false;
    }
    if trimmed_end.chars().all(|c| c == '=' || c == ' ')
        || trimmed_end.chars().all(|c| c == '-' || c == ' ')
    {
        return false;
    }
    let bytes = trimmed_end.as_bytes();
    let mut digit_end = 0usize;
    while digit_end < bytes.len() && bytes[digit_end].is_ascii_digit() {
        digit_end += 1;
    }
    if digit_end > 0
        && digit_end < bytes.len()
        && matches!(bytes[digit_end], b'.' | b')')
        && matches!(bytes.get(digit_end + 1).copied(), Some(b' ' | b'\t'))
    {
        return false;
    }
    true
}

pub(crate) fn find_safe_freeze_boundary(content: &str, start_offset: usize) -> usize {
    if start_offset >= content.len() {
        return start_offset;
    }
    let slice = &content[start_offset..];
    let mut open_fence: Option<(char, usize)> = None;
    let mut saw_content = false;
    let mut saw_blank = false;
    let mut last_safe = start_offset;
    let mut offset = start_offset;

    for raw_line in slice.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\r', '\n']);
        if let Some((fence_ch, fence_len)) = open_fence {
            if let Some((ch, len, is_closing_only)) = parse_fence_marker(line) {
                if ch == fence_ch && len >= fence_len && is_closing_only {
                    open_fence = None;
                }
            }
            saw_content = true;
            saw_blank = false;
        } else if line.trim().is_empty() {
            if saw_content {
                saw_blank = true;
            }
        } else {
            if saw_blank && is_safe_top_level_start(line) {
                last_safe = offset;
            }
            saw_blank = false;
            saw_content = true;
            if let Some((ch, len, _)) = parse_fence_marker(line) {
                open_fence = Some((ch, len));
            }
        }
        offset += raw_line.len();
    }

    last_safe
}

fn needs_segment_separator(prev: &MarkdownSegment, next: &MarkdownSegment) -> bool {
    !matches!(
        (prev, next),
        (
            MarkdownSegment::ListItem { .. },
            MarkdownSegment::ListItem { .. }
        )
    )
}

fn count_code_blocks(segments: &[MarkdownSegment]) -> usize {
    segments
        .iter()
        .filter(|seg| matches!(seg, MarkdownSegment::CodeBlock { .. }))
        .count()
}

pub(crate) fn render_assistant_streaming_lines(
    block: &mut MessageBlock,
    content_width: usize,
    metrics: &mut ParseMetrics,
) -> Vec<Line<'static>> {
    let state = block
        .streaming_state
        .get_or_insert_with(StreamingMarkdownState::default);

    if state.frozen_byte_len > block.content.len() {
        *state = StreamingMarkdownState::default();
    }

    let new_freeze_end = find_safe_freeze_boundary(&block.content, state.frozen_byte_len);
    if new_freeze_end > state.frozen_byte_len {
        let chunk = &block.content[state.frozen_byte_len..new_freeze_end];
        metrics.parse_count += 1;
        metrics.parsed_bytes += chunk.len() as u64;
        let new_segments = parse_markdown_segments(chunk, true);
        let new_code_blocks = count_code_blocks(&new_segments);

        if state.frozen_lines_width == content_width && !new_segments.is_empty() {
            if let (Some(prev), Some(next)) = (state.frozen_segments.last(), new_segments.first()) {
                if needs_segment_separator(prev, next) {
                    state.frozen_lines.push(Line::from(""));
                }
            }
            let rendered = render_segments_to_lines_from(
                &new_segments,
                content_width,
                &mut block.code_highlighters,
                state.frozen_code_blocks,
            );
            state.frozen_lines.extend(rendered);
        }

        state.frozen_segments.extend(new_segments);
        state.frozen_code_blocks += new_code_blocks;
        state.frozen_byte_len = new_freeze_end;
    }

    if state.frozen_lines_width != content_width {
        state.frozen_lines = if state.frozen_segments.is_empty() {
            Vec::new()
        } else {
            render_segments_to_lines_from(
                &state.frozen_segments,
                content_width,
                &mut block.code_highlighters,
                0,
            )
        };
        state.frozen_lines_width = content_width;
    }

    let tail = &block.content[state.frozen_byte_len..];
    let tail_segments = if tail.is_empty() {
        Vec::new()
    } else {
        metrics.parse_count += 1;
        metrics.parsed_bytes += tail.len() as u64;
        parse_markdown_segments(tail, false)
    };

    let mut out = state.frozen_lines.clone();
    if !tail_segments.is_empty() {
        if let (Some(prev), Some(next)) = (state.frozen_segments.last(), tail_segments.first()) {
            if needs_segment_separator(prev, next) {
                out.push(Line::from(""));
            }
        }
        let tail_lines = render_segments_to_lines_from(
            &tail_segments,
            content_width,
            &mut block.code_highlighters,
            state.frozen_code_blocks,
        );
        out.extend(tail_lines);
    }
    out
}

pub(crate) fn finalize_assistant_ast(block: &mut MessageBlock, metrics: &mut ParseMetrics) {
    if block.markdown_ast.is_some() {
        block.streaming_state = None;
        return;
    }
    let has_ref_def = block.content.contains("]:");
    if let Some(mut state) = block.streaming_state.take() {
        if !has_ref_def && state.frozen_byte_len <= block.content.len() && state.frozen_byte_len > 0
        {
            let tail = &block.content[state.frozen_byte_len..];
            if !tail.is_empty() {
                metrics.parse_count += 1;
                metrics.parsed_bytes += tail.len() as u64;
                state
                    .frozen_segments
                    .extend(parse_markdown_segments(tail, true));
            }
            block.markdown_ast = Some(state.frozen_segments);
            return;
        }
    }
    metrics.parse_count += 1;
    metrics.parsed_bytes += block.content.len() as u64;
    block.markdown_ast = Some(parse_markdown_segments(&block.content, true));
}
