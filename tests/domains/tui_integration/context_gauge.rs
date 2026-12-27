use ratatui::backend::TestBackend;
use ratatui::style::Color;
use ratatui::Terminal;

use frontal::core::model_spec::{format_compact_tokens, ContextSemaphore, ModelSpec};
use frontal::protocol::TokenUsage;

use crate::common::test_app;

fn row_text(buf: &ratatui::buffer::Buffer, y: u16) -> String {
    (0..buf.area.width)
        .map(|x| buf.cell((x, y)).unwrap().symbol())
        .collect::<Vec<_>>()
        .join("")
}

fn find_dot_color_on_row(buf: &ratatui::buffer::Buffer, y: u16) -> Option<Color> {
    (0..buf.area.width).find_map(|x| {
        let cell = buf.cell((x, y)).unwrap();
        if cell.symbol() == "●" {
            Some(cell.fg)
        } else {
            None
        }
    })
}

#[test]
fn test_footer_context_gauge_visibility_and_sidebar_coupling() {
    let (mut app, _) = test_app();
    app.active_tab_mut().cache.push_user_message("hello");
    app.active_tab_mut().last_turn_usage = Some(TokenUsage {
        input_tokens: 300_000,
        output_tokens: 100_000,
        thinking_tokens: 0,
        cache_read_tokens: 0,
        total_tokens: 400_000,
    });

    let mut wide_terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    wide_terminal.draw(|f| app.render(f)).unwrap();
    let wide_buf = wide_terminal.backend().buffer();
    let wide_footer = row_text(wide_buf, 23);
    assert!(wide_footer.contains("Ctrl+P: Commands"));
    assert!(!wide_footer.contains("●"));
    let sidebar_gauge_row = (0..wide_buf.area.height)
        .map(|y| row_text(wide_buf, y))
        .find(|line| line.contains("● 40% used (400k/1M)"))
        .expect("expected semaphore gauge in sidebar");
    assert!(sidebar_gauge_row.contains("● 40% used (400k/1M)"));

    let mut narrow_terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    narrow_terminal.draw(|f| app.render(f)).unwrap();
    let narrow_footer = row_text(narrow_terminal.backend().buffer(), 23);
    assert!(narrow_footer.contains("Ctrl+P: Commands"));
    assert!(narrow_footer.contains("● 40% (400k/1M)"));

    app.sidebar_visible = false;
    wide_terminal.draw(|f| app.render(f)).unwrap();
    let hidden_sb_footer = row_text(wide_terminal.backend().buffer(), 23);
    assert!(hidden_sb_footer.contains("Ctrl+P: Commands"));
    assert!(hidden_sb_footer.contains("● 40% (400k/1M)"));
}

#[test]
fn test_footer_context_gauge_semaphore_green_yellow_red() {
    let spec = ModelSpec::resolve(&["gemini-3.8-flash"], None, &[]);
    assert_eq!(spec.semaphore(200_000), Some(ContextSemaphore::Green));
    assert_eq!(spec.semaphore(550_000), Some(ContextSemaphore::Yellow));
    assert_eq!(spec.semaphore(760_000), Some(ContextSemaphore::Red));

    let (mut app, _) = test_app();
    app.active_tab_mut().cache.push_user_message("hello");

    let cases = [
        (200_000, Color::Green, "20%"),
        (550_000, Color::Yellow, "55%"),
        (760_000, Color::Red, "76%"),
    ];

    for (tokens, expected_color, expected_pct) in cases {
        app.active_tab_mut().last_turn_usage = Some(TokenUsage {
            input_tokens: tokens,
            output_tokens: 0,
            thinking_tokens: 0,
            cache_read_tokens: 0,
            total_tokens: tokens,
        });
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        let buf = terminal.backend().buffer();
        let footer = row_text(buf, 23);
        assert!(footer.contains(expected_pct), "footer was: {}", footer);
        assert_eq!(find_dot_color_on_row(buf, 23), Some(expected_color));
        if expected_color == Color::Red {
            assert!(
                footer.contains("/compact"),
                "expected /compact hint in red footer, got: {}",
                footer
            );
        } else {
            assert!(
                !footer.contains("/compact"),
                "unexpected /compact hint in non-red footer: {}",
                footer
            );
        }

        let mut wide = Terminal::new(TestBackend::new(120, 24)).unwrap();
        wide.draw(|f| app.render(f)).unwrap();
        let wide_buf = wide.backend().buffer();
        let screen: String = (0..wide_buf.area.height)
            .map(|y| row_text(wide_buf, y))
            .collect::<Vec<_>>()
            .join("\n");
        if expected_color == Color::Red {
            assert!(
                screen.contains("Run /compact"),
                "expected Run /compact in red sidebar"
            );
        } else {
            assert!(
                !screen.contains("Run /compact"),
                "unexpected Run /compact in non-red sidebar"
            );
        }
    }
}

#[test]
fn test_acp_usage_update_used_updates_context_gauge_after_compact() {
    use frontal::core::protocol::acp::{parse_session_update, AcpStreamState};
    use frontal::protocol::{ResultData, ResultEvent, ResultStatus, StreamEvent};

    let (mut app, _) = test_app();
    app.active_tab_mut().cache.push_user_message("/compact");
    app.active_tab_mut().last_turn_usage = Some(TokenUsage {
        input_tokens: 800_000,
        output_tokens: 0,
        thinking_tokens: 0,
        cache_read_tokens: 0,
        total_tokens: 800_000,
    });

    let mut state = AcpStreamState::default();
    let params = serde_json::json!({
        "sessionId": "acp-compact-1",
        "update": {
            "sessionUpdate": "usage_update",
            "size": 1_048_576,
            "used": 48_000
        }
    });
    let event = parse_session_update(&params, &mut state).expect("usage_update event");
    app.active_tab_mut()
        .apply_stream_event(&event, "auto", "gemini-3.8-flash", true);
    assert_eq!(
        app.active_tab()
            .last_turn_usage
            .map(|u| u.effective_total()),
        Some(48_000)
    );
    assert_eq!(app.active_tab().context_window_hint, Some(1_048_576));

    let result_event = StreamEvent::Result(ResultEvent {
        conversation_id: Some("acp-compact-1".into()),
        result: Some(ResultData {
            status: Some(ResultStatus::Success),
            usage: Some(TokenUsage {
                input_tokens: 800_000,
                output_tokens: 5_000,
                thinking_tokens: 0,
                cache_read_tokens: 0,
                total_tokens: 805_000,
            }),
            ..Default::default()
        }),
    });
    app.active_tab_mut()
        .apply_stream_event(&result_event, "auto", "gemini-3.8-flash", true);
    assert_eq!(
        app.active_tab()
            .last_turn_usage
            .map(|u| u.effective_total()),
        Some(48_000)
    );
    assert_eq!(
        app.active_tab().accumulated_usage.effective_total(),
        805_000
    );

    let mut wide = Terminal::new(TestBackend::new(120, 24)).unwrap();
    wide.draw(|f| app.render(f)).unwrap();
    let wide_buf = wide.backend().buffer();
    let sidebar_text: String = (0..wide_buf.area.height)
        .map(|y| row_text(wide_buf, y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(sidebar_text.contains("48,000 tokens"));
    assert!(sidebar_text.contains("(48k/1M)"));
    assert!(!sidebar_text.contains("Run /compact"));

    let mut narrow = Terminal::new(TestBackend::new(80, 24)).unwrap();
    narrow.draw(|f| app.render(f)).unwrap();
    let narrow_buf = narrow.backend().buffer();
    let footer = row_text(narrow_buf, 23);
    assert!(footer.contains("(48k/1M)"), "footer was: {}", footer);
    assert!(!footer.contains("/compact"), "footer was: {}", footer);
    assert_eq!(find_dot_color_on_row(narrow_buf, 23), Some(Color::Green));
}

#[test]
fn test_format_compact_tokens_boundary_rounding() {
    assert_eq!(format_compact_tokens(0), "0");
    assert_eq!(format_compact_tokens(999), "999");
    assert_eq!(format_compact_tokens(1_000), "1k");
    assert_eq!(format_compact_tokens(1_500), "1.5k");
    assert_eq!(format_compact_tokens(9_949), "9.9k");
    assert_eq!(format_compact_tokens(9_950), "10k");
    assert_eq!(format_compact_tokens(9_999), "10k");
    assert_eq!(format_compact_tokens(10_000), "10k");
    assert_eq!(format_compact_tokens(999_499), "999k");
    assert_eq!(format_compact_tokens(999_500), "1M");
    assert_eq!(format_compact_tokens(999_999), "1M");
    assert_eq!(format_compact_tokens(1_000_000), "1M");
    assert_eq!(format_compact_tokens(1_200_000), "1.2M");
}

#[test]
fn test_input_title_mode_badge_visibility_and_backend_suppression() {
    use frontal::config::BackendKind;
    use frontal::ui::theme::ACCENT_RUBY;

    let (mut app, sid) = test_app();
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();

    app.session_manager
        .set_session_metadata(&sid, None, None, None, Some("auto".to_string()));
    terminal.draw(|f| app.render(f)).unwrap();
    let auto_buf = terminal.backend().buffer();
    let auto_text: String = (0..auto_buf.area.height)
        .map(|y| row_text(auto_buf, y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!auto_text.contains("[auto]"));
    assert!(!auto_text.contains("[plan]"));

    app.active_tab_mut().backend = BackendKind::OpenCode;
    app.session_manager
        .set_session_metadata(&sid, None, None, None, Some("plan".to_string()));
    terminal.draw(|f| app.render(f)).unwrap();
    let plan_buf = terminal.backend().buffer();
    let plan_text: String = (0..plan_buf.area.height)
        .map(|y| row_text(plan_buf, y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(plan_text.contains("[plan]"));
    let has_ruby_badge = (0..plan_buf.area.height).any(|y| {
        let line = row_text(plan_buf, y);
        if let Some(col) = line.find("[plan]") {
            plan_buf
                .cell((col as u16 + 1, y))
                .is_some_and(|c| c.fg == ACCENT_RUBY)
        } else {
            false
        }
    });
    assert!(has_ruby_badge);

    app.session_manager.set_session_metadata(
        &sid,
        None,
        None,
        None,
        Some("accept-edits".to_string()),
    );
    terminal.draw(|f| app.render(f)).unwrap();
    let oc_unsupported: String = (0..terminal.backend().buffer().area.height)
        .map(|y| row_text(terminal.backend().buffer(), y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!oc_unsupported.contains("[accept-edits]"));

    app.active_tab_mut().backend = BackendKind::Agy;
    terminal.draw(|f| app.render(f)).unwrap();
    let agy_supported: String = (0..terminal.backend().buffer().area.height)
        .map(|y| row_text(terminal.backend().buffer(), y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(agy_supported.contains("[accept-edits]"));
}

#[test]
fn test_auto_managed_backend_shows_auto_compact_hint_instead_of_run_compact() {
    use frontal::core::backend::BackendKind;

    let (mut app, _) = test_app();
    app.active_tab_mut().cache.push_user_message("hello");
    app.active_tab_mut().last_turn_usage = Some(TokenUsage {
        input_tokens: 760_000,
        output_tokens: 50_000,
        thinking_tokens: 0,
        cache_read_tokens: 0,
        total_tokens: 810_000,
    });

    app.active_tab_mut().backend = BackendKind::OpenCode;
    let mut wide_terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
    wide_terminal.draw(|f| app.render(f)).unwrap();
    let wide_screen: String = (0..wide_terminal.backend().buffer().area.height)
        .map(|y| row_text(wide_terminal.backend().buffer(), y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(wide_screen.contains("Auto-compact near"));
    assert!(!wide_screen.contains("Run /compact"));

    let mut narrow_terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    narrow_terminal.draw(|f| app.render(f)).unwrap();
    let narrow_footer = row_text(narrow_terminal.backend().buffer(), 23);
    assert!(narrow_footer.contains("auto-compact near"));
    assert!(!narrow_footer.contains("/compact"));

    let mut tight_terminal = Terminal::new(TestBackend::new(60, 24)).unwrap();
    tight_terminal.draw(|f| app.render(f)).unwrap();
    let tight_footer = row_text(tight_terminal.backend().buffer(), 23);
    assert!(tight_footer.contains("auto-compact"));
    assert!(!tight_footer.contains("/compact"));

    app.active_tab_mut().backend = BackendKind::Agy;
    wide_terminal.draw(|f| app.render(f)).unwrap();
    let agy_screen: String = (0..wide_terminal.backend().buffer().area.height)
        .map(|y| row_text(wide_terminal.backend().buffer(), y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(agy_screen.contains("Run /compact"));
    assert!(!agy_screen.contains("Auto-compact near"));

    narrow_terminal.draw(|f| app.render(f)).unwrap();
    let agy_footer = row_text(narrow_terminal.backend().buffer(), 23);
    assert!(agy_footer.contains("/compact"));
    assert!(!agy_footer.contains("auto-compact"));
}
