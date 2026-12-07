use frontal::protocol::{parse_stream_line, percent_decode_utf8, OpenCodeStreamParser};
use frontal::ui::cache::{BlockKind, RenderCache};
use frontal::ui::editor::PromptEditor;

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }
}

fn split_random_utf8_chunks<'a>(rng: &mut SplitMix64, text: &'a str) -> Vec<&'a str> {
    let mut boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    boundaries.push(text.len());
    let mut chunks = Vec::new();
    let mut idx = 0usize;
    while idx + 1 < boundaries.len() {
        let max_step = (boundaries.len() - 1 - idx).min(12);
        let step = 1 + rng.gen_range(max_step);
        let next_idx = idx + step;
        chunks.push(&text[boundaries[idx]..boundaries[next_idx]]);
        idx = next_idx;
    }
    chunks
}

#[test]
fn test_render_cache_streaming_chunk_equivalence_property() {
    let samples = [
        "# Heading\n\nParagraph with **bold**, *italic*, and `inline code`.\n\n```rust\nfn add(a: i32, b: i32) -> i32 { a + b }\n```\n",
        "| Col A | Col B |\n| :--- | :--- |\n| café | 🚀 rocket |\n| alpha | beta |\n",
        "- item 1\n  - nested\n- item 2 with [link][ref]\n\n[ref]: https://example.com\n",
    ];
    let widths = [24u16, 48, 80, 120];
    let mut rng = SplitMix64::new(0xA11C_E501_2345_6789);

    for (sample_idx, doc) in samples.iter().enumerate() {
        let mut baseline = RenderCache::new();
        baseline.push_historical_assistant_message(doc);

        for trial in 0..8 {
            let mut streamed = RenderCache::new();
            for chunk in split_random_utf8_chunks(&mut rng, doc) {
                streamed.append_streaming_delta(BlockKind::Assistant, chunk);
                let w = widths[rng.gen_range(widths.len())];
                let total = streamed.ensure_visual_lines(w);
                assert_eq!(streamed.total_lines(), total);
                assert_eq!(streamed.l2_cached_width(), w);
                assert!(streamed.total_highlighter_checkpoints() <= 512);
            }
            streamed.consolidate_active_turn(None);
            assert!(!streamed.has_unconsolidated_blocks());

            for &w in &widths {
                let base_total = baseline.ensure_visual_lines(w);
                let stream_total = streamed.ensure_visual_lines(w);
                assert_eq!(
                    stream_total, base_total,
                    "chunk equivalence mismatch for sample {} trial {} width {}",
                    sample_idx, trial, w
                );
                assert_eq!(streamed.total_highlighter_checkpoints(), 0);
                let slice = streamed.visible_slice(0, stream_total);
                assert_eq!(slice.len(), stream_total);
                if stream_total > 0 {
                    assert!(streamed.block_index_at_line(stream_total - 1).is_some());
                    assert!(streamed.block_index_at_line(stream_total).is_none());
                }
            }
        }
    }
}

#[test]
fn test_prompt_editor_utf8_and_layout_property() {
    let mut rng = SplitMix64::new(0xE017_0A11_CAFE_BABE);
    let chars = [
        'a', 'z', ' ', '\t', 'é', 'ç', '中', '日', '🦀', '✨', '@', '/',
    ];
    let widths = [1usize, 4, 12, 40, 80, 120];

    for _trial in 0..6 {
        let mut editor = PromptEditor::new();
        for _step in 0..180 {
            match rng.gen_range(10) {
                0..=3 => editor.insert_char(chars[rng.gen_range(chars.len())]),
                4 => editor.insert_newline(),
                5 => editor.backspace(),
                6 => editor.delete_forward(),
                7 => {
                    editor.select_all();
                }
                8 => {
                    editor.delete_to_line_start();
                }
                _ => {
                    let _ = editor.undo();
                }
            }

            assert!(editor.cursor_char() <= editor.len_chars());
            let (row, _col) = editor.cursor_coordinates();
            assert!(row < editor.line_count());
            let w = widths[rng.gen_range(widths.len())];
            let vlines = editor.cached_visual_line_count(w);
            let (vrow, vcol) = editor.cached_visual_cursor_position(w);
            assert!(vlines >= 1);
            assert!(vrow < vlines);
            assert!(vcol <= w);
        }
    }
}

#[test]
fn test_protocol_parsers_panic_free_fuzz_property() {
    let mut rng = SplitMix64::new(0xF022_BEEF_DEAD_C0DE);
    let fragments = [
        "{",
        "}",
        "[",
        "]",
        "\"",
        ":",
        ",",
        "type",
        "content",
        "delta",
        "tool_call",
        "sessionID",
        "ses_123",
        "%ZZ",
        "%20",
        "%E2%9C%93",
        "\\u0000",
        "null",
        "true",
        "12345678901234567890",
        "🦀",
        "\n",
    ];

    for _ in 0..500 {
        let count = 1 + rng.gen_range(12);
        let mut line = String::new();
        for _ in 0..count {
            line.push_str(fragments[rng.gen_range(fragments.len())]);
        }
        let _ = parse_stream_line(&line);
        let _ = OpenCodeStreamParser::parse_line(&line);
        let decoded = percent_decode_utf8(&line);
        assert!(std::str::from_utf8(decoded.as_bytes()).is_ok());
    }
}
