use ropey::Rope;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::protocol::{MediaItem, PromptPayload};

pub use crate::core::media::{extract_pasted_image_path, image_mime_for_path};

mod mutations;
mod navigation;
mod wrap;

pub use mutations::sanitize_paste_text;
pub use wrap::VisualRowSpan;
pub(crate) use wrap::{build_atomic_ranges, visual_cursor_in_rows, wrap_editor_line};

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum EditGroup {
    #[default]
    None,
    Word,
    Whitespace,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PasteId(pub u64);

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ExtmarkId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtmarkKind {
    FileMention { path: String },
    SlashCommand { cmd: String },
    PastePill { id: PasteId, line_count: usize },
    Media { mime_type: String, uri: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extmark {
    pub id: ExtmarkId,
    pub start_char: usize,
    pub end_char: usize,
    pub kind: ExtmarkKind,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TriggerKind {
    File,
    Command,
}

#[derive(Clone, Debug)]
pub struct EditorLayoutCache {
    pub revision: u64,
    pub width: usize,
    pub text: Arc<str>,
    pub visual_line_count: usize,
    pub line_visual_rows: Vec<usize>,
    pub line_wraps: Vec<Vec<VisualRowSpan>>,
}

#[derive(Clone, Debug)]
pub struct EditorSnapshot {
    pub rope: Rope,
    pub cursor_char: usize,
    pub extmarks: Vec<Extmark>,
    pub paste_registry: Arc<HashMap<PasteId, Arc<str>>>,
    pub next_paste_id: u64,
    pub next_extmark_id: u64,
    pub next_media_id: u64,
    pub selection: Option<(usize, usize)>,
}

#[derive(Clone, Default)]
pub struct PromptEditor {
    pub(crate) rope: Rope,
    pub(crate) rope_revision: u64,
    pub(crate) cursor_char: usize,
    pub(crate) extmarks: Vec<Extmark>,
    pub(crate) paste_registry: Arc<HashMap<PasteId, Arc<str>>>,
    pub(crate) next_paste_id: u64,
    pub(crate) next_extmark_id: u64,
    pub(crate) next_media_id: u64,
    pub(crate) undo_stack: VecDeque<EditorSnapshot>,
    pub(crate) selection: Option<(usize, usize)>,
    pub(crate) last_edit_group: EditGroup,
    layout_cache: RefCell<Option<EditorLayoutCache>>,
    layout_recompute_count: Cell<u64>,
}

impl PromptEditor {
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
            rope_revision: 1,
            cursor_char: 0,
            extmarks: Vec::new(),
            paste_registry: Arc::new(HashMap::new()),
            next_paste_id: 1,
            next_extmark_id: 1,
            next_media_id: 1,
            undo_stack: VecDeque::new(),
            selection: None,
            last_edit_group: EditGroup::None,
            layout_cache: RefCell::new(None),
            layout_recompute_count: Cell::new(0),
        }
    }

    pub fn revision(&self) -> u64 {
        self.rope_revision
    }

    pub fn layout_recompute_count(&self) -> u64 {
        self.layout_recompute_count.get()
    }

    pub(crate) fn bump_revision(&mut self) {
        self.rope_revision = self.rope_revision.wrapping_add(1);
    }

    fn ensure_layout_cache(&self, inner_width: usize) {
        let needs_rebuild = match self.layout_cache.borrow().as_ref() {
            Some(cached) => cached.revision != self.rope_revision || cached.width != inner_width,
            None => true,
        };
        if !needs_rebuild {
            return;
        }
        let raw = self.rope.to_string();
        let atomic_ranges = build_atomic_ranges(&self.extmarks);
        let mut line_visual_rows = Vec::new();
        let mut line_wraps = Vec::new();
        let mut total = 0usize;
        let mut line_start_char = 0usize;
        for line in raw.split('\n') {
            let line_len = line.chars().count();
            line_visual_rows.push(total);
            let rows = if inner_width == 0 {
                vec![VisualRowSpan {
                    start_char: 0,
                    end_char: line_len,
                }]
            } else {
                wrap_editor_line(line, line_start_char, &atomic_ranges, inner_width)
            };
            total += rows.len();
            line_wraps.push(rows);
            line_start_char += line_len + 1;
        }
        total = total.max(1);
        *self.layout_cache.borrow_mut() = Some(EditorLayoutCache {
            revision: self.rope_revision,
            width: inner_width,
            text: Arc::from(raw),
            visual_line_count: total,
            line_visual_rows,
            line_wraps,
        });
        self.layout_recompute_count
            .set(self.layout_recompute_count.get().saturating_add(1));
    }

    pub fn cached_visual_line_count(&self, inner_width: usize) -> usize {
        self.ensure_layout_cache(inner_width);
        self.layout_cache
            .borrow()
            .as_ref()
            .map(|c| c.visual_line_count)
            .unwrap_or(1)
    }

    pub fn cached_visual_cursor_position(&self, inner_width: usize) -> (usize, usize) {
        let (cur_line, cur_col) = self.cursor_coordinates();
        if inner_width == 0 {
            return (cur_line, cur_col);
        }
        self.ensure_layout_cache(inner_width);
        let cache = self.layout_cache.borrow();
        let Some(c) = cache.as_ref() else {
            return (0, 0);
        };
        if let (Some(&base_row), Some(rows)) =
            (c.line_visual_rows.get(cur_line), c.line_wraps.get(cur_line))
        {
            let (sub_row, vis_col) = visual_cursor_in_rows(rows, cur_col);
            (base_row + sub_row, vis_col)
        } else {
            (c.visual_line_count, 0)
        }
    }

    pub fn cached_text(&self, inner_width: usize) -> Arc<str> {
        self.ensure_layout_cache(inner_width);
        self.layout_cache
            .borrow()
            .as_ref()
            .map(|c| Arc::clone(&c.text))
            .unwrap_or_else(|| Arc::from(""))
    }

    pub fn snapshot(&self) -> EditorSnapshot {
        EditorSnapshot {
            rope: self.rope.clone(),
            cursor_char: self.cursor_char,
            extmarks: self.extmarks.clone(),
            paste_registry: Arc::clone(&self.paste_registry),
            next_paste_id: self.next_paste_id,
            next_extmark_id: self.next_extmark_id,
            next_media_id: self.next_media_id,
            selection: self.selection,
        }
    }

    pub fn restore_snapshot(&mut self, snap: EditorSnapshot) {
        self.rope = snap.rope;
        self.cursor_char = snap.cursor_char;
        self.extmarks = snap.extmarks;
        self.paste_registry = snap.paste_registry;
        self.next_paste_id = snap.next_paste_id;
        self.next_extmark_id = snap.next_extmark_id;
        self.next_media_id = snap.next_media_id;
        self.selection = snap.selection;
        self.bump_revision();
    }

    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo_stack.pop_back() {
            self.restore_snapshot(prev);
            self.last_edit_group = EditGroup::None;
            true
        } else {
            false
        }
    }

    pub(crate) fn record_undo_snapshot(&mut self) {
        if self.undo_stack.len() >= 100 {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(self.snapshot());
    }

    pub fn select_all(&mut self) {
        if self.rope.len_chars() > 0 {
            self.selection = Some((0, self.rope.len_chars()));
            self.cursor_char = self.rope.len_chars();
        }
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.selection.map(|(a, b)| (a.min(b), a.max(b)))
    }

    pub fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    pub fn selected_text(&self) -> Option<String> {
        let (s, e) = self.selection?;
        let (start, end) = (s.min(e), s.max(e));
        if start >= end || start >= self.rope.len_chars() {
            return None;
        }
        let safe_end = end.min(self.rope.len_chars());
        let mut cloned = self.rope.slice(start..safe_end).to_string();

        let mut sorted_pills: Vec<Extmark> = self
            .extmarks
            .iter()
            .filter(|e| {
                matches!(e.kind, ExtmarkKind::PastePill { .. })
                    && e.start_char >= start
                    && e.end_char <= safe_end
            })
            .cloned()
            .collect();
        sorted_pills.sort_by_key(|e| std::cmp::Reverse(e.start_char));

        for ext in sorted_pills {
            if let ExtmarkKind::PastePill { id, .. } = ext.kind {
                if let Some(payload) = self.paste_registry.get(&id) {
                    let rel_start = ext.start_char - start;
                    let rel_end = ext.end_char - start;
                    if let Some((byte_start, byte_end)) =
                        char_range_to_byte_range(&cloned, rel_start, rel_end)
                    {
                        cloned.replace_range(byte_start..byte_end, payload);
                    }
                }
            }
        }

        if cloned.is_empty() {
            None
        } else {
            Some(cloned)
        }
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }

    pub fn cursor_char(&self) -> usize {
        self.cursor_char
    }

    pub fn cursor_coordinates(&self) -> (usize, usize) {
        if self.rope.len_chars() == 0 {
            return (0, 0);
        }
        let safe_cursor = self.cursor_char.min(self.rope.len_chars());
        let line_idx = self.rope.char_to_line(safe_cursor);
        let line_start_char = self.rope.line_to_char(line_idx);
        let col_idx = safe_cursor.saturating_sub(line_start_char);
        (line_idx, col_idx)
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn extmarks(&self) -> &[Extmark] {
        &self.extmarks
    }

    pub fn take_submitted_expanded(&mut self) -> Option<String> {
        self.take_submitted_payload().map(|p| p.display_for_chat())
    }

    pub fn take_submitted_payload(&mut self) -> Option<PromptPayload> {
        let mut media_exts: Vec<Extmark> = self
            .extmarks
            .iter()
            .filter(|e| matches!(e.kind, ExtmarkKind::Media { .. }))
            .cloned()
            .collect();
        media_exts.sort_by_key(|e| e.start_char);

        let media: Vec<MediaItem> = media_exts
            .iter()
            .filter_map(|e| match &e.kind {
                ExtmarkKind::Media { mime_type, uri } => Some(MediaItem {
                    mime_type: mime_type.clone(),
                    uri: uri.clone(),
                }),
                _ => None,
            })
            .collect();

        let text = self.rope.to_string();
        if text.trim().is_empty() && media.is_empty() {
            self.clear();
            return None;
        }

        let mut cloned_rope = self.rope.clone();
        let mut chat_rope = (!media.is_empty()).then(|| self.rope.clone());
        let mut sorted_extmarks: Vec<Extmark> = self
            .extmarks
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    ExtmarkKind::PastePill { .. } | ExtmarkKind::Media { .. }
                )
            })
            .cloned()
            .collect();
        sorted_extmarks.sort_by_key(|e| std::cmp::Reverse(e.start_char));

        for ext in sorted_extmarks {
            match ext.kind {
                ExtmarkKind::PastePill { id, .. } => {
                    if let Some(payload) = self.paste_registry.get(&id) {
                        cloned_rope.remove(ext.start_char..ext.end_char);
                        cloned_rope.insert(ext.start_char, payload);
                        if let Some(ref mut cr) = chat_rope {
                            cr.remove(ext.start_char..ext.end_char);
                            cr.insert(ext.start_char, payload);
                        }
                    }
                }
                ExtmarkKind::Media { .. } => {
                    cloned_rope.remove(ext.start_char..ext.end_char);
                    if let Some(ref mut cr) = chat_rope {
                        let ordinal = media_exts
                            .iter()
                            .position(|m| m.id == ext.id)
                            .map(|i| i + 1)
                            .unwrap_or(1);
                        let marker = format!("[Image {}]", ordinal);
                        cr.remove(ext.start_char..ext.end_char);
                        cr.insert(ext.start_char, &marker);
                    }
                }
                _ => {}
            }
        }

        let raw_text = cloned_rope.to_string();
        let final_text = if media.is_empty() {
            raw_text
        } else {
            raw_text.trim().to_string()
        };
        if final_text.trim().is_empty() && media.is_empty() {
            self.clear();
            return None;
        }

        let payload = PromptPayload::new(final_text, media);
        let payload = match chat_rope {
            Some(cr) => payload.with_chat_text(cr.to_string().trim().to_string()),
            None => payload,
        };

        self.clear();
        self.undo_stack.clear();
        Some(payload)
    }

    pub fn clear(&mut self) {
        self.rope = Rope::new();
        self.cursor_char = 0;
        self.extmarks.clear();
        self.paste_registry = Arc::new(HashMap::new());
        self.next_media_id = 1;
        self.selection = None;
        self.last_edit_group = EditGroup::None;
        self.bump_revision();
    }
}

fn char_range_to_byte_range(
    text: &str,
    start_char: usize,
    end_char: usize,
) -> Option<(usize, usize)> {
    if start_char > end_char {
        return None;
    }
    let mut byte_start = None;
    let mut byte_end = None;
    let mut count = 0usize;
    for (byte_idx, _) in text.char_indices() {
        if count == start_char {
            byte_start = Some(byte_idx);
        }
        if count == end_char {
            byte_end = Some(byte_idx);
            break;
        }
        count += 1;
    }
    if byte_start.is_none() && start_char == count {
        byte_start = Some(text.len());
    }
    if byte_end.is_none() && end_char == count {
        byte_end = Some(text.len());
    }
    Some((byte_start?, byte_end?))
}
