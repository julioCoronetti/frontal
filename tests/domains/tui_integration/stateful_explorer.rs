use crate::common::{press_key, render_app, test_app};
use crossterm::event::{Event, KeyCode, KeyModifiers};
use frontal::protocol::{parse_stream_line, EngineEvent, SessionEnvelope};
use frontal::ui::app::AppAction;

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

#[derive(Clone, Debug)]
enum UiAction {
    TypeChar(char),
    Backspace,
    Newline,
    ToggleSidebar,
    OpenCommandsModal,
    Escape,
    TabToggleThought,
    ToggleTool,
    Undo,
    SelectAll,
    StreamDelta(usize),
    StreamThought,
    StreamTool(usize),
    TurnComplete,
    Resize(u16, u16),
    RunHelpCommand,
    RunCompactCommand,
}

fn generate_actions(seed: u64, len: usize) -> Vec<UiAction> {
    let mut rng = SplitMix64::new(seed);
    let alphabet = ['a', 'b', ' ', '/', 'x', 'é', '中', '🦀', '#', '`'];
    let sizes = [(24, 10), (48, 16), (80, 24), (120, 36), (160, 48)];
    let mut actions = Vec::with_capacity(len);
    for _ in 0..len {
        let action = match rng.gen_range(17) {
            0 => UiAction::TypeChar(alphabet[rng.gen_range(alphabet.len())]),
            1 => UiAction::Backspace,
            2 => UiAction::Newline,
            3 => UiAction::ToggleSidebar,
            4 => UiAction::OpenCommandsModal,
            5 => UiAction::Escape,
            6 => UiAction::TabToggleThought,
            7 => UiAction::ToggleTool,
            8 => UiAction::Undo,
            9 => UiAction::SelectAll,
            10 => UiAction::StreamDelta(rng.gen_range(4)),
            11 => UiAction::StreamThought,
            12 => UiAction::StreamTool(rng.gen_range(3)),
            13 => UiAction::TurnComplete,
            14 => UiAction::RunHelpCommand,
            15 => UiAction::RunCompactCommand,
            _ => {
                let (w, h) = sizes[rng.gen_range(sizes.len())];
                UiAction::Resize(w, h)
            }
        };
        actions.push(action);
    }
    actions
}

fn dispatch_key(app: &mut frontal::ui::app::App, code: KeyCode, mods: KeyModifiers) {
    if let Some(act) = app.handle_terminal_event(press_key(code, mods)) {
        if !matches!(act, AppAction::Quit) {
            app.apply_sync_action(&act);
        }
    }
}

fn dispatch_json_stream(
    app: &mut frontal::ui::app::App,
    session_id: &frontal::protocol::SessionId,
    raw: &str,
) {
    if let Ok(Some(ev)) = parse_stream_line(raw) {
        app.handle_engine_envelope(SessionEnvelope {
            session_id: session_id.clone(),
            event: EngineEvent::Stream(Box::new(ev)),
        });
    }
}

fn check_sequence(actions: &[UiAction]) -> Result<(), String> {
    let (mut app, session_id) = test_app();
    let mut width = 80u16;
    let mut height = 24u16;
    let delta_jsons = [
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"Hello **world**\n"}}"#,
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":2,"state":"ACTIVE","step_type":"agent_response","text_delta":"```rust\nfn main() {}\n```\n"}}"#,
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":3,"state":"ACTIVE","step_type":"agent_response","text_delta":"- item 1\n- item 2\n"}}"#,
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":4,"state":"ACTIVE","step_type":"agent_response","text_delta":"Unicode: café 🚀\n"}}"#,
    ];
    let tool_jsons = [
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":5,"state":"ACTIVE","step_type":"tool","tool_name":"read_file_0","tool_info":{"name":"read_file_0","parameters":{"path":"src/main.rs"}}}}"#,
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":6,"state":"DONE","step_type":"tool","tool_name":"read_file_1","tool_info":{"name":"read_file_1","output":"ok"}}}"#,
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":7,"state":"ACTIVE","step_type":"tool","tool_name":"read_file_2","tool_info":{"name":"read_file_2"}}}"#,
    ];

    for (step, action) in actions.iter().enumerate() {
        match action {
            UiAction::TypeChar(c) => dispatch_key(&mut app, KeyCode::Char(*c), KeyModifiers::NONE),
            UiAction::Backspace => dispatch_key(&mut app, KeyCode::Backspace, KeyModifiers::NONE),
            UiAction::Newline => dispatch_key(&mut app, KeyCode::Enter, KeyModifiers::SHIFT),
            UiAction::ToggleSidebar => {
                dispatch_key(&mut app, KeyCode::Char('b'), KeyModifiers::CONTROL)
            }
            UiAction::OpenCommandsModal => {
                dispatch_key(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL)
            }
            UiAction::Escape => dispatch_key(&mut app, KeyCode::Esc, KeyModifiers::NONE),
            UiAction::TabToggleThought => dispatch_key(&mut app, KeyCode::Tab, KeyModifiers::NONE),
            UiAction::ToggleTool => dispatch_key(&mut app, KeyCode::BackTab, KeyModifiers::NONE),
            UiAction::Undo => dispatch_key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL),
            UiAction::SelectAll => {
                dispatch_key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL)
            }
            UiAction::StreamDelta(idx) => {
                dispatch_json_stream(&mut app, &session_id, delta_jsons[*idx]);
            }
            UiAction::StreamThought => {
                dispatch_json_stream(
                    &mut app,
                    &session_id,
                    r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":8,"state":"ACTIVE","step_type":"thought","thought":"thinking..."}}"#,
                );
            }
            UiAction::StreamTool(idx) => {
                dispatch_json_stream(&mut app, &session_id, tool_jsons[*idx]);
            }
            UiAction::TurnComplete => {
                dispatch_json_stream(
                    &mut app,
                    &session_id,
                    r#"{"event":"result","result":{"conversation_id":"c1"}}"#,
                );
            }
            UiAction::RunHelpCommand => {
                if app.modals.is_empty() {
                    app.active_tab_mut().editor.clear();
                    app.active_tab_mut().editor.insert_str("/help");
                    dispatch_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
                }
            }
            UiAction::RunCompactCommand => {
                if app.modals.is_empty() {
                    app.active_tab_mut().editor.clear();
                    app.active_tab_mut().editor.insert_str("/compact");
                    dispatch_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
                }
            }
            UiAction::Resize(w, h) => {
                width = *w;
                height = *h;
                if let Some(act) = app.handle_terminal_event(Event::Resize(*w, *h)) {
                    if !matches!(act, AppAction::Quit) {
                        app.apply_sync_action(&act);
                    }
                }
            }
        }

        if step % 3 == 0 {
            let (_term, rendered_text) = render_app(&mut app, width, height);
            for forbidden in [
                "Context sidebar shown",
                "Context sidebar hidden",
                "Selection copied to clipboard",
                "Input cleared",
                "Error: Frontal v",
                "Error: OpenCode compacts",
                "Error: Cannot compact",
                "Error: No active conversation",
            ] {
                if rendered_text.contains(forbidden) {
                    return Err(format!(
                        "step {}: forbidden UI leak '{}' rendered on screen ({}x{})",
                        step, forbidden, width, height
                    ));
                }
            }
        }

        let inner_w = width.saturating_sub(4) as usize;
        if inner_w > 0 {
            let vlines = app.active_tab().editor.cached_visual_line_count(inner_w);
            let (vrow, vcol) = app
                .active_tab()
                .editor
                .cached_visual_cursor_position(inner_w);
            if vlines == 0 || vrow >= vlines || vcol >= inner_w {
                return Err(format!(
                    "step {}: invalid editor visual cursor ({}, {}) for {} lines at width {}",
                    step, vrow, vcol, vlines, inner_w
                ));
            }
        }

        if app.active_tab_index >= app.tab_count() {
            return Err(format!(
                "step {}: active_tab_index {} >= tab_count {}",
                step,
                app.active_tab_index,
                app.tab_count()
            ));
        }

        let tab = app.active_tab();
        if tab.suspended_events.len() > 512 {
            return Err(format!(
                "step {}: suspended_events exceeded cap 512: {}",
                step,
                tab.suspended_events.len()
            ));
        }
        if tab.editor.cursor_char() > tab.editor.len_chars() {
            return Err(format!(
                "step {}: editor cursor {} > len {}",
                step,
                tab.editor.cursor_char(),
                tab.editor.len_chars()
            ));
        }
        if tab.cache.l2_cached_block_count() > tab.cache.blocks_count() {
            return Err(format!(
                "step {}: l2_cached_block_count {} > blocks_count {}",
                step,
                tab.cache.l2_cached_block_count(),
                tab.cache.blocks_count()
            ));
        }
    }

    let _ = render_app(&mut app, width, height);
    Ok(())
}

fn shrink_actions(failing: &[UiAction]) -> Vec<UiAction> {
    let mut current = failing.to_vec();
    let mut changed = true;
    while changed && current.len() > 1 {
        changed = false;
        let mut idx = 0usize;
        while idx < current.len() {
            let mut candidate = current.clone();
            candidate.remove(idx);
            if check_sequence(&candidate).is_err() {
                current = candidate;
                changed = true;
                break;
            }
            idx += 1;
        }
    }
    current
}

#[test]
fn test_stateful_ui_explorer_invariants() {
    let mut seeds = vec![
        0x517C_C1B7_2722_0A95_u64,
        0x9E37_79B9_7F4A_7C15_u64,
        0xD1B5_4A32_D192_ED03_u64,
    ];
    if let Ok(raw) = std::env::var("FRONTAL_SEED") {
        if let Ok(parsed) = raw.parse::<u64>() {
            seeds.push(parsed);
        }
    }

    for seed in seeds {
        let actions = generate_actions(seed, 220);
        if let Err(err) = check_sequence(&actions) {
            let minimal = shrink_actions(&actions);
            panic!(
                "Stateful UI explorer failed for seed {}: {}\nMinimal reproducer ({} steps): {:?}",
                seed,
                err,
                minimal.len(),
                minimal
            );
        }
    }
}
