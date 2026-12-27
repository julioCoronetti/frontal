use crate::ui::editor::{Extmark, ExtmarkKind};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct VisualRowSpan {
    pub start_char: usize,
    pub end_char: usize,
}

pub(crate) fn build_atomic_ranges(extmarks: &[Extmark]) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = extmarks
        .iter()
        .filter_map(|ext| match ext.kind {
            ExtmarkKind::Media { .. } | ExtmarkKind::PastePill { .. }
                if ext.start_char < ext.end_char =>
            {
                Some((ext.start_char, ext.end_char))
            }
            _ => None,
        })
        .collect();
    ranges.sort_unstable_by_key(|r| r.0);
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

pub(crate) fn wrap_editor_line(
    line: &str,
    line_start_char: usize,
    atomic_ranges: &[(usize, usize)],
    wrap_w: usize,
) -> Vec<VisualRowSpan> {
    let max_w = wrap_w.max(1);
    let chars: Vec<char> = line.chars().collect();
    let line_len = chars.len();
    if line_len == 0 {
        return vec![VisualRowSpan {
            start_char: 0,
            end_char: 0,
        }];
    }

    let line_end_char = line_start_char.saturating_add(line_len);
    let local_atomics: Vec<(usize, usize)> = atomic_ranges
        .iter()
        .filter_map(|&(s, e)| {
            if e > line_start_char && s < line_end_char {
                Some((
                    s.saturating_sub(line_start_char),
                    e.min(line_end_char).saturating_sub(line_start_char),
                ))
            } else {
                None
            }
        })
        .collect();

    let mut tokens: Vec<(usize, usize, bool)> = Vec::new();
    let mut atomic_idx = 0usize;
    let mut word_start: Option<usize> = None;
    let mut idx = 0usize;

    while idx < line_len {
        while atomic_idx < local_atomics.len() && local_atomics[atomic_idx].1 <= idx {
            atomic_idx += 1;
        }
        if let Some(&(a_start, a_end)) = local_atomics.get(atomic_idx) {
            if idx >= a_start && idx < a_end {
                if let Some(ws) = word_start.take() {
                    tokens.push((ws, idx, false));
                }
                tokens.push((idx, a_end, false));
                idx = a_end;
                continue;
            }
        }
        if chars[idx].is_whitespace() {
            if let Some(ws) = word_start.take() {
                tokens.push((ws, idx, false));
            }
            tokens.push((idx, idx + 1, true));
        } else if word_start.is_none() {
            word_start = Some(idx);
        }
        idx += 1;
    }
    if let Some(ws) = word_start {
        tokens.push((ws, line_len, false));
    }

    let mut rows = Vec::new();
    let mut row_start = 0usize;
    let mut row_len = 0usize;

    for (start, end, is_space) in tokens {
        let tok_len = end - start;
        if is_space {
            if row_len + tok_len <= max_w {
                row_len += tok_len;
            } else {
                rows.push(VisualRowSpan {
                    start_char: row_start,
                    end_char: start,
                });
                row_start = start;
                row_len = tok_len;
            }
        } else if row_len + tok_len <= max_w {
            row_len += tok_len;
        } else {
            if row_len > 0 {
                rows.push(VisualRowSpan {
                    start_char: row_start,
                    end_char: start,
                });
                row_start = start;
            }
            if tok_len <= max_w {
                row_len = tok_len;
            } else {
                let mut pos = start;
                while end - pos > max_w {
                    rows.push(VisualRowSpan {
                        start_char: pos,
                        end_char: pos + max_w,
                    });
                    pos += max_w;
                }
                row_start = pos;
                row_len = end - pos;
            }
        }
    }

    rows.push(VisualRowSpan {
        start_char: row_start,
        end_char: line_len,
    });
    if row_len == max_w {
        rows.push(VisualRowSpan {
            start_char: line_len,
            end_char: line_len,
        });
    }
    rows
}

pub(crate) fn visual_cursor_in_rows(rows: &[VisualRowSpan], cur_col: usize) -> (usize, usize) {
    for (idx, row) in rows.iter().enumerate() {
        if idx + 1 == rows.len() || cur_col < row.end_char {
            return (idx, cur_col.saturating_sub(row.start_char));
        }
    }
    (0, 0)
}
