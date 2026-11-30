use frontal::protocol::SessionId;
use frontal::session::SessionManager;
use frontal::ui::app::App;
use frontal::ui::modal::{Modal, ModelEffortModal, UsageModal};
use ratatui::backend::TestBackend;
use ratatui::layout::Position;
use ratatui::Terminal;

fn make_app(with_chat_history: bool) -> App {
    let mut sm = SessionManager::new();
    let sid = SessionId::new();
    sm.register_mock_session(sid.clone());
    let mut app = App::new_isolated(sm, sid);
    if with_chat_history {
        app.active_tab_mut().cache.push_user_message("hello");
    }
    app
}

fn draw_cursor_pos(app: &mut App) -> Position {
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    terminal.get_cursor_position().unwrap()
}

#[test]
fn test_terminal_cursor_hidden_when_modals_open_on_welcome_and_chat() {
    let origin = Position::new(0, 0);
    for with_chat in [false, true] {
        let mut app = make_app(with_chat);
        let input_pos = draw_cursor_pos(&mut app);
        assert_ne!(
            input_pos, origin,
            "cursor positioned in input without modal (chat={})",
            with_chat
        );

        app.modals.push(Modal::ModelEffort(ModelEffortModal::new()));
        assert_eq!(
            draw_cursor_pos(&mut app),
            origin,
            "cursor not positioned over /model modal (chat={})",
            with_chat
        );
        app.modals.pop();

        app.modals
            .push(Modal::Usage(Box::new(UsageModal::offline_fallback())));
        assert_eq!(
            draw_cursor_pos(&mut app),
            origin,
            "cursor not positioned over /quota modal (chat={})",
            with_chat
        );
        app.modals.pop();

        app.open_resume_modal(None);
        assert_eq!(
            draw_cursor_pos(&mut app),
            origin,
            "cursor not positioned over /resume modal (chat={})",
            with_chat
        );
        app.modals.pop();

        app.modals
            .push(Modal::Select(frontal::ui::modal::DialogSelect::new(
                "Commands",
                Vec::new(),
            )));
        assert_eq!(
            draw_cursor_pos(&mut app),
            origin,
            "cursor not positioned over command palette (chat={})",
            with_chat
        );
        app.modals.pop();

        assert_eq!(
            draw_cursor_pos(&mut app),
            input_pos,
            "cursor restored after closing modals (chat={})",
            with_chat
        );
    }
}
