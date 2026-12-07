use crate::core::history::TitleSource;
use crate::core::protocol::fnv1a_64;
use crate::infra::clipboard::deflate::{adler32, adler32_update};

#[kani::proof]
#[kani::unwind(6)]
fn verify_adler32_chunking_associativity() {
    let data: [u8; 4] = kani::any();
    let split: usize = kani::any();
    kani::assume(split <= 4);

    let whole = adler32(&data);
    let partial = adler32(&data[..split]);
    let combined = adler32_update(partial, &data[split..]);
    assert_eq!(whole, combined);
}

#[kani::proof]
fn verify_title_source_monotonic_precedence() {
    let a_raw: i64 = kani::any();
    let b_raw: i64 = kani::any();
    let a = TitleSource::from_i64(a_raw);
    let b = TitleSource::from_i64(b_raw);

    assert!(a.can_override(a));
    assert!(TitleSource::Custom.can_override(a));
    if a.can_override(b) && b.can_override(a) {
        assert_eq!(a, b);
    }
}

#[kani::proof]
#[kani::unwind(6)]
fn verify_fnv1a_64_deterministic_and_bounded() {
    let idx: usize = kani::any();
    kani::assume(idx < 4);
    let samples = ["", "a", "ab", "ses_"];
    let text = samples[idx];
    let h1 = fnv1a_64(text);
    let h2 = fnv1a_64(text);
    assert_eq!(h1, h2);
}

#[kani::proof]
#[kani::unwind(6)]
fn verify_prefix_sum_binary_search_invariants() {
    let h0: usize = kani::any();
    let h1: usize = kani::any();
    let h2: usize = kani::any();
    let h3: usize = kani::any();
    kani::assume((1..=64).contains(&h0));
    kani::assume((1..=64).contains(&h1));
    kani::assume((1..=64).contains(&h2));
    kani::assume((1..=64).contains(&h3));

    let cum = [h0, h0 + h1, h0 + h1 + h2, h0 + h1 + h2 + h3];
    let total = cum[3];
    let target: usize = kani::any();
    kani::assume(target < total);

    let idx = cum.partition_point(|&end| end <= target);
    assert!(idx < cum.len());
    let start = if idx == 0 { 0 } else { cum[idx - 1] };
    assert!(target >= start && target < cum[idx]);
}
