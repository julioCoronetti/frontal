use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

use frontal::core::backend::BackendKind;
use frontal::protocol::{parse_stream_line, EngineEvent, SessionEnvelope};
use frontal::ui::cache::BlockKind;
use frontal::ui::tab::TurnEvent;
use frontal::ui::theme::{ACCENT_HIGHLIGHT, BG_SIDEBAR};

use crate::common::{press_key, render_app, test_app};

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

fn type_and_submit(app: &mut frontal::ui::app::App, cmd: &str) {
    app.active_tab_mut().editor.clear();
    for ch in cmd.chars() {
        let _ = app.handle_terminal_event(press_key(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    if app.popover.is_visible() {
        let _ = app.handle_terminal_event(press_key(KeyCode::Esc, KeyModifiers::NONE));
    }
    let _ = app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE));
}

#[test]
fn test_interactive_real_user_session_visual_invariants() {
    let (mut app, sid) = test_app();
    app.active_tab_mut()
        .cache
        .push_user_message("tudo funcionando perfeitamente");
    app.active_tab_mut().transition_turn(TurnEvent::Submit);

    let _ = app.handle_terminal_event(press_key(KeyCode::Char('b'), KeyModifiers::CONTROL));
    let (term1, screen1) = render_app(&mut app, 110, 24);
    assert!(screen1.contains("Thinking..."));
    assert!(!screen1.contains("Context sidebar"));

    let _ = app.handle_terminal_event(press_key(KeyCode::Char('b'), KeyModifiers::CONTROL));
    let (_, screen2) = render_app(&mut app, 110, 24);
    assert!(screen2.contains("Thinking..."));
    assert!(!screen2.contains("Context sidebar"));

    let buf1 = term1.backend().buffer();
    let input_top_y = (0..buf1.area.height)
        .find(|&y| {
            let row: String = (0..buf1.area.width)
                .map(|x| buf1.cell((x, y)).unwrap().symbol())
                .collect();
            row.contains('┌') && row.contains('┐')
        })
        .expect("expected input border");
    let gap_row: String = (0..buf1.area.width)
        .map(|x| buf1.cell((x, input_top_y - 1)).unwrap().symbol())
        .collect();
    assert!(gap_row.trim().is_empty());

    let tool_ev = parse_stream_line(
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":1,"state":"ACTIVE","step_type":"tool","tool_name":"read_file","tool_info":{"name":"read_file","parameters":{"Path":"README.md"}}}}"#,
    )
    .unwrap()
    .unwrap();
    app.handle_engine_envelope(SessionEnvelope {
        session_id: sid.clone(),
        event: EngineEvent::Stream(Box::new(tool_ev)),
    });
    let (_, screen_tool) = render_app(&mut app, 110, 24);
    assert!(screen_tool.contains("Tool: read_file"));

    let _ = app.handle_terminal_event(press_key(KeyCode::Char('b'), KeyModifiers::CONTROL));
    let (_, screen_tool_after_ctrl_b) = render_app(&mut app, 110, 24);
    assert!(screen_tool_after_ctrl_b.contains("Thinking..."));
    assert!(!screen_tool_after_ctrl_b.contains("Context sidebar"));

    let table_ev = parse_stream_line(
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":2,"state":"ACTIVE","step_type":"agent_response","text_delta":"| Opção | Escopo | Descrição |\n|---|---|---|\n| word-aware | compartilhado | Mantém wrap_user_body intacto |\n"}}"#,
    )
    .unwrap()
    .unwrap();
    app.handle_engine_envelope(SessionEnvelope {
        session_id: sid.clone(),
        event: EngineEvent::Stream(Box::new(table_ev)),
    });
    let done_ev = parse_stream_line(r#"{"event":"result","result":{"conversation_id":"c1"}}"#)
        .unwrap()
        .unwrap();
    app.handle_engine_envelope(SessionEnvelope {
        session_id: sid,
        event: EngineEvent::Stream(Box::new(done_ev)),
    });

    let (_, screen_done) = render_app(&mut app, 80, 24);
    assert!(!screen_done.contains("Thinking..."));
    assert!(screen_done.contains("word-aware"));
    assert!(screen_done.contains("compartilhado"));
    assert!(screen_done.contains("wrap_user_body"));

    type_and_submit(&mut app, "/help");
    let (_, screen_help) = render_app(&mut app, 100, 24);
    assert!(screen_help.contains("● Info: "));
    assert!(screen_help.contains("Frontal v"));
    assert!(!screen_help.contains("Error:"));

    app.active_tab_mut().backend = BackendKind::OpenCode;
    type_and_submit(&mut app, "/compact");
    let (_, screen_compact) = render_app(&mut app, 100, 24);
    assert!(screen_compact.contains("● Info: "));
    assert!(screen_compact.contains("automatically"));
    assert!(!screen_compact.contains("Error:"));
}
