use crossterm::event::{KeyCode, KeyModifiers};
use frontal::config::BackendKind;
use frontal::infra::transport::{parse_opencode_models_output, EngineConfig};
use frontal::ui::modal::Modal;

use crate::common::{press_key, test_app};

#[test]
fn test_set_backend_models_updates_open_modal_live_and_marks_dirty() {
    let (mut app, _sid) = test_app();
    app.dirty = false;

    app.active_tab_mut().editor.insert_str("/model");
    app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        app.take_model_discovery_retry(),
        vec![BackendKind::Agy, BackendKind::OpenCode]
    );
    app.dirty = false;

    let live_models = vec![
        (
            "gemini-4-neon-high".to_string(),
            "Gemini 4 Neon (High)".to_string(),
        ),
        (
            "gemini-4-neon-medium".to_string(),
            "Gemini 4 Neon (Medium)".to_string(),
        ),
        (
            "gemini-4-neon-low".to_string(),
            "Gemini 4 Neon (Low)".to_string(),
        ),
        (
            "gemini-pro-orchestrator-high".to_string(),
            "Gemini Pro Orchestrator (High)".to_string(),
        ),
    ];
    app.set_backend_models(BackendKind::Agy, live_models);

    assert!(app.dirty);
    let Some(Modal::ModelEffort(modal)) = app.modals.top() else {
        panic!("expected open ModelEffort modal");
    };
    let scoped = modal.scoped_models();
    assert!(scoped.iter().any(|m| {
        m.id == "gemini-4-neon"
            && m.supported_efforts
                == vec!["low".to_string(), "medium".to_string(), "high".to_string()]
    }));
    assert!(scoped.iter().any(|m| m.id == "gemini-pro-orchestrator"));

    app.request_model_discovery_if_incomplete();
    assert_eq!(
        app.take_model_discovery_retry(),
        vec![BackendKind::OpenCode]
    );

    app.set_backend_models(
        BackendKind::OpenCode,
        vec![("openai/gpt-5.4".to_string(), "gpt-5.4".to_string())],
    );
    if let Some(Modal::ModelEffort(modal)) = app.modals.top_mut() {
        modal.set_query("zzz-no-match");
    }
    app.set_backend_models(
        BackendKind::OpenCode,
        vec![("openai/gpt-5.4".to_string(), "gpt-5.4".to_string())],
    );
    let Some(Modal::ModelEffort(modal)) = app.modals.top() else {
        panic!("expected open ModelEffort modal");
    };
    assert_eq!(modal.query, "zzz-no-match");
    app.modals.pop();
    app.active_tab_mut().editor.insert_str("/model");
    app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(app.take_model_discovery_retry().is_empty());
}

#[test]
fn test_parse_agy_models_output_handles_26_entry_real_catalog_and_opencode() {
    let agy_raw = "\
Fetching models...
gemini-4-neon-low\tGemini 4 Neon (Low)
gemini-4-neon-medium\tGemini 4 Neon (Medium)
gemini-4-neon-high\tGemini 4 Neon (High)
gemini-4-carbon-low\tGemini 4 Carbon (Low)
gemini-4-carbon-medium\tGemini 4 Carbon (Medium)
gemini-4-carbon-high\tGemini 4 Carbon (High)
gemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)
gemini-4-hydrogen-medium\tGemini 4 Hydrogen (Medium)
gemini-4-hydrogen-high\tGemini 4 Hydrogen (High)
gemini-pro-orchestrator-low\tGemini Pro Orchestrator (Low)
gemini-pro-orchestrator-medium\tGemini Pro Orchestrator (Medium)
gemini-pro-orchestrator-high\tGemini Pro Orchestrator (High)
gemini-3.8-flash-low\tGemini 3.8 Flash (Low)
gemini-3.8-flash-medium\tGemini 3.8 Flash (Medium)
gemini-3.8-flash-high\tGemini 3.8 Flash (High)
claude-opus-5-5-low\tClaude Opus 5.5 (Low)
claude-opus-5-5-medium\tClaude Opus 5.5 (Medium)
claude-opus-5-5-high\tClaude Opus 5.5 (High)
claude-sonnet-5-5-low\tClaude Sonnet 5.5 (Low)
claude-sonnet-5-5-medium\tClaude Sonnet 5.5 (Medium)
claude-sonnet-5-5-high\tClaude Sonnet 5.5 (High)
claude-haiku-5-5-low\tClaude Haiku 5.5 (Low)
claude-haiku-5-5-medium\tClaude Haiku 5.5 (Medium)
claude-haiku-5-5-high\tClaude Haiku 5.5 (High)
gpt-oss-120b-medium\tGPT-OSS 120B (Medium)
gpt-oss-120b-high\tGPT-OSS 120B (High)
";
    let parsed_agy = EngineConfig::parse_agy_models_output(agy_raw);
    assert_eq!(parsed_agy.len(), 26);
    assert_eq!(parsed_agy[0].0, "gemini-4-neon-low");
    assert_eq!(parsed_agy[25].0, "gpt-oss-120b-high");

    let oc_raw = "openai/gpt-5.4\nanthropic/claude-sonnet-4.5\n";
    let parsed_oc = parse_opencode_models_output(oc_raw);
    assert_eq!(parsed_oc.len(), 2);
    assert_eq!(parsed_oc[0].0, "openai/gpt-5.4");
}
