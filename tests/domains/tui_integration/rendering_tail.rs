use ratatui::backend::TestBackend;
use ratatui::Terminal;

use frontal::ui::cache::BlockKind;
use frontal::ui::theme::{ACCENT_HIGHLIGHT, BG_SIDEBAR};

use crate::common::test_app;

#[test]
fn test_markdown_output_rendering_no_backticks_and_nested_indent() {
    let (mut app, _) = test_app();
    app.active_tab_mut().cache.push_user_message("check output");
    app.active_tab_mut().cache.append_streaming_delta(
        BlockKind::Assistant,
        "# Title\n\nRun `cargo test`\n\n- Outer\n  - Inner",
    );
    app.active_tab_mut().cache.consolidate_active_turn(None);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let buf = terminal.backend().buffer();
    let rendered: String = buf.content().iter().map(|c| c.symbol()).collect();
    assert!(rendered.contains("cargo test") && !rendered.contains("`cargo test`"));
    assert!(rendered.contains("• Outer") && rendered.contains("  ◦ Inner"));
    assert!(buf
        .content()
        .iter()
        .any(|c| c.bg == BG_SIDEBAR && c.fg == ACCENT_HIGHLIGHT));
}

#[test]
fn test_tui_editor_and_user_message_render_word_aware_wrap() {
    let (mut app, _) = test_app();
    app.active_tab_mut()
        .cache
        .push_user_message("tudo funcionando perfeitamente [Image 1]");
    app.active_tab_mut().editor.insert_str("tudo funcionando ");
    app.active_tab_mut()
        .editor
        .insert_media_attachment("image/png".to_string(), "/tmp/test.png".to_string());

    let mut terminal = Terminal::new(TestBackend::new(26, 20)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let buf = terminal.backend().buffer();
    let mut rows = Vec::new();
    for y in 0..buf.area.height {
        let mut line = String::new();
        for x in 0..buf.area.width {
            line.push_str(buf[(x, y)].symbol());
        }
        rows.push(line);
    }

    let funcionando_rows = rows.iter().filter(|r| r.contains("funcionando")).count();
    assert!(
        funcionando_rows >= 2,
        "expected 'funcionando' intact in both user message and editor, rows: {rows:?}"
    );
    assert!(
        rows.iter().any(|r| r.contains("[Image 1]")),
        "expected intact '[Image 1]' in user message, rows: {rows:?}"
    );
    assert!(
        rows.iter().any(|r| r.contains("[Image #1]")),
        "expected intact '[Image #1]' in editor, rows: {rows:?}"
    );
}
