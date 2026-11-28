use std::ops::{Deref, DerefMut};

use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::layout::Rect;
use ratatui::Frame;

use crate::ui::commands_registry::CommandRegistry;
use crate::ui::modal::select::{DialogSelect, SelectItem, SelectResult};
use crate::ui::modal::ModalAction;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandsModal {
    pub select: DialogSelect<String>,
}

impl Deref for CommandsModal {
    type Target = DialogSelect<String>;

    fn deref(&self) -> &Self::Target {
        &self.select
    }
}

impl DerefMut for CommandsModal {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.select
    }
}

impl Default for CommandsModal {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandsModal {
    pub fn new() -> Self {
        let select_items: Vec<SelectItem<String>> = CommandRegistry::palette_commands()
            .map(|def| {
                SelectItem::new(def.id, def.title, def.id.to_string()).with_shortcut(def.shortcut)
            })
            .collect();

        Self {
            select: DialogSelect::new("Commands", select_items),
        }
    }

    pub fn filtered_indices(&self) -> Vec<usize> {
        self.select.filtered_indices()
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> ModalAction {
        match self.select.handle_key(key) {
            SelectResult::Selected(item) => ModalAction::ExecuteCommand(item.value),
            SelectResult::Cancel => ModalAction::Close,
            SelectResult::None | SelectResult::Deleted(_) => ModalAction::None,
        }
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) -> ModalAction {
        match self.select.handle_mouse(mouse) {
            SelectResult::Selected(item) => ModalAction::ExecuteCommand(item.value),
            SelectResult::Cancel => ModalAction::Close,
            SelectResult::None | SelectResult::Deleted(_) => ModalAction::None,
        }
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        self.select.render(frame, area);
    }
}
