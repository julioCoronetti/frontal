#![no_main]

use frontal::ui::cache::{BlockKind, RenderCache};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let mut cache = RenderCache::new();
        for chunk in text.split('\0') {
            cache.append_streaming_delta(BlockKind::Assistant, chunk);
        }
        cache.consolidate_active_turn(None);
        let _ = cache.ensure_visual_lines(80);
    }
});
