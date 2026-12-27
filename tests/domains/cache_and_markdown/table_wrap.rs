use frontal::ui::cache::RenderCache;
use frontal::ui::editor::PromptEditor;
use frontal::ui::markdown::{
    render_markdown_to_lines, wrap_lines_preserving_indent, wrap_styled_spans,
};
use frontal::ui::theme::{ACCENT_RUBY, TEXT_PRIMARY};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

#[test]
fn test_table_cell_wrapping_and_wrap_styled_spans_edge_cases() {
    let md = "| Model | Details |\n|---|---|\n| Gemini | Gemini 4 Neon, Gemini 4 Hydrogen, Orchestrator Pro |\n";
    let mut hl = Vec::new();
    let lines = render_markdown_to_lines(md, 40, true, &mut hl);
    let text_lines: Vec<String> = lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(text_lines.len() > 5);
    let first_w = text_lines[0].chars().count();
    assert!(first_w <= 40);
    for l in &text_lines {
        assert_eq!(l.chars().count(), first_w);
    }
    let body_rows: Vec<&String> = text_lines.iter().filter(|l| l.starts_with('│')).collect();
    assert!(body_rows.iter().all(|l| l.ends_with(" │")));
    let joined = text_lines.join("\n");
    assert!(joined.contains("Gemini 4 Neon"));
    assert!(joined.contains("Orchestrator"));
    assert!(joined.contains("Pro"));

    let narrow_lines = render_markdown_to_lines(md, 5, true, &mut hl);
    let narrow_text: Vec<String> = narrow_lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(!narrow_text.is_empty());
    for l in &narrow_text {
        assert!(l.chars().count() <= 5);
    }

    let nl_wrapped = wrap_styled_spans(
        &[Span::raw("line one\nline two")],
        40,
        &[Span::raw("   Status: ")],
        &[Span::raw("     ")],
    );
    assert_eq!(nl_wrapped.len(), 2);
    let first_text: String = nl_wrapped[0]
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    let second_text: String = nl_wrapped[1]
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(first_text, "   Status: line one");
    assert_eq!(second_text, "     line two");

    let prefix_wrapped = wrap_styled_spans(
        &[Span::raw("superlongword")],
        18,
        &[Span::raw("   Status: ")],
        &[Span::raw("     ")],
    );
    assert_eq!(prefix_wrapped.len(), 2);
    let p2: String = prefix_wrapped[1]
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(p2, "     superlongword");

    let styled_line = vec![Line::from(vec![
        Span::raw("   "),
        Span::styled(
            " ● Global Usage & Tool Stats ",
            Style::default().bg(ACCENT_RUBY).fg(TEXT_PRIMARY),
        ),
    ])];
    let wrapped_badge = wrap_lines_preserving_indent(styled_line, 24);
    assert!(wrapped_badge.len() >= 2);
    let badge_leading_space = wrapped_badge[0]
        .spans
        .iter()
        .find(|s| s.style.bg == Some(ACCENT_RUBY))
        .expect("ruby background span preserved");
    assert!(badge_leading_space.content.starts_with(' '));
}

#[test]
fn test_wrap_tabs_trailing_newlines_single_span_and_codeblock_wrap() {
    let tabbed = wrap_styled_spans(&[Span::raw("a\tb")], 20, &[], &[]);
    let tabbed_text: String = tabbed[0].spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(tabbed_text, "a    b");

    let trailing = wrap_styled_spans(&[Span::raw("foo\n")], 20, &[], &[]);
    assert_eq!(trailing.len(), 2);

    let split = wrap_styled_spans(&[Span::raw("abcdefghij")], 4, &[], &[]);
    assert_eq!(split.len(), 3);
    assert!(split.iter().all(|l| l.spans.len() == 1));
    let joined_split: Vec<String> = split
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert_eq!(joined_split, vec!["abcd", "efgh", "ij"]);

    let md = "```rust\nlet very_long_identifier_name = 1234567890;\n```\n";
    let mut hl = Vec::new();
    let lines = render_markdown_to_lines(md, 16, true, &mut hl);
    let rendered: Vec<String> = lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(rendered.iter().all(|l| l.chars().count() <= 16));
    let bar_lines: Vec<&String> = rendered.iter().filter(|l| l.starts_with("│ ")).collect();
    assert!(bar_lines.len() >= 3);

    let indented_md = "```rust\n    let indented_code_identifier_here = 999;\n```\n";
    let indented_lines = render_markdown_to_lines(indented_md, 24, true, &mut hl);
    let indented_rendered: Vec<String> = indented_lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    let indented_bars: Vec<&String> = indented_rendered
        .iter()
        .filter(|l| l.starts_with("│ "))
        .collect();
    assert!(indented_bars.len() >= 2);
    assert!(indented_bars[1].starts_with("│     "));

    let clamped_tab = wrap_styled_spans(&[Span::raw("\tword")], 2, &[], &[]);
    let first_tab_row: String = clamped_tab[0]
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(first_tab_row, "  ");

    for narrow_w in 1..=2 {
        let narrow_code = render_markdown_to_lines("```rust\nabcd\n```\n", narrow_w, true, &mut hl);
        assert!(narrow_code
            .iter()
            .map(|l| l
                .spans
                .iter()
                .map(|s| s.content.chars().count())
                .sum::<usize>())
            .all(|w| w <= narrow_w));
    }
}

#[test]
fn test_user_message_word_aware_wrap_boundaries() {
    let mut cache = RenderCache::new();
    cache.push_user_message("tudo funcionando bem");
    let total = cache.ensure_visual_lines(16);
    let lines = cache.visible_slice(0, total);
    let text_rows: Vec<String> = lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect();
    assert!(text_rows.iter().all(|r| r.chars().count() <= 16));
    assert!(
        text_rows.iter().any(|r| r.contains("funcionando")),
        "expected 'funcionando' intact on a single line, got: {text_rows:?}"
    );

    let mut long_cache = RenderCache::new();
    long_cache.push_user_message("hi supercalifragilistic end");
    let long_total = long_cache.ensure_visual_lines(14);
    let long_lines = long_cache.visible_slice(0, long_total);
    let long_rows: Vec<String> = long_lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect();
    assert!(long_rows.iter().all(|r| r.chars().count() <= 14));
    assert!(long_rows.iter().any(|r| r.contains("supercalif")));
    assert!(long_rows.iter().any(|r| r.contains("ragilistic")));
    assert!(long_rows.iter().any(|r| r.contains("end")));

    let mut space_cache = RenderCache::new();
    space_cache.push_user_message("  ola    funcionando");
    let space_total = space_cache.ensure_visual_lines(16);
    let space_lines = space_cache.visible_slice(0, space_total);
    let space_rows: Vec<String> = space_lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect();
    assert!(space_rows.iter().any(|r| r.contains("▌   ola")));
    assert!(space_rows.iter().any(|r| r.contains("funcionando")));

    let mut media_cache = RenderCache::new();
    media_cache.push_user_message("veja isso [Image 1] agora");
    let media_total = media_cache.ensure_visual_lines(20);
    let media_lines = media_cache.visible_slice(0, media_total);
    assert!(media_lines
        .iter()
        .any(|l| l.spans.iter().any(|s| s.content.as_ref() == "[Image 1]")));
    let extracted = media_cache.extract_text_range(0, 0, media_total.saturating_sub(1), 20);
    assert!(extracted.contains("[Image 1]"));
    assert!(extracted.contains("agora"));
}

#[test]
fn test_editor_word_aware_wrap_and_cursor_parity() {
    let mut editor = PromptEditor::new();
    editor.insert_str("tudo funcionando bem");
    let w = 12usize;
    let vlines = editor.cached_visual_line_count(w);
    assert_eq!(vlines, 3);
    assert_eq!(editor.cached_visual_cursor_position(w), (2, 3));

    editor.move_home();
    for _ in 0..5 {
        editor.move_right();
    }
    assert_eq!(editor.cached_visual_cursor_position(w), (1, 0));

    editor.move_home();
    for _ in 0..=editor.len_chars() {
        let (vrow, vcol) = editor.cached_visual_cursor_position(w);
        assert!(vrow < vlines);
        assert!(vcol < w);
        editor.move_right();
    }

    let mut oversized = PromptEditor::new();
    oversized.insert_str("supercalifragilistic");
    assert_eq!(oversized.cached_visual_line_count(10), 3);
    assert_eq!(oversized.cached_visual_cursor_position(10), (2, 0));

    let mut spaces = PromptEditor::new();
    spaces.insert_str("ola      mundo");
    let sp_lines = spaces.cached_visual_line_count(8);
    assert_eq!(sp_lines, 2);
    assert_eq!(spaces.cached_visual_cursor_position(8), (1, 6));

    let mut media_ed = PromptEditor::new();
    media_ed.insert_str("olha isso ");
    media_ed.insert_media_attachment("image/png".to_string(), "/tmp/a.png".to_string());
    assert_eq!(media_ed.cached_visual_line_count(15), 2);
    assert_eq!(media_ed.cached_visual_cursor_position(15), (1, 10));
    media_ed.move_left();
    assert_eq!(media_ed.cached_visual_cursor_position(15), (1, 0));
}

#[test]
fn test_table_word_floor_allocation_and_vertical_fallback() {
    let md = "| Opção | Escopo | Descrição |\n|---|---|---|\n| word-aware | compartilhado | Mantém wrap_user_body sem quebrar palavras no meio |\n| mínimo | isolado | Garante legibilidade em larguras médias |\n";
    let mut hl = Vec::new();

    let medium_lines = render_markdown_to_lines(md, 60, true, &mut hl);
    let medium_text: Vec<String> = medium_lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(medium_text[0].starts_with('┌') && medium_text[0].ends_with('┐'));
    assert!(medium_text.iter().all(|l| l.chars().count() <= 60));
    for word in [
        "word-aware",
        "compartilhado",
        "wrap_user_body",
        "mínimo",
        "legibilidade",
    ] {
        assert!(
            medium_text.iter().any(|l| l.contains(word)),
            "expected '{word}' intact in medium grid, got: {medium_text:?}"
        );
    }

    let narrow_lines = render_markdown_to_lines(md, 28, true, &mut hl);
    let narrow_text: Vec<String> = narrow_lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(!narrow_text[0].starts_with('┌'));
    assert!(narrow_text.iter().all(|l| l.chars().count() <= 28));
    for expected in [
        "Opção:",
        "Escopo:",
        "Descrição:",
        "word-aware",
        "compartilhado",
        "wrap_user_body",
        "mínimo",
    ] {
        assert!(
            narrow_text.iter().any(|l| l.contains(expected)),
            "expected '{expected}' intact in vertical fallback, got: {narrow_text:?}"
        );
    }

    let tiny_lines = render_markdown_to_lines(md, 10, true, &mut hl);
    assert!(!tiny_lines.is_empty());
    for l in &tiny_lines {
        let len: usize = l.spans.iter().map(|s| s.content.chars().count()).sum();
        assert!(len <= 10);
    }

    let url_md = "| Opção | Escopo | Link |\n|---|---|---|\n| word-aware | compartilhado | https://example.com/very/long/unbroken/path/exceeding/sixty/chars/index.html |\n";
    let url_lines = render_markdown_to_lines(url_md, 80, true, &mut hl);
    let url_text: Vec<String> = url_lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(url_text[0].starts_with('┌') && url_text[0].ends_with('┐'));
    assert!(url_text.iter().all(|l| l.chars().count() <= 80));
    assert!(url_text.iter().any(|l| l.contains("word-aware")));
    assert!(url_text.iter().any(|l| l.contains("compartilhado")));
}
