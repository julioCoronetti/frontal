#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(text) {
            let mut state = frontal::protocol::acp::AcpStreamState::default();
            let _ = frontal::protocol::acp::parse_session_update(&val, &mut state);
        }
    }
});
