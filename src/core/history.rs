use serde::{Deserialize, Serialize};

use crate::core::backend::BackendKind;
use crate::core::protocol::TokenUsage;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum TitleSource {
    #[default]
    Default = 0,
    Provisional = 1,
    Semantic = 2,
    Custom = 3,
}

impl TitleSource {
    pub fn from_i64(value: i64) -> Self {
        match value {
            1 => Self::Provisional,
            2 => Self::Semantic,
            3.. => Self::Custom,
            _ => Self::Default,
        }
    }

    pub fn as_i64(self) -> i64 {
        self as i64
    }

    pub fn can_override(self, existing: Self) -> bool {
        self.as_i64() >= existing.as_i64()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionRecord {
    pub id: String,
    pub conversation_id: Option<String>,
    pub backend: Option<BackendKind>,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub effort: Option<String>,
    pub title: Option<String>,
    pub title_source: TitleSource,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredMessage {
    pub role: String,
    pub content: String,
    pub tool_name: Option<String>,
    pub tool_args: Option<String>,
    pub step_index: Option<u64>,
    pub turn_meta: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetrySnapshot {
    pub last: TokenUsage,
    pub accumulated: TokenUsage,
    pub steps: u64,
    pub turns: u64,
    pub duration_millis: Option<u64>,
    pub context_window: Option<u64>,
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptBlock {
    UserMessage(String),
    Thought(String),
    ToolCall {
        step_index: Option<u64>,
        name: String,
        args: Option<String>,
        output: Option<String>,
    },
    AssistantMessage {
        content: String,
        model: Option<String>,
        output_tokens: Option<u64>,
    },
}
