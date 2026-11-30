use ratatui::text::Line;

use crate::ui::cache::{LineExtractMeta, RenderCache};

impl RenderCache {
    pub fn block_index_at_line(&self, target_line: usize) -> Option<(usize, usize)> {
        let idx = self
            .cumulative_lines
            .partition_point(|&end| end <= target_line);
        if idx >= self.blocks.len() || idx >= self.cumulative_lines.len() {
            return None;
        }
        let block_start = if idx == 0 {
            0
        } else {
            self.cumulative_lines[idx - 1]
        };
        Some((idx, target_line - block_start))
    }

    pub fn visible_slice(&self, offset: usize, count: usize) -> Vec<Line<'static>> {
        if count == 0 {
            return Vec::new();
        }
        let Some((mut idx, mut local_start)) = self.block_index_at_line(offset) else {
            return Vec::new();
        };
        let mut lines = Vec::with_capacity(count);
        while idx < self.blocks.len() && lines.len() < count {
            if let Some(cached) = self.l2_cache.get(&self.blocks[idx].id) {
                if local_start < cached.lines.len() {
                    let remaining = count - lines.len();
                    let take_end = (local_start + remaining).min(cached.lines.len());
                    lines.extend(cached.lines[local_start..take_end].iter().cloned());
                }
            }
            idx += 1;
            local_start = 0;
        }
        lines
    }

    pub fn total_lines(&self) -> usize {
        self.cumulative_lines.last().copied().unwrap_or(0)
    }

    pub fn cache_hits(&self) -> u64 {
        self.cache_hits
    }

    pub fn cache_misses(&self) -> u64 {
        self.cache_misses
    }

    pub fn blocks_count(&self) -> usize {
        self.blocks.len()
    }

    pub fn l2_cached_block_count(&self) -> usize {
        self.l2_cache.len()
    }

    pub fn l2_cached_width(&self) -> u16 {
        self.last_width
    }

    pub fn total_highlighter_checkpoints(&self) -> usize {
        self.blocks
            .iter()
            .flat_map(|b| b.code_highlighters.iter())
            .map(|hl| hl.checkpoints_count())
            .sum()
    }

    pub fn extract_text_range(
        &self,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    ) -> String {
        let (s_line, s_col, e_line, e_col) =
            if start_line > end_line || (start_line == end_line && start_col > end_col) {
                (end_line, end_col, start_line, start_col)
            } else {
                (start_line, start_col, end_line, end_col)
            };

        let Some((mut idx, mut local_start)) = self.block_index_at_line(s_line) else {
            return String::new();
        };

        let mut extracted = Vec::new();
        let mut current_line = s_line;

        while idx < self.blocks.len() && current_line <= e_line {
            let block = &self.blocks[idx];
            if let Some(cached) = self.l2_cache.get(&block.id) {
                for meta in cached.extract_meta.iter().skip(local_start) {
                    if current_line > e_line {
                        break;
                    }
                    if let LineExtractMeta::Text { prefix_cols, text } = meta {
                        if current_line == s_line || current_line == e_line {
                            let chars: Vec<char> = text.chars().collect();
                            let sc = s_col.saturating_sub(*prefix_cols).min(chars.len());
                            let ec = if e_col <= *prefix_cols {
                                0
                            } else {
                                e_col.saturating_sub(*prefix_cols).min(chars.len())
                            };
                            let slice: String = if current_line == s_line && current_line == e_line
                            {
                                if sc <= ec {
                                    chars[sc..ec].iter().collect()
                                } else {
                                    String::new()
                                }
                            } else if current_line == s_line {
                                chars[sc..].iter().collect()
                            } else {
                                chars[..ec].iter().collect()
                            };
                            extracted.push(slice);
                        } else {
                            extracted.push(text.clone());
                        }
                    }
                    current_line += 1;
                }
            }
            idx += 1;
            local_start = 0;
        }

        while extracted.last().is_some_and(|s| s.trim().is_empty()) {
            extracted.pop();
        }
        let leading = extracted.iter().take_while(|s| s.trim().is_empty()).count();

        let mut sanitized = Vec::new();
        let mut prev_empty = false;
        for line in extracted.into_iter().skip(leading) {
            let is_empty = line.trim().is_empty();
            if is_empty && prev_empty {
                continue;
            }
            prev_empty = is_empty;
            sanitized.push(line);
        }

        sanitized.join("\n")
    }
}
