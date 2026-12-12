use kxed_view_core::{encode_comment_key_into, CacheKey, ComponentCache, DepStore};
use proptest::prelude::*;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Barrier,
};

fn decode_percent_key(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).expect("valid utf-8")
}

#[test]
fn dep_store_concurrent_bump_never_returns_stale_after_completion() {
    let store = Arc::new(DepStore::new(4));
    let done = Arc::new(AtomicBool::new(false));
    let barrier = Arc::new(Barrier::new(5));

    std::thread::scope(|s| {
        let mut writers = Vec::new();
        for dep_id in 0..4u32 {
            let store = Arc::clone(&store);
            let barrier = Arc::clone(&barrier);
            writers.push(s.spawn(move || {
                barrier.wait();
                for _ in 0..2_000 {
                    store.bump(dep_id);
                }
            }));
        }

        let store_r = Arc::clone(&store);
        let done_r = Arc::clone(&done);
        let barrier_r = Arc::clone(&barrier);
        let reader = s.spawn(move || {
            let mut cache = ComponentCache::<u32, (u64, u64)>::default();
            let key = CacheKey::new(1, 1, 1);
            barrier_r.wait();
            while !done_r.load(Ordering::Acquire) {
                let min_e0 = store_r.epoch(0);
                let min_e1 = store_r.epoch(1);
                let &(v0, v1) = cache.get_or_render(key.clone(), 1, &store_r, |t| {
                    let a = t.track(0);
                    let b = t.track(1);
                    let _ = t.track(0);
                    (a, b)
                });
                assert!(v0 >= min_e0, "stale dep 0: got {v0}, min {min_e0}");
                assert!(v1 >= min_e1, "stale dep 1: got {v1}, min {min_e1}");
            }
            let final_e0 = store_r.epoch(0);
            let final_e1 = store_r.epoch(1);
            let &(v0, v1) = cache.get_or_render(key, 1, &store_r, |t| (t.track(0), t.track(1)));
            assert_eq!((v0, v1), (final_e0, final_e1));
        });

        for w in writers {
            w.join().unwrap();
        }
        done.store(true, Ordering::Release);
        reader.join().unwrap();
    });
}

#[test]
fn dep_store_post_bump_read_always_sees_latest_epoch_across_threads() {
    let store = Arc::new(DepStore::new(2));
    let observed_latest = Arc::new(AtomicU64::new(0));

    for round in 0..500u64 {
        let mut cache = ComponentCache::<u32, u64>::default();
        let key = CacheKey::new(7, 42, 1);
        let before = *cache.get_or_render(key.clone(), 1, &store, |t| t.track(0));
        let start = Arc::new(Barrier::new(2));
        let start_w = Arc::clone(&start);
        let store_w = Arc::clone(&store);

        let bumped = std::thread::scope(|s| {
            let h = s.spawn(move || {
                start_w.wait();
                store_w.bump(0)
            });
            start.wait();
            let _during = *cache.get_or_render(key.clone(), 1, &store, |t| t.track(0));
            h.join().unwrap()
        });

        let after = *cache.get_or_render(key, 1, &store, |t| t.track(0));
        assert_eq!(
            after, bumped,
            "round {round}: before={before}, bumped={bumped}"
        );
        observed_latest.store(after, Ordering::Relaxed);
    }
    assert_eq!(observed_latest.load(Ordering::Relaxed), 501);
}

#[test]
fn comment_key_encoding_is_reversible_and_comment_safe() {
    let samples = [
        "",
        "12345",
        "A&B",
        "&",
        "&amp;",
        "a-->b",
        "--!>",
        "100%",
        "-42",
        "<script>alert(1)</script>",
        "中文-键%25-->结束",
    ];
    for sample in samples {
        let mut encoded = String::new();
        encode_comment_key_into(&mut encoded, sample);
        assert!(!encoded.contains("--"), "double dash leaked: {encoded}");
        assert!(!encoded.contains('>'), "gt leaked: {encoded}");
        assert!(!encoded.contains('<'), "lt leaked: {encoded}");
        assert_eq!(decode_percent_key(&encoded), sample);
    }
}

proptest! {
    #[test]
    fn prop_comment_key_encoding_round_trip_and_safe(raw in ".*") {
        let mut encoded = String::new();
        encode_comment_key_into(&mut encoded, &raw);
        prop_assert!(!encoded.contains("--"));
        prop_assert!(!encoded.contains('>'));
        prop_assert!(!encoded.contains('<'));
        prop_assert_eq!(decode_percent_key(&encoded), raw);
    }
}
