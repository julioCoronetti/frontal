use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::protocol::StepState;
use crate::ui::highlight::IncrementalCodeHighlighter;
use crate::ui::markdown::MarkdownSegment;

pub mod format;
pub mod slice;
mod streaming;
mod user_format;

pub use format::{
    clamp_tool_output, wrap_text_utf8, TOOL_OUTPUT_HEAD_LINES, TOOL_OUTPUT_MAX_LINE_CHARS,
    TOOL_OUTPUT_TAIL_LINES,
};
use streaming::StreamingMarkdownState;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnMeta {
    pub mode: String,
    pub model: String,
    pub duration_seconds: Option<f64>,
    pub output_tokens: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    User,
    Assistant,
    Thought,
    Tool { name: String, state: StepState },
    Error,
    Notice,
    Interrupted,
}

#[derive(Clone)]
pub struct MessageBlock {
    pub id: u64,
    pub kind: BlockKind,
    pub content: String,
    pub revision: u64,
    pub consolidated: bool,
    pub collapsed: bool,
    pub tool_args: Option<String>,
    pub step_index: Option<u64>,
    pub code_highlighters: Vec<IncrementalCodeHighlighter>,
    pub markdown_ast: Option<Vec<MarkdownSegment>>,
    pub(crate) streaming_state: Option<StreamingMarkdownState>,
    pub turn_meta: Option<TurnMeta>,
}

#[derive(Clone, Debug)]
pub enum LineExtractMeta {
    Metadata,
    Text { prefix_cols: usize, text: String },
}

#[derive(Clone, Debug)]
pub struct CachedBlockLines {
    pub width: u16,
    pub revision: u64,
    pub lines: Vec<ratatui::text::Line<'static>>,
    pub extract_meta: Vec<LineExtractMeta>,
}

pub struct RenderCache {
    blocks: Vec<MessageBlock>,
    l2_cache: HashMap<u64, CachedBlockLines>,
    cumulative_lines: Vec<usize>,
    next_block_id: u64,
    cache_hits: u64,
    cache_misses: u64,
    last_width: u16,
    unconsolidated_count: usize,
    markdown_parse_count: u64,
    markdown_parsed_bytes: u64,
}

impl RenderCache {
    pub fn new() -> Self {
        Self {
            blocks: Vec::new(),
            l2_cache: HashMap::new(),
            cumulative_lines: Vec::new(),
            next_block_id: 1,
            cache_hits: 0,
            cache_misses: 0,
            last_width: 80,
            unconsolidated_count: 0,
            markdown_parse_count: 0,
            markdown_parsed_bytes: 0,
        }
    }

    pub fn markdown_parse_count(&self) -> u64 {
        self.markdown_parse_count
    }

    pub fn markdown_parsed_bytes(&self) -> u64 {
        self.markdown_parsed_bytes
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    pub fn blocks(&self) -> &[MessageBlock] {
        &self.blocks
    }

    pub fn push_historical_assistant_message(&mut self, text: &str) -> u64 {
        self.push_historical_assistant_message_with_meta(text, None)
    }

    pub fn push_historical_assistant_message_with_meta(
        &mut self,
        text: &str,
        turn_meta: Option<TurnMeta>,
    ) -> u64 {
        let id = self.next_block_id;
        self.next_block_id += 1;
        self.blocks.push(MessageBlock {
            id,
            kind: BlockKind::Assistant,
            content: text.to_string(),
            revision: 1,
            consolidated: true,
            collapsed: false,
            tool_args: None,
            step_index: None,
            code_highlighters: Vec::new(),
            markdown_ast: None,
            streaming_state: None,
            turn_meta,
        });
        id
    }

    pub fn set_last_assistant_turn_meta(&mut self, meta: TurnMeta) {
        if let Some(block) = self
            .blocks
            .iter_mut()
            .rev()
            .find(|block| matches!(block.kind, BlockKind::Assistant) && block.consolidated)
        {
            block.turn_meta = Some(meta);
            block.revision += 1;
        }
    }

    pub fn push_historical_thought(&mut self, thought: &str) -> u64 {
        let id = self.next_block_id;
        self.next_block_id += 1;
        self.blocks.push(MessageBlock {
            id,
            kind: BlockKind::Thought,
            content: thought.to_string(),
            revision: 1,
            consolidated: true,
            collapsed: true,
            tool_args: None,
            step_index: None,
            code_highlighters: Vec::new(),
            markdown_ast: None,
            streaming_state: None,
            turn_meta: None,
        });
        id
    }

    pub fn push_historical_tool_call(
        &mut self,
        step_index: Option<u64>,
        name: &str,
        args: Option<&str>,
        output: Option<&str>,
    ) -> u64 {
        let id = self.next_block_id;
        self.next_block_id += 1;
        self.blocks.push(MessageBlock {
            id,
            kind: BlockKind::Tool {
                name: name.to_string(),
                state: StepState::Done,
            },
            content: output.map(clamp_tool_output).unwrap_or_default(),
            revision: 1,
            consolidated: true,
            collapsed: true,
            tool_args: args.map(|s| s.to_string()),
            step_index,
            code_highlighters: Vec::new(),
            markdown_ast: None,
            streaming_state: None,
            turn_meta: None,
        });
        id
    }

    pub fn push_user_message(&mut self, text: &str) -> u64 {
        let id = self.next_block_id;
        self.next_block_id += 1;
        self.blocks.push(MessageBlock {
            id,
            kind: BlockKind::User,
            content: text.to_string(),
            revision: 1,
            consolidated: true,
            collapsed: false,
            tool_args: None,
            step_index: None,
            code_highlighters: Vec::new(),
            markdown_ast: None,
            streaming_state: None,
            turn_meta: None,
        });
        id
    }

    pub fn append_streaming_delta(&mut self, kind: BlockKind, delta: &str) -> u64 {
        if let Some(block) = self.blocks.last_mut() {
            if !block.consolidated && block.kind == kind {
                block.content.push_str(delta);
                block.revision += 1;
                block.markdown_ast = None;
                return block.id;
            }
        }
        let id = self.next_block_id;
        self.next_block_id += 1;
        let collapsed = matches!(kind, BlockKind::Thought);
        self.blocks.push(MessageBlock {
            id,
            kind,
            content: delta.to_string(),
            revision: 1,
            consolidated: false,
            collapsed,
            tool_args: None,
            step_index: None,
            code_highlighters: Vec::new(),
            markdown_ast: None,
            streaming_state: None,
            turn_meta: None,
        });
        self.unconsolidated_count += 1;
        id
    }

    pub fn upsert_tool_call(
        &mut self,
        step_index: Option<u64>,
        name: &str,
        state: StepState,
        args: Option<&str>,
        output: Option<&str>,
    ) -> u64 {
        for block in self.blocks.iter_mut().rev() {
            if !block.consolidated {
                let matches = if let Some(idx) = step_index {
                    block.step_index == Some(idx)
                } else if let BlockKind::Tool {
                    name: ref n,
                    state: ref s,
                } = block.kind
                {
                    n == name && *s == StepState::Active
                } else {
                    false
                };

                if matches {
                    block.kind = BlockKind::Tool {
                        name: name.to_string(),
                        state,
                    };
                    if let Some(a) = args {
                        block.tool_args = Some(a.to_string());
                    }
                    if let Some(out) = output {
                        block.content = clamp_tool_output(out);
                    }
                    if state == StepState::Done {
                        block.collapsed = true;
                    }
                    block.revision += 1;
                    return block.id;
                }
            }
        }

        let id = self.next_block_id;
        self.next_block_id += 1;
        let is_collapsed = state == StepState::Done;
        self.blocks.push(MessageBlock {
            id,
            kind: BlockKind::Tool {
                name: name.to_string(),
                state,
            },
            content: output.map(clamp_tool_output).unwrap_or_default(),
            revision: 1,
            consolidated: false,
            collapsed: is_collapsed,
            tool_args: args.map(|s| s.to_string()),
            step_index,
            code_highlighters: Vec::new(),
            markdown_ast: None,
            streaming_state: None,
            turn_meta: None,
        });
        self.unconsolidated_count += 1;
        id
    }

    pub fn update_tool_state(&mut self, name: &str, state: StepState, output: Option<&str>) -> u64 {
        self.upsert_tool_call(None, name, state, None, output)
    }

    pub fn toggle_collapsible_at_line(&mut self, target_line: usize) -> Option<u64> {
        let (idx, local_line) = self.block_index_at_line(target_line)?;
        let block = self.blocks.get_mut(idx)?;
        if local_line == 0 && matches!(block.kind, BlockKind::Tool { .. } | BlockKind::Thought) {
            block.collapsed = !block.collapsed;
            block.revision += 1;
            return Some(block.id);
        }
        None
    }

    pub fn toggle_block_collapsed(&mut self, block_id: u64) -> bool {
        for block in &mut self.blocks {
            if block.id == block_id {
                block.collapsed = !block.collapsed;
                block.revision += 1;
                return block.collapsed;
            }
        }
        false
    }

    pub fn toggle_latest_thought(&mut self) -> Option<u64> {
        for block in self.blocks.iter_mut().rev() {
            if matches!(block.kind, BlockKind::Thought) {
                block.collapsed = !block.collapsed;
                block.revision += 1;
                return Some(block.id);
            }
        }
        None
    }

    pub fn toggle_latest_tool(&mut self) -> Option<u64> {
        for block in self.blocks.iter_mut().rev() {
            if matches!(block.kind, BlockKind::Tool { .. }) {
                block.collapsed = !block.collapsed;
                block.revision += 1;
                return Some(block.id);
            }
        }
        None
    }

    fn push_terminal_notice(&mut self, kind: BlockKind, text: &str) -> u64 {
        let id = self.next_block_id;
        self.next_block_id += 1;
        self.blocks.push(MessageBlock {
            id,
            kind,
            content: text.to_string(),
            revision: 1,
            consolidated: true,
            collapsed: false,
            tool_args: None,
            step_index: None,
            code_highlighters: Vec::new(),
            markdown_ast: None,
            streaming_state: None,
            turn_meta: None,
        });
        id
    }

    pub fn push_error(&mut self, text: &str) -> u64 {
        self.push_terminal_notice(BlockKind::Error, text)
    }

    pub fn push_notice(&mut self, text: &str) -> u64 {
        self.push_terminal_notice(BlockKind::Notice, text)
    }

    pub fn push_interrupted(&mut self) -> u64 {
        self.push_terminal_notice(BlockKind::Interrupted, "Prompt interrupted")
    }

    pub fn consolidate_active_turn_with_meta(
        &mut self,
        fallback_response: Option<&str>,
        meta: Option<TurnMeta>,
    ) {
        let mut has_assistant_content = false;
        let mut last_assistant_idx = None;
        let mut last_unconsolidated_idx = None;
        for (i, block) in self.blocks.iter_mut().enumerate() {
            if !block.consolidated {
                last_unconsolidated_idx = Some(i);
                if matches!(block.kind, BlockKind::Assistant) && !block.content.trim().is_empty() {
                    has_assistant_content = true;
                    last_assistant_idx = Some(i);
                }
                block.consolidated = true;
                block.revision += 1;
                if !block.code_highlighters.is_empty() {
                    block.code_highlighters.clear();
                    block.code_highlighters.shrink_to_fit();
                }
                if let Some(state) = block.streaming_state.as_mut() {
                    state.frozen_lines.clear();
                    state.frozen_lines.shrink_to_fit();
                }
                if block.content.contains("]:") {
                    block.streaming_state = None;
                }
                self.unconsolidated_count = self.unconsolidated_count.saturating_sub(1);
            }
        }
        if !has_assistant_content {
            if let Some(resp) = fallback_response {
                if !resp.trim().is_empty() {
                    let id = self.next_block_id;
                    self.next_block_id += 1;
                    self.blocks.push(MessageBlock {
                        id,
                        kind: BlockKind::Assistant,
                        content: resp.to_string(),
                        revision: 1,
                        consolidated: true,
                        collapsed: false,
                        tool_args: None,
                        step_index: None,
                        code_highlighters: Vec::new(),
                        markdown_ast: None,
                        streaming_state: None,
                        turn_meta: meta.clone(),
                    });
                    return;
                }
            }
        }
        if let Some(idx) = last_assistant_idx.filter(|&i| i + 1 == self.blocks.len()) {
            if let Some(block) = self.blocks.get_mut(idx) {
                block.turn_meta = meta;
            }
        } else if last_unconsolidated_idx.is_some() {
            let has_renderable_meta = meta.as_ref().is_some_and(|m| {
                !m.model.trim().is_empty()
                    || m.duration_seconds.is_some_and(|d| d.is_finite() && d > 0.0)
                    || m.output_tokens.is_some_and(|t| t > 0)
            });
            if has_renderable_meta {
                self.push_historical_assistant_message_with_meta("", meta);
            }
        }
    }

    pub fn consolidate_active_turn(&mut self, fallback_response: Option<&str>) {
        self.consolidate_active_turn_with_meta(fallback_response, None);
    }

    pub fn has_unconsolidated_blocks(&self) -> bool {
        self.unconsolidated_count > 0
    }

    pub fn clear(&mut self) {
        self.blocks.clear();
        self.l2_cache.clear();
        self.cumulative_lines.clear();
        self.unconsolidated_count = 0;
    }
}

impl Default for RenderCache {
    fn default() -> Self {
        Self::new()
    }
}
