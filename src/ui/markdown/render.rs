use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::wrap::wrap_styled_spans;
use crate::ui::highlight::IncrementalCodeHighlighter;
use crate::ui::markdown::parse::{parse_markdown_segments, MarkdownSegment};
use crate::ui::theme::{
    ACCENT_HIGHLIGHT, ACCENT_PRIMARY, ACCENT_RUBY, BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY,
};

pub fn render_markdown_to_lines(
    markdown_text: &str,
    width: usize,
    consolidated: bool,
    highlighters: &mut Vec<IncrementalCodeHighlighter>,
) -> Vec<Line<'static>> {
    let segments = parse_markdown_segments(markdown_text, consolidated);
    render_segments_to_lines(&segments, width, highlighters)
}

pub fn render_segments_to_lines(
    segments: &[MarkdownSegment],
    width: usize,
    highlighters: &mut Vec<IncrementalCodeHighlighter>,
) -> Vec<Line<'static>> {
    render_segments_to_lines_from(segments, width, highlighters, 0)
}

pub fn render_segments_to_lines_from(
    segments: &[MarkdownSegment],
    width: usize,
    highlighters: &mut Vec<IncrementalCodeHighlighter>,
    start_code_block_idx: usize,
) -> Vec<Line<'static>> {
    let mut output_lines = Vec::new();
    let mut code_block_idx = start_code_block_idx;

    for (idx, segment) in segments.iter().enumerate() {
        if idx > 0
            && !matches!(
                (&segments[idx - 1], segment),
                (
                    MarkdownSegment::ListItem { .. },
                    MarkdownSegment::ListItem { .. }
                )
            )
        {
            output_lines.push(Line::from(""));
        }

        match segment {
            MarkdownSegment::Heading { level, spans } => {
                let h_style = match level {
                    1 => Style::default()
                        .fg(ACCENT_HIGHLIGHT)
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                    2 => Style::default()
                        .fg(ACCENT_PRIMARY)
                        .add_modifier(Modifier::BOLD),
                    3 => Style::default()
                        .fg(TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD),
                    _ => Style::default()
                        .fg(TEXT_MUTED)
                        .add_modifier(Modifier::BOLD | Modifier::ITALIC),
                };
                let styled_spans: Vec<Span<'static>> = spans
                    .iter()
                    .map(|s| Span::styled(s.content.clone(), h_style.patch(s.style)))
                    .collect();
                let empty_prefix = vec![];
                let wrapped = wrap_styled_spans(&styled_spans, width, &empty_prefix, &empty_prefix);
                output_lines.extend(wrapped);
            }
            MarkdownSegment::Paragraph(spans) => {
                let empty_prefix = vec![];
                let wrapped = wrap_styled_spans(spans, width, &empty_prefix, &empty_prefix);
                output_lines.extend(wrapped);
            }
            MarkdownSegment::ListItem {
                depth,
                bullet,
                spans,
            } => {
                let indent = "  ".repeat(depth.saturating_sub(1));
                let mut first_prefix = Vec::new();
                if !indent.is_empty() {
                    first_prefix.push(Span::raw(indent.clone()));
                }
                first_prefix.push(Span::styled(
                    bullet.clone(),
                    Style::default().fg(TEXT_MUTED),
                ));
                let cont_indent = format!("{}{}", indent, " ".repeat(bullet.chars().count()));
                let cont_prefix = vec![Span::raw(cont_indent)];
                let wrapped = wrap_styled_spans(spans, width, &first_prefix, &cont_prefix);
                output_lines.extend(wrapped);
            }
            MarkdownSegment::BlockQuote(spans) => {
                let prefix = vec![Span::styled(
                    "▎ ",
                    Style::default()
                        .fg(ACCENT_RUBY)
                        .add_modifier(Modifier::BOLD),
                )];
                let wrapped = wrap_styled_spans(spans, width, &prefix, &prefix);
                output_lines.extend(wrapped);
            }
            MarkdownSegment::CodeBlock {
                language,
                code,
                is_unclosed,
            } => {
                while highlighters.len() <= code_block_idx {
                    highlighters.push(IncrementalCodeHighlighter::new());
                }
                let highlighted_lines = highlighters[code_block_idx].highlight_code(language, code);
                code_block_idx += 1;

                let border_style = Style::default().fg(BORDER_SUBTLE);
                let max_border_w = width.max(1);
                let lang_label = if language.is_empty() {
                    String::from("code")
                } else {
                    language.clone()
                };
                let status_label = if *is_unclosed { " [streaming...]" } else { "" };
                let top_border: String = format!("┌─ {}{} ─", lang_label, status_label)
                    .chars()
                    .take(max_border_w)
                    .collect();
                output_lines.push(Line::from(vec![Span::styled(top_border, border_style)]));

                if max_border_w > 2 {
                    let bar = Span::styled("│ ", border_style);
                    let inner_code_w = max_border_w - 2;
                    let raw_lines: Vec<Line<'static>> =
                        highlighted_lines.into_iter().map(Line::from).collect();
                    for wrapped in
                        super::wrap::wrap_lines_preserving_indent(raw_lines, inner_code_w)
                    {
                        let mut spans = vec![bar.clone()];
                        spans.extend(wrapped.spans);
                        output_lines.push(Line::from(spans));
                    }
                } else {
                    for hl_spans in highlighted_lines {
                        output_lines.extend(wrap_styled_spans(&hl_spans, max_border_w, &[], &[]));
                    }
                }

                let bottom_border: String = "└────".chars().take(max_border_w).collect();
                output_lines.push(Line::from(vec![Span::styled(bottom_border, border_style)]));
            }
            MarkdownSegment::Table { headers, rows } => {
                let col_count = headers
                    .len()
                    .max(rows.iter().map(|r| r.len()).max().unwrap_or(0));
                if col_count > 0 {
                    let border_style = Style::default().fg(TEXT_MUTED);
                    let header_style = Style::default()
                        .fg(ACCENT_HIGHLIGHT)
                        .add_modifier(Modifier::BOLD);
                    if let Some(col_widths) =
                        compute_table_col_widths(headers, rows, col_count, width)
                    {
                        output_lines.push(build_table_border_line(
                            &col_widths,
                            "┌",
                            "┬",
                            "┐",
                            border_style,
                        ));
                        if !headers.is_empty() {
                            output_lines.extend(build_table_row_lines(
                                headers,
                                &col_widths,
                                border_style,
                                Some(header_style),
                            ));
                            if !rows.is_empty() {
                                output_lines.push(build_table_border_line(
                                    &col_widths,
                                    "├",
                                    "┼",
                                    "┤",
                                    border_style,
                                ));
                            }
                        }
                        for (r_idx, row) in rows.iter().enumerate() {
                            output_lines.extend(build_table_row_lines(
                                row,
                                &col_widths,
                                border_style,
                                None,
                            ));
                            if r_idx + 1 < rows.len() {
                                output_lines.push(build_table_border_line(
                                    &col_widths,
                                    "├",
                                    "┼",
                                    "┤",
                                    border_style,
                                ));
                            }
                        }
                        output_lines.push(build_table_border_line(
                            &col_widths,
                            "└",
                            "┴",
                            "┘",
                            border_style,
                        ));
                    } else {
                        output_lines.extend(render_table_vertical_fallback(
                            headers,
                            rows,
                            col_count,
                            width,
                            border_style,
                            header_style,
                        ));
                    }
                }
            }
            MarkdownSegment::Rule => {
                let rule_len = width.clamp(1, 40);
                output_lines.push(Line::from(vec![Span::styled(
                    "─".repeat(rule_len),
                    Style::default().fg(BORDER_SUBTLE),
                )]));
            }
        }
    }

    output_lines
}

fn cell_longest_word(cell: &[Span<'static>]) -> usize {
    let mut best = 0usize;
    let mut cur = 0usize;
    for sp in cell {
        for ch in sp.content.chars() {
            if ch.is_whitespace() {
                best = best.max(cur);
                cur = 0;
            } else {
                cur += 1;
            }
        }
    }
    best.max(cur)
}

fn compute_table_col_widths(
    headers: &[Vec<Span<'static>>],
    rows: &[Vec<Vec<Span<'static>>>],
    col_count: usize,
    width: usize,
) -> Option<Vec<usize>> {
    let mut natural = vec![4usize; col_count];
    let mut word_floors = vec![3usize; col_count];
    for (i, h) in headers.iter().enumerate().take(col_count) {
        let len: usize = h.iter().map(|s| s.content.chars().count()).sum();
        natural[i] = natural[i].max(len + 2);
        word_floors[i] = word_floors[i].max(cell_longest_word(h) + 2);
    }
    for row in rows {
        for (i, cell) in row.iter().enumerate().take(col_count) {
            let len: usize = cell.iter().map(|s| s.content.chars().count()).sum();
            natural[i] = natural[i].max(len + 2);
            word_floors[i] = word_floors[i].max(cell_longest_word(cell) + 2);
        }
    }
    const MAX_WORD_FLOOR: usize = 26;
    for i in 0..col_count {
        word_floors[i] = word_floors[i].min(natural[i]).min(MAX_WORD_FLOOR);
    }

    let avail = width.saturating_sub(col_count + 1);
    let floor_sum: usize = word_floors.iter().sum();
    if avail == 0 || avail < floor_sum {
        return None;
    }

    let sum_w: usize = natural.iter().sum();
    let target_avail = ((avail * 85) / 100).max(col_count.min(avail));

    if sum_w > avail {
        let mut col_widths = word_floors;
        let extra = avail - floor_sum;
        let needs: Vec<usize> = (0..col_count)
            .map(|i| natural[i].saturating_sub(col_widths[i]))
            .collect();
        let total_need: usize = needs.iter().sum();
        if total_need > 0 && extra > 0 {
            for i in 0..col_count {
                let add = ((needs[i] * extra) / total_need).min(needs[i]);
                col_widths[i] += add;
            }
            let mut remaining = avail.saturating_sub(col_widths.iter().sum::<usize>());
            while remaining > 0 {
                let best_col = (0..col_count)
                    .filter(|&i| col_widths[i] < natural[i])
                    .max_by_key(|&i| natural[i] - col_widths[i]);
                match best_col {
                    Some(i) => {
                        col_widths[i] += 1;
                        remaining -= 1;
                    }
                    None => break,
                }
            }
        }
        Some(col_widths)
    } else if sum_w < target_avail && sum_w > 0 {
        let mut col_widths = natural.clone();
        for (i, w) in col_widths.iter_mut().enumerate() {
            *w = ((natural[i] * target_avail) / sum_w).max(natural[i]);
        }
        let mut cur_sum: usize = col_widths.iter().sum();
        let mut idx = 0;
        while cur_sum < target_avail {
            col_widths[idx % col_count] += 1;
            cur_sum += 1;
            idx += 1;
        }
        Some(col_widths)
    } else {
        Some(natural)
    }
}

fn render_table_vertical_fallback(
    headers: &[Vec<Span<'static>>],
    rows: &[Vec<Vec<Span<'static>>>],
    col_count: usize,
    width: usize,
    border_style: Style,
    header_style: Style,
) -> Vec<Line<'static>> {
    let target_w = width.max(1);
    let cont_prefix: Vec<Span<'static>> = if target_w > 6 {
        vec![Span::raw("  ")]
    } else {
        Vec::new()
    };
    let mut out = Vec::new();
    if rows.is_empty() {
        for h in headers.iter().take(col_count) {
            let styled: Vec<Span<'static>> = h
                .iter()
                .map(|sp| Span::styled(sp.content.clone(), sp.style.patch(header_style)))
                .collect();
            out.extend(wrap_styled_spans(&styled, target_w, &[], &cont_prefix));
        }
        return out;
    }

    let rule = "─".repeat(target_w.clamp(1, 24));
    for (r_idx, row) in rows.iter().enumerate() {
        for i in 0..col_count {
            let mut spans = Vec::new();
            if let Some(h) = headers.get(i) {
                if !h.is_empty() {
                    for sp in h {
                        spans.push(Span::styled(
                            sp.content.clone(),
                            sp.style.patch(header_style),
                        ));
                    }
                    spans.push(Span::styled(": ", border_style));
                }
            }
            if let Some(cell) = row.get(i) {
                spans.extend(cell.iter().cloned());
            }
            out.extend(wrap_styled_spans(&spans, target_w, &[], &cont_prefix));
        }
        if r_idx + 1 < rows.len() {
            out.push(Line::from(vec![Span::styled(rule.clone(), border_style)]));
        }
    }
    out
}

fn build_table_border_line(
    col_widths: &[usize],
    left: &'static str,
    mid: &'static str,
    right: &'static str,
    border_style: Style,
) -> Line<'static> {
    let mut spans = Vec::with_capacity(col_widths.len() * 2 + 1);
    spans.push(Span::styled(left, border_style));
    for (i, &w) in col_widths.iter().enumerate() {
        spans.push(Span::styled("─".repeat(w), border_style));
        if i + 1 < col_widths.len() {
            spans.push(Span::styled(mid, border_style));
        } else {
            spans.push(Span::styled(right, border_style));
        }
    }
    Line::from(spans)
}

fn build_table_row_lines(
    cells: &[Vec<Span<'static>>],
    col_widths: &[usize],
    border_style: Style,
    cell_base_style: Option<Style>,
) -> Vec<Line<'static>> {
    let mut wrapped_cols: Vec<Vec<Vec<Span<'static>>>> = Vec::with_capacity(col_widths.len());
    for (i, &col_w) in col_widths.iter().enumerate() {
        if col_w <= 1 {
            wrapped_cols.push(vec![Vec::new()]);
            continue;
        }
        let max_cell_w = if col_w >= 3 { col_w - 2 } else { 1 };
        if let Some(cell) = cells.get(i) {
            let styled_cell: Vec<Span<'static>> = cell
                .iter()
                .map(|sp| {
                    let style = match cell_base_style {
                        Some(base) => sp.style.patch(base),
                        None => sp.style,
                    };
                    Span::styled(sp.content.clone(), style)
                })
                .collect();
            let lines = wrap_styled_spans(&styled_cell, max_cell_w, &[], &[]);
            wrapped_cols.push(lines.into_iter().map(|l| l.spans).collect());
        } else {
            wrapped_cols.push(vec![Vec::new()]);
        }
    }

    let row_height = wrapped_cols
        .iter()
        .map(|col| col.len())
        .max()
        .unwrap_or(1)
        .max(1);
    let mut out = Vec::with_capacity(row_height);
    for sub_row in 0..row_height {
        let mut spans = vec![Span::styled("│", border_style)];
        for (i, &col_w) in col_widths.iter().enumerate() {
            if col_w == 0 {
                spans.push(Span::styled("│", border_style));
                continue;
            }
            if col_w == 1 {
                spans.push(Span::raw(" "));
                spans.push(Span::styled("│", border_style));
                continue;
            }
            spans.push(Span::raw(" "));
            let max_content_w = col_w - 1;
            let mut used = 0usize;
            if let Some(cell_spans) = wrapped_cols[i].get(sub_row) {
                for sp in cell_spans {
                    used += sp.content.chars().count();
                    spans.push(sp.clone());
                }
            }
            if max_content_w > used {
                spans.push(Span::raw(" ".repeat(max_content_w - used)));
            }
            spans.push(Span::styled("│", border_style));
        }
        out.push(Line::from(spans));
    }
    out
}
