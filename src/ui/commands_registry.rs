#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandDef {
    pub id: &'static str,
    pub slash: Option<&'static str>,
    pub alias: Option<&'static str>,
    pub title: &'static str,
    pub description: &'static str,
    pub shortcut: &'static str,
    pub in_palette: bool,
    pub autocomplete_order: Option<u8>,
    pub allows_args: bool,
}

pub const COMMANDS: &[CommandDef] = &[
    CommandDef {
        id: "new_tab",
        slash: Some("/new"),
        alias: None,
        title: "New Session Tab",
        description: "Open new session tab",
        shortcut: "Ctrl+T",
        in_palette: true,
        autocomplete_order: Some(2),
        allows_args: false,
    },
    CommandDef {
        id: "close_tab",
        slash: None,
        alias: None,
        title: "Close Session Tab",
        description: "Close active session tab",
        shortcut: "Ctrl+W",
        in_palette: true,
        autocomplete_order: None,
        allows_args: false,
    },
    CommandDef {
        id: "select_model",
        slash: Some("/model"),
        alias: None,
        title: "Select Model & Effort",
        description: "Select model and reasoning effort",
        shortcut: "/model",
        in_palette: true,
        autocomplete_order: Some(3),
        allows_args: true,
    },
    CommandDef {
        id: "select_mode",
        slash: Some("/mode"),
        alias: None,
        title: "Select Execution Mode",
        description: "Switch execution mode",
        shortcut: "/mode",
        in_palette: true,
        autocomplete_order: Some(4),
        allows_args: true,
    },
    CommandDef {
        id: "resume_session",
        slash: Some("/resume"),
        alias: None,
        title: "Resume Past Session",
        description: "Resume past session from history",
        shortcut: "/resume",
        in_palette: true,
        autocomplete_order: Some(5),
        allows_args: true,
    },
    CommandDef {
        id: "rename_session",
        slash: Some("/rename"),
        alias: None,
        title: "Rename Current Session",
        description: "Rename active session",
        shortcut: "/rename",
        in_palette: true,
        autocomplete_order: Some(6),
        allows_args: true,
    },
    CommandDef {
        id: "view_usage",
        slash: Some("/quota"),
        alias: None,
        title: "View Model Quotas",
        description: "Show model quotas and plan limits",
        shortcut: "/quota",
        in_palette: true,
        autocomplete_order: Some(7),
        allows_args: false,
    },
    CommandDef {
        id: "toggle_sidebar",
        slash: None,
        alias: None,
        title: "Toggle Context Sidebar",
        description: "Toggle context sidebar visibility",
        shortcut: "Ctrl+B",
        in_palette: true,
        autocomplete_order: None,
        allows_args: false,
    },
    CommandDef {
        id: "clear",
        slash: Some("/clear"),
        alias: None,
        title: "Clear Conversation Viewport",
        description: "Clear active conversation",
        shortcut: "/clear",
        in_palette: true,
        autocomplete_order: Some(1),
        allows_args: false,
    },
    CommandDef {
        id: "compact_session",
        slash: Some("/compact"),
        alias: None,
        title: "Compact Conversation Context",
        description: "Compact active conversation context",
        shortcut: "/compact",
        in_palette: true,
        autocomplete_order: Some(8),
        allows_args: false,
    },
    CommandDef {
        id: "quit",
        slash: Some("/quit"),
        alias: Some("/exit"),
        title: "Quit Frontal",
        description: "Quit Frontal",
        shortcut: "Ctrl+Q",
        in_palette: true,
        autocomplete_order: Some(9),
        allows_args: false,
    },
    CommandDef {
        id: "help",
        slash: Some("/help"),
        alias: None,
        title: "Show Available Commands",
        description: "Show available commands",
        shortcut: "/help",
        in_palette: false,
        autocomplete_order: Some(0),
        allows_args: false,
    },
];

pub struct CommandRegistry;

impl CommandRegistry {
    pub fn palette_commands() -> impl Iterator<Item = &'static CommandDef> {
        COMMANDS.iter().filter(|def| def.in_palette)
    }

    pub fn autocomplete_commands() -> Vec<&'static CommandDef> {
        let mut items: Vec<(u8, &'static CommandDef)> = COMMANDS
            .iter()
            .filter_map(|def| def.autocomplete_order.map(|order| (order, def)))
            .collect();
        items.sort_by_key(|(order, _)| *order);
        items.into_iter().map(|(_, def)| def).collect()
    }

    pub fn find_by_slash(cmd: &str) -> Option<&'static CommandDef> {
        COMMANDS
            .iter()
            .find(|def| def.slash == Some(cmd) || def.alias == Some(cmd))
    }

    pub fn help_command_list() -> String {
        let mut names: Vec<&'static str> = Vec::new();
        for def in COMMANDS {
            if let Some(slash) = def.slash {
                names.push(slash);
            }
            if let Some(alias) = def.alias {
                names.push(alias);
            }
        }
        names.join(", ")
    }
}
