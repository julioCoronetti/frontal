use frontal::protocol::{parse_stream_line, OpenCodeStreamParser};
use frontal::ui::cache::{BlockKind, RenderCache};
use frontal::ui::editor::PromptEditor;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn prop_render_cache_streaming_matches_bulk_append(
        chunks in prop::collection::vec("[a-zA-Z0-9 \n#*`_\\-]{0,24}", 1..12),
        width in 24u16..140u16,
    ) {
        let mut streamed = RenderCache::new();
        let mut combined = String::new();
        for ch in &chunks {
            streamed.append_streaming_delta(BlockKind::Assistant, ch);
            combined.push_str(ch);
        }
        streamed.consolidate_active_turn(None);

        let mut bulk = RenderCache::new();
        bulk.append_streaming_delta(BlockKind::Assistant, &combined);
        bulk.consolidate_active_turn(None);

        let s_total = streamed.ensure_visual_lines(width);
        let b_total = bulk.ensure_visual_lines(width);
        prop_assert_eq!(s_total, b_total);
        prop_assert_eq!(streamed.total_lines(), s_total);
        prop_assert!(!streamed.has_unconsolidated_blocks());
    }

    #[test]
    fn prop_prompt_editor_utf8_and_undo_invariants(
        ops in prop::collection::vec(prop_oneof![
            Just(0u8),
            Just(1u8),
            Just(2u8),
            Just(3u8),
            Just(4u8),
            Just(5u8),
        ], 1..40),
        payload in "[a-z0-9 éãç🚀\n]{1,12}",
    ) {
        let mut ed = PromptEditor::new();
        for op in ops {
            match op {
                0 => ed.insert_str(&payload),
                1 => ed.backspace(),
                2 => ed.move_left(),
                3 => ed.move_right(),
                4 => {
                    let _ = ed.undo();
                }
                _ => ed.insert_newline(),
            }
            prop_assert!(ed.cursor_char() <= ed.len_chars());
            let _ = ed.cached_visual_line_count(40);
        }
    }

    #[test]
    fn prop_protocol_parsers_never_panic_on_arbitrary_lines(
        lines in prop::collection::vec(".*", 1..20),
    ) {
        for line in &lines {
            let _ = parse_stream_line(line);
            let _ = OpenCodeStreamParser::parse_line(line);
        }
    }
}
