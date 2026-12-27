use std::time::Duration;

use crate::ui::app;

pub(crate) enum BgEvent {
    NewTabSpawned {
        res: Result<
            (
                crate::protocol::SessionId,
                crate::infra::session::SessionHandle,
            ),
            crate::transport::EngineError,
        >,
    },
    TabResetSpawned {
        pending: Box<app::PendingTabReset>,
        res: Result<
            (
                crate::protocol::SessionId,
                crate::infra::session::SessionHandle,
            ),
            crate::transport::EngineError,
        >,
    },
    RespawnFinished {
        plan: Box<app::RespawnPlan>,
        outcome: Box<app::RespawnIoResult>,
        follow_up_prompt: Option<crate::protocol::PromptPayload>,
    },
}

pub(crate) async fn send_bg_or_discard(tx: &tokio::sync::mpsc::Sender<BgEvent>, event: BgEvent) {
    if let Err(err) = tx.send(event).await {
        discard_bg_event(err.0).await;
    }
}

pub(crate) async fn discard_bg_event(event: BgEvent) {
    let maybe_handle = match event {
        BgEvent::NewTabSpawned { res: Ok((_, h)) } => Some(h),
        BgEvent::TabResetSpawned {
            res: Ok((_, h)), ..
        } => Some(h),
        BgEvent::RespawnFinished { outcome, .. } => match outcome.spawned {
            Some(Ok((_, h))) => Some(h),
            _ => None,
        },
        _ => None,
    };
    if let Some(handle) = maybe_handle {
        let _ = crate::infra::session::SessionManager::shutdown_handle(
            handle,
            Duration::from_millis(500),
        )
        .await;
    }
}
