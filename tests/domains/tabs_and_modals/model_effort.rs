use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

use frontal::ui::modal::{ModalAction, ModelEffortModal};
use frontal::ui::theme::{ACCENT_PRIMARY, TEXT_MUTED};

use crate::common::{press_key, test_app};

#[test]
fn test_model_effort_selector_two_step_flow() {
    let mut modal = ModelEffortModal::new();
    assert_eq!(modal.selected_model_idx, 0);

    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(modal.handle_key(enter), ModalAction::None);

    let down = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
    modal.handle_key(down);
    assert_eq!(modal.selected_model_idx, 1);

    let left = KeyEvent::new(KeyCode::Left, KeyModifiers::NONE);
    modal.handle_key(left);
    assert_eq!(modal.selected_effort_idx, 1);

    let right = KeyEvent::new(KeyCode::Right, KeyModifiers::NONE);
    modal.handle_key(right);
    assert_eq!(modal.selected_effort_idx, 2);

    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let act = modal.handle_key(enter);
    assert_eq!(
        act,
        ModalAction::SelectModelEffort {
            model: "gemini-4-carbon".to_string(),
            effort: "high".to_string(),
        }
    );
}

#[test]
fn test_model_effort_query_filtering_and_effort_cycling() {
    let mut modal = ModelEffortModal::new();
    modal.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(modal.filtered_indices().len(), modal.scoped_models().len());

    let char_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE);
    let char_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE);
    modal.handle_key(char_s);
    modal.handle_key(char_o);
    assert_eq!(modal.query, "so");

    let filtered = modal.filtered_indices();
    let scoped = modal.scoped_models();
    for &idx in &filtered {
        let m = scoped[idx];
        assert!(m.id.contains("so") || m.name.to_lowercase().contains("so"));
    }

    let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
    modal.handle_key(tab);
    assert_eq!(modal.selected_effort_idx, 0);
    let backtab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE);
    modal.handle_key(backtab);
    assert_eq!(modal.selected_effort_idx, 0);

    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let action = modal.handle_key(enter);
    assert!(matches!(
        action,
        ModalAction::SelectModelEffort {
            ref effort,
            ..
        } if effort == "high"
    ));
}

#[test]
fn test_model_catalog_normalization_and_effort_decoupling() {
    let raw_models = vec![
        (
            "gemini-3.8-flash-high".to_string(),
            "Gemini 3.8 Flash (High)".to_string(),
        ),
        (
            "gemini-3.8-flash-medium".to_string(),
            "Gemini 3.8 Flash (Medium)".to_string(),
        ),
        (
            "gemini-3.8-flash-low".to_string(),
            "Gemini 3.8 Flash (Low)".to_string(),
        ),
        (
            "gpt-oss-120b-medium".to_string(),
            "GPT-OSS 120B (Medium)".to_string(),
        ),
        ("custom-model".to_string(), "Custom Model".to_string()),
    ];

    let mut modal = ModelEffortModal::with_models(raw_models);
    let scoped = modal.scoped_models();
    assert_eq!(scoped.len(), 3);
    assert_eq!(scoped[0].id, "gemini-3.8-flash");
    assert_eq!(scoped[0].name, "Gemini 3.8 Flash");
    assert_eq!(
        scoped[0].supported_efforts,
        vec!["low".to_string(), "medium".to_string(), "high".to_string()]
    );

    assert_eq!(scoped[1].id, "gpt-oss-120b");
    assert_eq!(scoped[1].name, "GPT-OSS 120B");
    assert_eq!(scoped[1].supported_efforts, vec!["medium".to_string()]);

    assert_eq!(scoped[2].id, "custom-model");
    assert_eq!(scoped[2].name, "Custom Model");

    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(modal.handle_key(enter), ModalAction::None);
    let act = modal.handle_key(enter);
    assert_eq!(
        act,
        ModalAction::SelectModelEffort {
            model: "gemini-3.8-flash".to_string(),
            effort: "high".to_string(),
        }
    );

    let down = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
    modal.handle_key(down);
    assert_eq!(modal.selected_model_idx, 1);
    assert_eq!(modal.current_supported_efforts(), &["medium".to_string()]);

    let act2 = modal.handle_key(enter);
    assert_eq!(
        act2,
        ModalAction::SelectModelEffort {
            model: "gpt-oss-120b".to_string(),
            effort: "medium".to_string(),
        }
    );
}

#[test]
fn test_model_effort_modal_rendering_layout_and_slider() {
    let mut modal = ModelEffortModal::new();
    modal.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let backend = TestBackend::new(50, 18);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal.draw(|f| modal.render(f, f.area())).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let mut content = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            content.push_str(buffer[(x, y)].symbol());
        }
        content.push('\n');
    }

    assert!(content.contains("Select Model:"));
    assert!(content.contains("Search:"));
    assert!(content.contains('●'));
    assert!(content.contains('◎'));
    assert!(content.contains('◀'));
    assert!(content.contains('▶'));

    let left = KeyEvent::new(KeyCode::Left, KeyModifiers::NONE);
    modal.handle_key(left);
    assert_eq!(modal.selected_effort_idx, 1);

    terminal.draw(|f| modal.render(f, f.area())).unwrap();
    let buffer2 = terminal.backend().buffer().clone();
    let mut content2 = String::new();
    for y in 0..buffer2.area.height {
        for x in 0..buffer2.area.width {
            content2.push_str(buffer2[(x, y)].symbol());
        }
        content2.push('\n');
    }

    assert!(content2.contains("medium"));

    let segment_colors = |buffer: &ratatui::buffer::Buffer| {
        let mut red = false;
        let mut gray = false;
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                let cell = buffer.cell((x, y)).unwrap();
                if cell.symbol() == "━" {
                    red |= cell.fg == ACCENT_PRIMARY;
                    gray |= cell.fg == TEXT_MUTED;
                }
            }
        }
        (red, gray)
    };

    let (red, gray) = segment_colors(&buffer2);
    assert!(red && gray);

    modal.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    terminal.draw(|f| modal.render(f, f.area())).unwrap();
    let buffer3 = terminal.backend().buffer().clone();
    let (red_low, gray_low) = segment_colors(&buffer3);
    assert!(!red_low);
    assert!(gray_low);
}

#[test]
fn test_model_effort_modal_restores_last_selected_effort_and_model() {
    let raw_models = vec![
        (
            "gemini-3.8-flash".to_string(),
            "Gemini 3.8 Flash".to_string(),
        ),
        ("gemini-4-argon".to_string(), "Gemini 4 Argon".to_string()),
    ];
    let modal = ModelEffortModal::with_models(raw_models)
        .with_initial_selection(Some("gemini-4-argon".to_string()), Some("low".to_string()));

    assert_eq!(modal.selected_model_idx, 1);
    assert_eq!(modal.selected_effort_idx, 0);
    assert_eq!(
        modal.current_supported_efforts()[modal.selected_effort_idx],
        "low"
    );

    let (mut app, session_id) = test_app();
    app.session_manager.set_session_metadata(
        &session_id,
        None,
        None,
        Some("medium".to_string()),
        None,
    );
    app.active_tab_mut().editor.insert_str("/model");
    let enter = press_key(KeyCode::Enter, KeyModifiers::NONE);
    app.handle_terminal_event(enter);

    assert_eq!(app.modals.stack.len(), 1);
    if let Some(frontal::ui::modal::Modal::ModelEffort(ref m)) = app.modals.top() {
        assert_eq!(m.current_effort.as_deref(), Some("medium"));
        assert_eq!(
            m.current_supported_efforts()[m.selected_effort_idx],
            "medium"
        );
    } else {
        panic!("expected ModelEffort modal");
    }
}

#[test]
fn test_model_provider_list_selects_backend_and_shows_provider_in_search() {
    let mut modal = ModelEffortModal::with_models(vec![(
        "gemini-3.8-flash-high".to_string(),
        "Gemini 3.8 Flash (High)".to_string(),
    )]);
    modal.set_opencode_models(vec![(
        "opencode-go/deepseek-v4.1-flash".to_string(),
        "deepseek-v4.1-flash".to_string(),
    )]);
    assert!(modal.showing_providers());
    assert_eq!(modal.providers.len(), 2);
    assert_eq!(modal.providers[0].id, "agy");
    assert_eq!(modal.providers[1].id, "opencode-go");

    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    modal.handle_key(enter);
    assert!(!modal.showing_providers());
    assert_eq!(modal.backend, frontal::config::BackendKind::Agy);
    assert_eq!(modal.scoped_models()[0].id, "gemini-3.8-flash");

    modal.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(modal.showing_providers());
    modal.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    modal.handle_key(enter);
    assert_eq!(modal.backend, frontal::config::BackendKind::OpenCode);
    assert_eq!(
        modal.scoped_models()[0].id,
        "opencode-go/deepseek-v4.1-flash"
    );

    modal.set_query("deep");
    let backend = TestBackend::new(50, 18);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| modal.render(f, f.area())).unwrap();
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect::<String>();
    assert!(rendered.contains("DeepSeek V4.1 Flash"));
    assert!(rendered.contains("OpenCode Go"));
}

#[test]
fn test_opencode_provider_drilldown_and_global_search() {
    let mut modal = ModelEffortModal::with_models(vec![(
        "gemini-3.8-flash-high".to_string(),
        "Gemini".to_string(),
    )]);
    modal.set_opencode_models(vec![
        (
            "opencode-go/deepseek-v4.1-flash".to_string(),
            "deepseek-v4.1-flash".to_string(),
        ),
        (
            "opencode-go/gemini-4-argon".to_string(),
            "gemini-4-argon".to_string(),
        ),
        (
            "opencode/deepseek-v4.1-flash-free".to_string(),
            "deepseek-v4.1-flash-free".to_string(),
        ),
    ]);
    assert!(modal.showing_providers());
    assert_eq!(modal.providers.len(), 3);
    assert_eq!(modal.providers[0].id, "agy");
    assert_eq!(modal.providers[1].id, "opencode");
    assert_eq!(modal.providers[1].count, 1);
    assert_eq!(modal.providers[2].id, "opencode-go");
    assert_eq!(modal.providers[2].count, 2);

    modal.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    modal.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    modal.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!modal.showing_providers());
    assert_eq!(modal.scoped_models().len(), 2);
    assert!(modal
        .scoped_models()
        .iter()
        .all(|model| model.id.starts_with("opencode-go/")));

    modal.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(modal.showing_providers());

    modal.set_query("free");
    assert!(!modal.showing_providers());
    let action = modal.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        action,
        ModalAction::SelectModelEffort {
            model: "opencode/deepseek-v4.1-flash-free".to_string(),
            effort: "high".to_string(),
        }
    );

    let mut positioned = ModelEffortModal::with_models(vec![(
        "gemini-3.8-flash-high".to_string(),
        "Gemini".to_string(),
    )]);
    let raw: Vec<(String, String)> = modal
        .models_for_backend(frontal::config::BackendKind::OpenCode)
        .iter()
        .map(|model| (model.id.clone(), model.name.clone()))
        .collect();
    positioned.set_opencode_models(raw);
    let positioned = positioned.with_initial_selection(
        Some("opencode-go/gemini-4-argon".to_string()),
        Some("high".to_string()),
    );
    assert_eq!(positioned.provider.as_deref(), Some("opencode-go"));
    assert!(!positioned.showing_providers());
}

#[test]
fn test_display_names_pretty_print_slugs() {
    use frontal::ui::labels::{model_display_name, prettify_slug, provider_display_name};

    assert_eq!(provider_display_name("agy"), "Antigravity");
    assert_eq!(provider_display_name("opencode"), "OpenCode");
    assert_eq!(provider_display_name("opencode-go"), "OpenCode Go");
    assert_eq!(
        prettify_slug("deepseek-v4.1-flash-free"),
        "DeepSeek V4.1 Flash Free"
    );
    assert_eq!(prettify_slug("gemini-4-argon"), "Gemini 4 Argon");
    assert_eq!(prettify_slug("claude-haiku-5-5"), "Claude Haiku 5.5");
    assert_eq!(prettify_slug("gpt-5.6-luna"), "GPT 5.6 Luna");
    assert_eq!(
        model_display_name("opencode-go/deepseek-v4.1-flash"),
        "DeepSeek V4.1 Flash"
    );
    assert_eq!(
        model_display_name("gemini-3.8-flash-high"),
        "Gemini 3.8 Flash"
    );
}

#[test]
fn test_dialog_select_and_model_effort_case_insensitive_and_unicode_filtering() {
    use frontal::ui::modal::{DialogSelect, SelectItem};

    let items = vec![
        SelectItem::new("id-1", "Sessão Café", 1)
            .with_category("Ações")
            .with_badge("OpenCode"),
        SelectItem::new("id-2", "Gemini 4 Hydrogen", 2).with_shortcut("/model"),
    ];
    let mut dialog = DialogSelect::new("Test", items);
    assert_eq!(dialog.filtered_indices(), vec![0, 1]);

    dialog.query = "café".to_string();
    assert_eq!(dialog.filtered_indices(), vec![0]);

    dialog.query = "CAFÉ".to_string();
    assert_eq!(dialog.filtered_indices(), vec![0]);

    dialog.query = "HYDROGEN".to_string();
    assert_eq!(dialog.filtered_indices(), vec![1]);

    dialog.query = "opencode".to_string();
    assert_eq!(dialog.filtered_indices(), vec![0]);

    let mut modal = ModelEffortModal::with_models(vec![(
        "gemini-3.8-flash-high".to_string(),
        "Gemini".to_string(),
    )]);
    modal.set_opencode_models(vec![
        (
            "opencode-go/deepseek-v4.1-flash".to_string(),
            "DeepSeek Go".to_string(),
        ),
        (
            "opencode/deepseek-v4.1-flash-free".to_string(),
            "DeepSeek Free".to_string(),
        ),
        ("opencode/café-model".to_string(), "Café Model".to_string()),
    ]);

    modal.set_query("FREE");
    assert!(!modal.showing_providers());
    assert_eq!(
        modal.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        ModalAction::SelectModelEffort {
            model: "opencode/deepseek-v4.1-flash-free".to_string(),
            effort: "high".to_string(),
        }
    );

    modal.set_query("CAFÉ");
    assert_eq!(
        modal.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        ModalAction::SelectModelEffort {
            model: "opencode/café-model".to_string(),
            effort: "high".to_string(),
        }
    );

    modal.set_query("");
    assert!(modal.showing_providers());
    modal.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    modal.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!modal.showing_providers());
    assert_eq!(modal.scoped_models().len(), 2);
    assert!(modal
        .scoped_models()
        .iter()
        .all(|model| model.id.starts_with("opencode/")));
}

#[test]
fn test_model_effort_back_to_providers_preserves_secondary_provider() {
    let mut modal = ModelEffortModal::with_models(vec![(
        "gemini-3.8-flash-high".to_string(),
        "Gemini".to_string(),
    )]);
    modal.set_opencode_models(vec![
        (
            "opencode/deepseek-v4.1-flash-free".to_string(),
            "DeepSeek Free".to_string(),
        ),
        (
            "opencode-go/deepseek-v4.1-flash".to_string(),
            "DeepSeek Go".to_string(),
        ),
    ]);

    modal.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    modal.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    modal.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!modal.showing_providers());
    assert_eq!(modal.provider.as_deref(), Some("opencode-go"));

    modal.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(modal.showing_providers());
    assert_eq!(modal.providers[modal.selected_model_idx].id, "opencode-go");
}
