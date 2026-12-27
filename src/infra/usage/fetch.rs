use crate::core::usage::UsageState;

pub fn execute_fetch() -> UsageState {
    match super::cli::fetch_agy_cli_quota() {
        Ok(summary) => UsageState::Ready(summary),
        Err(err) => UsageState::Unavailable(err),
    }
}
