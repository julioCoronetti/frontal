use frontal::protocol::{SessionId, StreamEvent};
use frontal::security::{DangerAssessment, RiskCategory};
use frontal::ui::cache::{BlockKind, RenderCache};
use frontal::ui::editor::PromptEditor;
use frontal::ui::highlight::MAX_CHECKPOINTS_PER_HIGHLIGHTER;
use frontal::ui::tab::{TabState, MAX_SUSPENDED_EVENTS};

fn populate_large_session(cache: &mut RenderCache, turns: usize) {
    for i in 0..turns {
        cache.push_user_message(&format!(
            "User prompt {} with enough words to wrap across narrow terminal widths cleanly",
            i
        ));
        if i % 3 == 0 {
            cache.push_historical_thought(&format!(
                "Thought step {} analyzing module boundaries and cache invariants",
                i
            ));
        }
        if i % 4 == 0 {
            cache.push_historical_tool_call(
                Some(i as u64),
                &format!("tool_{}", i),
                Some("{\"arg\":1}"),
                Some("ok\nline2"),
            );
        }
        cache.push_historical_assistant_message(&format!(
            "Assistant response {} explaining deterministic rendering and L1/L2 caching.\n\n```rust\nlet x_{} = {};\n```",
            i, i, i
        ));
    }
}

#[test]
fn test_scale_baseline_thousands_of_blocks_and_steady_viewport() {
    let mut cache = RenderCache::new();
    populate_large_session(&mut cache, 900);
    assert!(cache.blocks_count() >= 2_000);

    let total = cache.ensure_visual_lines(80);
    assert!(total >= cache.blocks_count());

    let misses_after_warm = cache.cache_misses();
    let total_repeat = cache.ensure_visual_lines(80);
    assert_eq!(total_repeat, total);
    assert_eq!(cache.cache_misses() - misses_after_warm, 0);

    let mid = total / 2;
    let slice = cache.visible_slice(mid, 40);
    assert_eq!(slice.len(), 40);

    let extracted = cache.extract_text_range(mid, 0, mid + 3, 20);
    assert!(!extracted.trim().is_empty());

    let before_toggle = cache.cache_misses();
    assert!(cache.toggle_latest_thought().is_some());
    let total_toggled = cache.ensure_visual_lines(80);
    assert_ne!(total_toggled, total);
    assert!(cache.cache_misses() - before_toggle <= 1);
}

#[test]
fn test_scale_baseline_hundreds_of_streaming_deltas_isolated() {
    let mut cache = RenderCache::new();
    populate_large_session(&mut cache, 500);
    assert!(cache.blocks_count() >= 1_000);

    cache.ensure_visual_lines(80);

    for i in 0..300 {
        let before = cache.cache_misses();
        cache.append_streaming_delta(BlockKind::Assistant, &format!(" delta_{}", i));
        cache.ensure_visual_lines(80);
        let delta_misses = cache.cache_misses() - before;
        assert!(
            delta_misses <= 1,
            "Expected at most 1 L2 miss per streaming frame, got {} at delta {}",
            delta_misses,
            i
        );
    }

    let before_burst = cache.cache_misses();
    for i in 0..200 {
        cache.append_streaming_delta(BlockKind::Assistant, &format!(" burst_{}", i));
    }
    let total_after = cache.ensure_visual_lines(80);
    assert!(total_after > 0);
    let burst_misses = cache.cache_misses() - before_burst;
    assert!(
        burst_misses <= 1,
        "Expected at most 1 L2 miss for coalesced delta burst, got {}",
        burst_misses
    );
    let tail_start = total_after.saturating_sub(60);
    let tail_text = cache.extract_text_range(tail_start, 0, total_after.saturating_sub(1), 200);
    assert!(tail_text.contains("delta_299"));
    assert!(tail_text.contains("burst_199"));
}

#[test]
fn test_scale_baseline_resize_sequence_monotonicity() {
    let mut cache = RenderCache::new();
    populate_large_session(&mut cache, 450);
    assert!(cache.blocks_count() >= 1_000);

    let widths = [120u16, 80, 40, 80, 120];
    let mut lines_by_width = Vec::new();

    for &w in &widths {
        let total = cache.ensure_visual_lines(w);
        assert!(total > 0);
        let misses_after = cache.cache_misses();
        let total_steady = cache.ensure_visual_lines(w);
        assert_eq!(total_steady, total);
        assert_eq!(cache.cache_misses() - misses_after, 0);

        let tail_start = total.saturating_sub(25);
        let tail_slice = cache.visible_slice(tail_start, 25);
        assert_eq!(tail_slice.len(), total.min(25));
        lines_by_width.push((w, total));
    }

    let lines_120 = lines_by_width[0].1;
    let lines_80 = lines_by_width[1].1;
    let lines_40 = lines_by_width[2].1;
    assert!(lines_40 > lines_120);
    assert!(lines_40 >= lines_80);
    assert!(lines_80 >= lines_120);
    assert_eq!(lines_by_width[3].1, lines_80);
    assert_eq!(lines_by_width[4].1, lines_120);
}

#[test]
fn test_scale_baseline_thought_streaming_and_consolidate() {
    let mut cache = RenderCache::new();
    populate_large_session(&mut cache, 500);
    let base_blocks = cache.blocks_count();
    assert!(base_blocks >= 1_000);
    cache.ensure_visual_lines(80);

    for i in 0..200 {
        let before = cache.cache_misses();
        cache.append_streaming_delta(BlockKind::Thought, &format!(" step_{}", i));
        cache.ensure_visual_lines(80);
        let delta_misses = cache.cache_misses() - before;
        assert!(
            delta_misses <= 1,
            "Expected at most 1 L2 miss per thought delta, got {} at {}",
            delta_misses,
            i
        );
    }

    assert!(cache.has_unconsolidated_blocks());
    let before_consolidate = cache.cache_misses();
    cache.consolidate_active_turn(Some("final summary"));
    assert!(!cache.has_unconsolidated_blocks());
    assert_eq!(cache.blocks_count(), base_blocks + 2);

    let total_after = cache.ensure_visual_lines(80);
    assert!(total_after > 0);
    assert!(cache.cache_misses() - before_consolidate <= 2);

    let tail_start = total_after.saturating_sub(10);
    let tail_text = cache.extract_text_range(tail_start, 0, total_after.saturating_sub(1), 200);
    assert!(tail_text.contains("final summary"));

    let steady_before = cache.cache_misses();
    cache.ensure_visual_lines(80);
    assert_eq!(cache.cache_misses() - steady_before, 0);
}

#[test]
fn test_scale_baseline_coalesced_and_incremental_markdown_parse() {
    let mut cache = RenderCache::new();
    let paragraph_count = 80usize;
    let mut total_bytes = 0usize;

    let parses_before = cache.markdown_parse_count();
    let bytes_before = cache.markdown_parsed_bytes();

    for i in 0..paragraph_count {
        let para = format!(
            "Paragraph {} with structured **markdown** and `inline_code_{}` to measure incremental prefix freezing.\n\n",
            i, i
        );
        total_bytes += para.len();
        cache.append_streaming_delta(BlockKind::Assistant, &para);
        cache.ensure_visual_lines(80);
    }

    let parsed_bytes_stream = cache.markdown_parsed_bytes() - bytes_before;
    assert!(
        parsed_bytes_stream < (total_bytes as u64) * 4,
        "Expected linear O(M) incremental parsing (< 4x total bytes = {}), got {}",
        total_bytes * 4,
        parsed_bytes_stream
    );

    let burst_parses_before = cache.markdown_parse_count();
    for i in 0..200 {
        cache.append_streaming_delta(BlockKind::Assistant, &format!(" tok_{}", i));
    }
    cache.ensure_visual_lines(80);
    let burst_parses = cache.markdown_parse_count() - burst_parses_before;
    assert!(
        burst_parses <= 2,
        "Expected coalesced burst to parse at most 2 times (freeze + tail), got {}",
        burst_parses
    );
    assert!(cache.markdown_parse_count() > parses_before);
}

#[test]
fn test_scale_baseline_prefix_sum_lookup_and_memory_retention_bounds() {
    let mut cache = RenderCache::new();
    populate_large_session(&mut cache, 450);

    for w in [120u16, 80, 40, 80, 120] {
        let total = cache.ensure_visual_lines(w);
        assert_eq!(cache.total_lines(), total);
        assert_eq!(cache.l2_cached_width(), w);
        assert_eq!(cache.l2_cached_block_count(), cache.blocks_count());
        assert_eq!(cache.total_highlighter_checkpoints(), 0);
        assert_eq!(cache.block_index_at_line(0), Some((0, 0)));
        let (q1_blk, _) = cache.block_index_at_line(total / 4).unwrap();
        let (mid_blk, _) = cache.block_index_at_line(total / 2).unwrap();
        let (q3_blk, _) = cache.block_index_at_line((total * 3) / 4).unwrap();
        let (last_blk, _) = cache.block_index_at_line(total - 1).unwrap();
        assert!(0 < q1_blk && q1_blk < mid_blk && mid_blk < q3_blk && q3_blk < last_blk);
        assert_eq!(last_blk, cache.blocks_count() - 1);
        assert_eq!(cache.block_index_at_line(total), None);
        let full = cache.visible_slice(0, total);
        let mid_off = total / 2;
        assert_eq!(
            cache.visible_slice(mid_off, 10),
            full[mid_off..mid_off + 10]
        );
    }

    let mut editor = PromptEditor::new();
    editor.insert_paste("l1\nl2\nl3\nl4\nl5\nl6\nl7");
    editor.insert_str(" hello world across multiple words");
    let rev_initial = editor.revision();

    for _ in 0..100 {
        let lines = editor.cached_visual_line_count(80);
        let _ = editor.cached_visual_cursor_position(80);
        let _ = editor.cached_text(80);
        assert!(lines >= 1);
    }
    assert_eq!(editor.layout_recompute_count(), 1);

    for _ in 0..50 {
        let _ = editor.cached_visual_line_count(40);
    }
    assert_eq!(editor.layout_recompute_count(), 2);

    editor.insert_char('!');
    assert_ne!(editor.revision(), rev_initial);
    let _ = editor.cached_visual_line_count(40);
    assert_eq!(editor.layout_recompute_count(), 3);

    let mut tab = TabState::new(SessionId::new(), "Tab 1".to_string());
    tab.pending_danger = Some(DangerAssessment {
        category: RiskCategory::RecursiveDeletion,
        command: "rm -rf /".to_string(),
        target: "/".to_string(),
        warning: "test".to_string(),
        tool_name: "run_command".to_string(),
        step_index: Some(1),
    });
    for _ in 0..(MAX_SUSPENDED_EVENTS + 200) {
        tab.apply_stream_event(
            &StreamEvent::Result(Default::default()),
            "Agent",
            "test-model",
            true,
        );
    }
    assert_eq!(tab.suspended_events.len(), MAX_SUSPENDED_EVENTS);
}

#[test]
fn test_scale_baseline_highlighter_cap_and_reference_link_consolidation() {
    let mut cache = RenderCache::new();
    let mut code = String::from("```rust\n");
    for i in 0..600 {
        code.push_str(&format!("let v_{} = {};\n", i, i));
    }
    cache.append_streaming_delta(BlockKind::Assistant, &code);
    cache.ensure_visual_lines(80);
    assert_eq!(
        cache.total_highlighter_checkpoints(),
        MAX_CHECKPOINTS_PER_HIGHLIGHTER
    );

    cache.consolidate_active_turn(None);
    assert_eq!(cache.total_highlighter_checkpoints(), 0);

    let mut link_cache = RenderCache::new();
    link_cache.append_streaming_delta(
        BlockKind::Assistant,
        "See [Frontal Docs][ref] for details.\n\nMiddle paragraph.\n\n",
    );
    link_cache.ensure_visual_lines(80);
    link_cache.append_streaming_delta(BlockKind::Assistant, "[ref]: https://example.com/frontal\n");
    link_cache.consolidate_active_turn(None);
    let total = link_cache.ensure_visual_lines(80);
    let rendered = link_cache.extract_text_range(0, 0, total.saturating_sub(1), 200);
    assert!(rendered.contains("Frontal Docs"));
    assert!(
        !rendered.contains("[ref]"),
        "Reference link should resolve on consolidation, got: {}",
        rendered
    );
}
