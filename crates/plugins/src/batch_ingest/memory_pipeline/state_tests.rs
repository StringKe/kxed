use super::state::{BufferState, NextStep, decide_next_step, push_measured};
use crate::batch_ingest::BatchIngestConfig;
use crate::batch_ingest::metrics::PipelineCounters;

/// INV-28 有界模型检验：穷举多轮入队、切批、刷盘与排空序列，
/// 验证 `total_items/total_bytes` 永不超限、`queued_items == queue.len()` 与 `flushed_seq <= next_seq`。
#[test]
fn inv28_bmc_buffer_state_capacity_and_seq_conservation() {
    let config = BatchIngestConfig {
        max_batch_items: 3,
        max_batch_bytes: 10,
        max_buffered_items: 5,
        max_buffered_bytes: 16,
        ..BatchIngestConfig::default()
    };
    let counters = PipelineCounters::new("invariants_test");
    let mut state: BufferState<u32> = BufferState::new();

    let patterns: &[&[(u32, usize)]] = &[
        &[(1, 4), (2, 4)],
        &[(3, 5), (4, 3)],
        &[(5, 11)],
        &[(6, 2), (7, 2), (8, 2), (9, 2)],
    ];

    for batch in patterns {
        let items = batch.len();
        let bytes: usize = batch.iter().map(|(_, b)| *b).sum();
        if state.has_capacity(items, bytes, &config) {
            push_measured(&config, &counters, &mut state, batch.to_vec());
        }
        assert_state_invariants(&state, &config);

        if let NextStep::Flush {
            entries,
            bytes,
            max_seq,
            ..
        } = decide_next_step(&mut state, &config)
        {
            assert!(!entries.is_empty());
            assert_state_invariants(&state, &config);
            state.in_flight_items = state.in_flight_items.saturating_sub(entries.len());
            state.in_flight_bytes = state.in_flight_bytes.saturating_sub(bytes);
            state.in_flight_seqs.clear();
            state.flushed_seq = state.flushed_seq.max(max_seq);
            assert_state_invariants(&state, &config);
        }
    }

    state.draining = true;
    loop {
        match decide_next_step(&mut state, &config) {
            NextStep::Flush {
                entries,
                bytes,
                max_seq,
                ..
            } => {
                assert_state_invariants(&state, &config);
                state.in_flight_items = state.in_flight_items.saturating_sub(entries.len());
                state.in_flight_bytes = state.in_flight_bytes.saturating_sub(bytes);
                state.in_flight_seqs.clear();
                state.flushed_seq = state.flushed_seq.max(max_seq);
                assert_state_invariants(&state, &config);
            }
            NextStep::RetryDeadLetters { .. } => {
                panic!("测试未注入失败死信，不应出现 RetryDeadLetters")
            }
            NextStep::Exit => break,
            NextStep::WaitForData | NextStep::WaitUntil(_) => {
                panic!("draining 阶段队列非空或已空时不应进入等待")
            }
        }
    }
    assert_eq!(state.total_items(), 0);
    assert_eq!(state.total_bytes(), 0);
    assert_eq!(state.flushed_seq, state.next_seq);
}

fn assert_state_invariants(state: &BufferState<u32>, config: &BatchIngestConfig) {
    assert_eq!(state.queued_items, state.queue.len());
    let sum_bytes: usize = state.queue.iter().map(|e| e.bytes).sum();
    assert_eq!(state.queued_bytes, sum_bytes);
    assert!(state.total_items() <= config.max_buffered_items);
    assert!(state.total_bytes() <= config.max_buffered_bytes);
    assert!(state.flushed_seq <= state.next_seq);
}
