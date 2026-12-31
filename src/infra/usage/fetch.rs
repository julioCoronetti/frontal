use std::path::Path;

use crate::core::usage::UsageState;

pub fn execute_fetch(agy_bin: Option<&Path>) -> UsageState {
    match super::cli::fetch_agy_cli_quota(agy_bin) {
        Ok(summary) => UsageState::Ready(summary),
        Err(err) => UsageState::Unavailable(err),
    }
}
