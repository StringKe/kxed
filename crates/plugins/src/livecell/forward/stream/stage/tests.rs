use super::*;
use crate::livecell::forward::wire::LC_INLINE_BYTES;

/// 一条两块的大载荷装得下、第二条装不下的预算。
const ONE_LARGE: usize = LC_INLINE_BYTES * 3 / 2;

#[test]
fn small_replies_stay_inline_and_large_replies_stage() {
    let stage = StreamStage::new(1024 * 1024, Duration::from_secs(10));
    let (reply, body) = inline_or_stream(200, None, Bytes::from_static(b"tiny"), &stage).unwrap();
    assert!(matches!(
        reply,
        LcReply::Inline {
            http_status: 200,
            session: None
        }
    ));
    assert_eq!(body.len(), 4);

    let large = vec![b'y'; LC_INLINE_BYTES + 1];
    let (reply, body) = inline_or_stream(200, None, Bytes::from(large), &stage).unwrap();
    let LcReply::Stream { chunks, bytes, .. } = reply else {
        panic!("large reply must stage");
    };
    assert_eq!(chunks, 2);
    assert_eq!(bytes as usize, LC_INLINE_BYTES + 1);
    assert!(body.is_empty());
}

#[test]
fn budget_exhaustion_rejects_new_streams_without_evicting_active_ones() {
    let stage = StreamStage::new(4 * 1024, Duration::from_secs(10));
    let (stream, _, _) = stage.stage(payload(3 * 1024)).expect("first stream stages");
    assert_eq!(
        stage.stage(payload(3 * 1024)).unwrap_err(),
        StageRejected::BudgetExhausted
    );
    assert!(
        stage.fetch(stream, 0).is_some(),
        "budget 压力绝不淘汰已在拉取的条目"
    );
}

#[test]
fn staged_entries_release_after_the_last_chunk_is_fetched() {
    let stage = StreamStage::new(1024 * 1024, Duration::from_secs(10));
    let (stream, chunks, _) = stage.stage(payload(LC_INLINE_BYTES + 1)).unwrap();
    assert_eq!(chunks, 2);
    assert!(stage.fetch(stream, 0).is_some());
    assert_eq!(stage.staged_entries(), 1);
    assert!(stage.fetch(stream, 1).is_some());
    assert_eq!(stage.staged_entries(), 0);
    assert!(stage.fetch(stream, 0).is_none());
}

#[test]
fn a_relay_fanout_is_budgeted_once_and_lives_until_every_reader_fetched_it() {
    let stage = StreamStage::new(ONE_LARGE, Duration::from_secs(10));
    let readers = 9;
    let (stream, chunks, _) = stage
        .stage_relay(payload(LC_INLINE_BYTES + 1), readers)
        .expect("九个 peer 共用一份字节，预算只计一次");
    assert_eq!(chunks, 2);
    for reader in 0..readers {
        assert!(stage.fetch(stream, 0).is_some(), "reader {reader} chunk 0");
        assert!(stage.fetch(stream, 1).is_some(), "reader {reader} chunk 1");
        let expected = u64::from(reader + 1 < readers);
        assert_eq!(stage.staged_entries(), expected, "reader {reader}");
    }
    assert!(stage.fetch(stream, 0).is_none());
}

#[test]
fn an_unfetched_relay_backlog_never_rejects_request_replies() {
    let stage = StreamStage::new(ONE_LARGE, Duration::from_secs(10));
    stage
        .stage_relay(payload(LC_INLINE_BYTES + 1), 9)
        .expect("relay stages");
    assert_eq!(
        stage
            .stage_relay(payload(LC_INLINE_BYTES + 1), 9)
            .unwrap_err(),
        StageRejected::BudgetExhausted,
        "relay 积压只耗尽 relay 自己的预算"
    );
    let document = Bytes::from(vec![b'd'; LC_INLINE_BYTES + 1]);
    let (reply, _) =
        inline_or_stream(200, None, document, &stage).expect("首屏与命令回复不因 relay 积压被拒");
    assert!(matches!(reply, LcReply::Stream { .. }));
}

#[test]
fn a_forfeited_reader_releases_the_relay_entry_without_waiting_for_ttl() {
    let stage = StreamStage::new(ONE_LARGE, Duration::from_secs(10));
    let (stream, _, _) = stage
        .stage_relay(payload(LC_INLINE_BYTES + 1), 2)
        .expect("relay stages");
    assert!(stage.fetch(stream, 0).is_some());
    assert!(stage.fetch(stream, 1).is_some());
    assert_eq!(stage.staged_entries(), 1);
    stage.forfeit(stream);
    assert_eq!(stage.staged_entries(), 0);
    stage
        .stage_relay(payload(LC_INLINE_BYTES + 1), 2)
        .expect("释放后的 relay 预算可以再次使用");
}

fn payload(len: usize) -> Bytes {
    Bytes::from(vec![b'x'; len])
}
