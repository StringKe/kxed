use kxed_utils::id::{
    init_node_id, next_id, next_id_i64, serde_opt_string, serde_string, IdError, SnowflakeConfig,
    SnowflakeGenerator, SnowflakeId, DEFAULT_EPOCH_MS, MAX_NODE_ID, MAX_SEQUENCE,
    MAX_TIMESTAMP_OFFSET_MS,
};
use proptest::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;

proptest! {
    #[test]
    fn bit_pack_unpack_and_string_round_trip(
        ts_offset in 0_u64..=MAX_TIMESTAMP_OFFSET_MS,
        node_id in 0_u16..=MAX_NODE_ID,
        sequence in 0_u16..=MAX_SEQUENCE,
    ) {
        let id = SnowflakeId::from_parts(ts_offset, node_id, sequence).unwrap();
        prop_assert!(id.as_i64() >= 0);
        prop_assert_eq!(id.timestamp_ms(), ts_offset);
        prop_assert_eq!(id.node_id(), node_id);
        prop_assert_eq!(id.sequence(), sequence);
        prop_assert_eq!(SnowflakeId::from_i64(id.as_i64()).unwrap(), id);
        prop_assert_eq!(id.to_string().parse::<SnowflakeId>().unwrap(), id);

        let sortable = id.to_sortable_string();
        prop_assert_eq!(sortable.len(), 19);
        prop_assert_eq!(sortable.parse::<SnowflakeId>().unwrap(), id);
    }

    #[test]
    fn time_range_bounds_hold_for_all_nodes_and_sequences(
        ts_offset in 0_u64..=MAX_TIMESTAMP_OFFSET_MS,
        node_id in 0_u16..=MAX_NODE_ID,
        sequence in 0_u16..=MAX_SEQUENCE,
    ) {
        let unix_ms = DEFAULT_EPOCH_MS + ts_offset;
        let id = SnowflakeId::from_parts(ts_offset, node_id, sequence).unwrap();
        let min_id = SnowflakeId::min_for_timestamp_ms(unix_ms).unwrap();
        let max_id = SnowflakeId::max_for_timestamp_ms(unix_ms).unwrap();

        prop_assert!(min_id <= id);
        prop_assert!(id <= max_id);
        prop_assert_eq!(id.created_at_unix_ms(), unix_ms);
        prop_assert!(min_id.to_sortable_string() <= id.to_sortable_string());
        prop_assert!(id.to_sortable_string() <= max_id.to_sortable_string());
    }

    #[test]
    fn strictly_ordered_across_distinct_timestamps(
        t1 in 0_u64..MAX_TIMESTAMP_OFFSET_MS,
        delta in 1_u64..=10_000_u64,
        n1 in 0_u16..=MAX_NODE_ID,
        s1 in 0_u16..=MAX_SEQUENCE,
        n2 in 0_u16..=MAX_NODE_ID,
        s2 in 0_u16..=MAX_SEQUENCE,
    ) {
        let t2 = t1.saturating_add(delta).min(MAX_TIMESTAMP_OFFSET_MS);
        prop_assume!(t1 < t2);

        let id1 = SnowflakeId::from_parts(t1, n1, s1).unwrap();
        let id2 = SnowflakeId::from_parts(t2, n2, s2).unwrap();
        prop_assert!(id1 < id2);
        prop_assert!(id1.to_sortable_string() < id2.to_sortable_string());

        let max1 = SnowflakeId::max_for_timestamp_ms(DEFAULT_EPOCH_MS + t1).unwrap();
        let min2 = SnowflakeId::min_for_timestamp_ms(DEFAULT_EPOCH_MS + t2).unwrap();
        prop_assert!(max1 < min2);
    }
}

#[test]
fn concurrent_8_threads_x_20000_ids_have_zero_duplicates_and_strict_monotonicity() {
    const THREADS: usize = 8;
    const PER_THREAD: usize = 20_000;
    const TOTAL: usize = THREADS * PER_THREAD;

    let generator = Arc::new(SnowflakeGenerator::new(SnowflakeConfig::new(73).unwrap()).unwrap());
    let mut handles = Vec::with_capacity(THREADS);

    for _ in 0..THREADS {
        let gen_ref = Arc::clone(&generator);
        handles.push(thread::spawn(move || {
            let mut local = Vec::with_capacity(PER_THREAD);
            let mut prev: Option<SnowflakeId> = None;
            for _ in 0..PER_THREAD {
                let id = gen_ref.try_next_id().expect("live clock must not fail");
                assert!(id.as_i64() >= 0);
                assert_eq!(id.node_id(), 73);
                if let Some(last) = prev {
                    assert!(id > last, "per-thread IDs must be strictly increasing");
                }
                prev = Some(id);
                local.push(id.as_i64());
            }
            local
        }));
    }

    let mut unique = HashSet::with_capacity(TOTAL);
    for handle in handles {
        for id in handle.join().expect("worker thread must not panic") {
            assert!(unique.insert(id), "duplicate SnowflakeId detected: {id}");
        }
    }
    assert_eq!(unique.len(), TOTAL);
}

#[test]
fn clock_rollback_small_and_large_are_handled_safely_without_duplicates() {
    let base_ms = DEFAULT_EPOCH_MS + 100_000;
    let clock_ms = Arc::new(AtomicU64::new(base_ms));
    let clock_reader = Arc::clone(&clock_ms);

    let config = SnowflakeConfig::new(11)
        .unwrap()
        .with_max_backward_drift_ms(5);
    let generator =
        SnowflakeGenerator::with_clock(config, move || clock_reader.load(Ordering::SeqCst))
            .unwrap();

    let first = generator.try_next_id().unwrap();
    assert_eq!(first.created_at_unix_ms(), base_ms);
    assert_eq!(first.sequence(), 0);

    // 小幅回拨（3ms 与 5ms，<= 阈值 5ms）：平滑推进逻辑时钟，不报错且严格递增
    clock_ms.store(base_ms - 3, Ordering::SeqCst);
    let after_small_3 = generator.try_next_id().unwrap();
    assert!(after_small_3 > first);
    assert_eq!(after_small_3.sequence(), 1);

    clock_ms.store(base_ms - 5, Ordering::SeqCst);
    let after_small_5 = generator.try_next_id().unwrap();
    assert!(after_small_5 > after_small_3);
    assert_eq!(after_small_5.sequence(), 2);

    // 大幅回拨（50ms，> 阈值 5ms）：try_next_id 返回 ClockMovedBackwards，next_id 走逻辑时钟兜底不 panic 不重复
    clock_ms.store(base_ms - 50, Ordering::SeqCst);
    let err = generator.try_next_id().unwrap_err();
    assert_eq!(
        err,
        IdError::ClockMovedBackwards {
            last_ms: base_ms,
            now_ms: base_ms - 50,
            drift_ms: 50,
        }
    );

    let mut last = after_small_5;
    let mut seen = HashSet::new();
    seen.insert(first);
    seen.insert(after_small_3);
    seen.insert(after_small_5);
    // 连续生成超过 4096 个 ID 验证逻辑时钟跨毫秒进位
    for _ in 0..5_000 {
        let id = generator.next_id();
        assert!(id > last, "fallback IDs must stay strictly monotonic");
        assert!(seen.insert(id), "fallback must never emit duplicates");
        last = id;
    }

    // 时钟恢复并前进超过逻辑时钟后恢复正常追随物理时钟
    let recovered_ms = last.created_at_unix_ms() + 10;
    clock_ms.store(recovered_ms, Ordering::SeqCst);
    let recovered = generator.try_next_id().unwrap();
    assert!(recovered > last);
    assert_eq!(recovered.created_at_unix_ms(), recovered_ms);
    assert_eq!(recovered.sequence(), 0);
}

#[test]
fn burst_logical_borrow_and_stale_preempted_sample_do_not_trigger_rollback() {
    let base_ms = DEFAULT_EPOCH_MS + 200_000;
    let config = SnowflakeConfig::new(19)
        .unwrap()
        .with_max_backward_drift_ms(5);

    // 固定墙钟突发生成 30,000 个 ID（逻辑时钟借位约 8ms > 5ms 阈值），绝不误报 ClockMovedBackwards
    let burst_gen = SnowflakeGenerator::with_clock(config.clone(), move || base_ms).unwrap();
    let mut prev: Option<SnowflakeId> = None;
    for _ in 0..30_000 {
        let id = burst_gen
            .try_next_id()
            .expect("burst logical borrow must not be misclassified as rollback");
        if let Some(last) = prev {
            assert!(id > last);
        }
        prev = Some(id);
    }
    let last_burst = prev.unwrap();
    assert!(last_burst.created_at_unix_ms() > base_ms + 5);

    // 模拟高并发下某线程读到旧样本（落后 max_observed_wall_offset 20ms）被抢占后重采样恢复
    let step = Arc::new(AtomicU64::new(0));
    let step_reader = Arc::clone(&step);
    let samples = [base_ms + 20, base_ms, base_ms + 20];
    let preempt_gen = SnowflakeGenerator::with_clock(config, move || {
        let idx = step_reader.fetch_add(1, Ordering::SeqCst) as usize;
        samples[idx.min(samples.len() - 1)]
    })
    .unwrap();
    let first = preempt_gen.try_next_id().unwrap();
    let second = preempt_gen
        .try_next_id()
        .expect("stale preempted wall-clock read must recover on resample");
    assert!(second > first);
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ApiPayload {
    #[serde(with = "serde_string")]
    id: SnowflakeId,
    #[serde(with = "serde_string")]
    raw_id: i64,
    #[serde(default, with = "serde_opt_string")]
    parent_id: Option<SnowflakeId>,
    #[serde(default, with = "serde_opt_string")]
    trace_id: Option<i64>,
}

#[test]
fn serde_string_preserves_full_64bit_precision_above_js_max_safe_integer() {
    const JS_MAX_SAFE_INTEGER: i64 = (1_i64 << 53) - 1;
    let large_id = SnowflakeId::from_parts(MAX_TIMESTAMP_OFFSET_MS - 7, 1023, 4095).unwrap();
    assert!(large_id.as_i64() > JS_MAX_SAFE_INTEGER);
    let large_raw = i64::MAX - 13;
    assert!(large_raw > JS_MAX_SAFE_INTEGER);

    let payload = ApiPayload {
        id: large_id,
        raw_id: large_raw,
        parent_id: Some(SnowflakeId::from_parts(MAX_TIMESTAMP_OFFSET_MS - 8, 5, 19).unwrap()),
        trace_id: None,
    };

    let json = serde_json::to_string(&payload).unwrap();
    assert!(json.contains(&format!(r#""id":"{}""#, large_id.as_i64())));
    assert!(json.contains(&format!(r#""raw_id":"{large_raw}""#)));
    assert!(json.contains(r#""trace_id":null"#));

    let roundtrip: ApiPayload = serde_json::from_str(&json).unwrap();
    assert_eq!(roundtrip, payload);

    // 反序列化同时兼容 JSON 数字与 JSON 字符串
    let from_numbers = format!(
        r#"{{"id":{},"raw_id":{},"parent_id":"{}","trace_id":{}}}"#,
        large_id.as_i64(),
        large_raw,
        payload.parent_id.unwrap().as_i64(),
        large_raw - 1,
    );
    let decoded: ApiPayload = serde_json::from_str(&from_numbers).unwrap();
    assert_eq!(decoded.id, large_id);
    assert_eq!(decoded.raw_id, large_raw);
    assert_eq!(decoded.parent_id, payload.parent_id);
    assert_eq!(decoded.trace_id, Some(large_raw - 1));
}

#[test]
fn global_generator_and_validation_errors() {
    assert!(matches!(
        init_node_id(MAX_NODE_ID + 1),
        Err(IdError::InvalidNodeId {
            node_id: 1024,
            max: 1023
        })
    ));
    assert!(matches!(
        SnowflakeId::from_i64(-1),
        Err(IdError::InvalidSnowflakeId(_))
    ));
    assert!(matches!(
        "".parse::<SnowflakeId>(),
        Err(IdError::InvalidSnowflakeId(_))
    ));
    assert!(matches!(
        "-42".parse::<SnowflakeId>(),
        Err(IdError::InvalidSnowflakeId(_))
    ));
    assert!(matches!(
        SnowflakeId::min_for_timestamp_ms(DEFAULT_EPOCH_MS - 1),
        Err(IdError::TimestampOutOfRange { .. })
    ));

    let a = next_id();
    let b = next_id();
    let c = next_id_i64();
    assert!(a < b);
    assert!(b.as_i64() < c);
}
