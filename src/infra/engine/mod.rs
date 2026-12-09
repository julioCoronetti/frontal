mod acp;
mod opencode;
mod process;

pub use acp::AcpEngine;
pub use opencode::OpenCodeEngine;
pub(crate) use process::spawn_tokio_isolated;
pub use process::{
    drain_pgid_reaper, init_pgid_reaper, kill_registered_subprocesses, register_child_pgid,
    spawn_std_isolated, unregister_child_pgid, ProcessGroupGuard,
};

use crate::transport::{EngineError, FixtureReplayEngine};

pub enum FrontalEngine {
    Acp(Box<AcpEngine>),
    OpenCode(Box<OpenCodeEngine>),
    Replay(FixtureReplayEngine),
}

impl FrontalEngine {
    pub fn is_replay(&self) -> bool {
        matches!(self, Self::Replay(_))
    }

    pub fn try_send_prompt(
        &mut self,
        payload: crate::protocol::PromptPayload,
    ) -> Result<(), EngineError> {
        match self {
            Self::Acp(e) => e.try_send_prompt(payload),
            Self::OpenCode(e) => e.try_send_prompt(payload),
            Self::Replay(e) => e.try_send_prompt(payload),
        }
    }

    pub async fn send_prompt(
        &mut self,
        payload: crate::protocol::PromptPayload,
    ) -> Result<(), EngineError> {
        match self {
            Self::Acp(e) => e.send_prompt(payload).await,
            Self::OpenCode(e) => e.send_prompt(payload).await,
            Self::Replay(e) => e.send_prompt(payload).await,
        }
    }

    pub fn interrupt(&mut self) -> Result<(), EngineError> {
        match self {
            Self::Acp(e) => e.interrupt(),
            Self::OpenCode(e) => e.interrupt(),
            Self::Replay(e) => e.interrupt(),
        }
    }

    pub async fn shutdown(
        &mut self,
        grace: std::time::Duration,
    ) -> Result<Option<i32>, EngineError> {
        match self {
            Self::Acp(e) => e.shutdown(grace).await,
            Self::OpenCode(e) => e.shutdown(grace).await,
            Self::Replay(e) => e.shutdown(),
        }
    }
}
