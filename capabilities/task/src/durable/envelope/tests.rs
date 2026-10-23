use super::*;

fn plain() -> Envelope {
    Envelope::new(
        TaskMode::Normal,
        Bytes::from_static(b"payload"),
        TaskOrigin::Instance(crate::InstanceTrigger::Now),
        None,
        &TaskOptions::default().with_max_result(1024),
    )
}

#[test]
fn a_truncated_or_unknown_format_record_is_corrupt() {
    let mut envelope = plain();
    envelope.handoffs = MAX_HANDOFFS;
    let current = envelope.encode().unwrap();
    assert_eq!(Envelope::decode(&current).unwrap().handoffs, MAX_HANDOFFS);
    assert!(Envelope::decode(&current[..current.len() - 1]).is_err());
    assert_eq!(foreign_format(&current), None);
    assert_eq!(foreign_format(&[]), None);
    let mut other = current.to_vec();
    for format in [RETRY_TABLE_FREE_ENVELOPE_FORMAT - 1, ENVELOPE_FORMAT + 1] {
        other[0] = format;
        assert!(Envelope::decode(&other).is_err());
        assert_eq!(foreign_format(&other), Some(format));
    }
}

/// 前一个格式的记录（例如升级前提交、升级后才到期的延迟 Task）直接读出；没有业务进度时写回仍是前一个格式，
/// 上一版 binary 照常读得懂，写过进度才升到本格式。
#[test]
fn a_record_without_progress_stays_in_the_previous_format() {
    let mut envelope = plain();
    envelope.attempt = 1;
    envelope.request_id = Some("req-7".into());
    let previous = envelope.encode_previous();
    assert_eq!(previous[0], PREVIOUS_ENVELOPE_FORMAT);
    assert_eq!(foreign_format(&previous), None);
    let decoded = Envelope::decode(&previous).unwrap();
    assert_eq!(
        (decoded.attempt, decoded.request_id.as_deref()),
        (1, Some("req-7"))
    );
    assert_eq!(decoded.payload, envelope.payload);
    let rewritten = decoded.encode().unwrap();
    assert_eq!(rewritten, previous);
    assert_eq!(rewritten, envelope.encode().unwrap());
    assert!(Envelope::decode(&previous[..previous.len() - 1]).is_err());
    let mut progressed = decoded;
    progressed.progress = Some(Bytes::from_static(b"offset=7"));
    let upgraded = progressed.encode().unwrap();
    assert_eq!(upgraded[0], ENVELOPE_FORMAT);
    assert_eq!(
        Envelope::decode(&upgraded).unwrap().progress,
        progressed.progress
    );
}

/// 退避表加入之前的格式 5 只差首字节：按前一个格式的结构读出，没有进度时写回前一个格式；
/// 首字节是格式 5 却带着退避表的记录按损坏处理。
#[test]
fn a_retry_table_free_record_is_read_and_rewritten_in_the_previous_format() {
    let mut envelope = plain();
    envelope.attempt = 1;
    let mut oldest = envelope.encode_previous().to_vec();
    oldest[0] = RETRY_TABLE_FREE_ENVELOPE_FORMAT;
    assert_eq!(foreign_format(&oldest), None);
    let decoded = Envelope::decode(&oldest).unwrap();
    assert_eq!((decoded.attempt, &decoded.payload), (1, &envelope.payload));
    assert_eq!(decoded.encode().unwrap(), envelope.encode_previous());
    envelope.retry = crate::RetryPolicy::steps(4, &[Duration::from_secs(1)]);
    let mut stepped = envelope.encode_previous().to_vec();
    stepped[0] = RETRY_TABLE_FREE_ENVELOPE_FORMAT;
    assert_eq!(
        Envelope::decode(&stepped).err(),
        Some(TaskStoreError::CorruptRecord)
    );
}

/// 业务检查点随本格式的信封落库读回，编码上限按进度字节放宽；前一个格式没有这一项，
/// 首字节是前一个格式却多出进度的记录按损坏处理。退避表两种格式都读得回。
#[test]
fn checkpoint_progress_survives_the_current_format_only() {
    let steps = [Duration::from_secs(1), Duration::from_secs(30)];
    let options = TaskOptions::default()
        .with_max_result(1024)
        .with_retry(crate::RetryPolicy::steps(4, &steps));
    let origin = TaskOrigin::Instance(crate::InstanceTrigger::Now);
    let mut envelope = Envelope::new(TaskMode::Normal, Bytes::new(), origin, None, &options);
    let previous = Envelope::decode(&envelope.encode_previous()).unwrap();
    assert_eq!(previous.retry.step_table(), steps);
    assert_eq!(previous.progress, None);
    envelope.progress = Some(Bytes::from(vec![9; 16 * 1024]));
    let record = envelope.encode().unwrap();
    let decoded = Envelope::decode(&record).unwrap();
    assert_eq!(decoded.progress, envelope.progress);
    assert_eq!(decoded.retry.step_table(), steps);
    let mut flipped = record.to_vec();
    flipped[0] = PREVIOUS_ENVELOPE_FORMAT;
    assert_eq!(
        Envelope::decode(&flipped).err(),
        Some(TaskStoreError::CorruptRecord)
    );
    envelope.progress = Some(Bytes::from(vec![9; crate::MAX_TASK_INPUT_BYTES + 1]));
    let oversized = envelope.encode().unwrap();
    assert_eq!(
        Envelope::decode(&oversized).err(),
        Some(TaskStoreError::CorruptRecord)
    );
}

/// 请求里提交的信封带上 request id 并随记录读回；请求外与超长的 id 不记。
#[tokio::test]
async fn the_submitting_request_id_survives_the_stored_envelope() {
    let build = || {
        let options = TaskOptions::default().with_max_result(1024);
        let origin = TaskOrigin::Instance(crate::InstanceTrigger::Now);
        let envelope = Envelope::new(TaskMode::Normal, Bytes::new(), origin, None, &options);
        Envelope::decode(&envelope.encode().unwrap())
            .unwrap()
            .request_id
    };
    let state = kxed_core::plugin::AppState::default;
    let request = kxed_core::RequestContext::new("req-42", state());
    let inside = kxed_core::audit::within_request(request, async { build() }).await;
    assert_eq!(inside.as_deref(), Some("req-42"));
    assert_eq!(build(), None);
    let long = kxed_core::RequestContext::new("r".repeat(MAX_REQUEST_ID_BYTES + 1), state());
    assert_eq!(
        kxed_core::audit::within_request(long, async { build() }).await,
        None
    );
}

/// 后继随信封持久化：检查点与重领后读回的信封仍带着同一条链，编码上限按后继字节放宽。
#[test]
fn followers_survive_the_stored_envelope() {
    use super::super::followers::{Follower, Followers};
    let origin = || TaskOrigin::Instance(crate::InstanceTrigger::Now);
    let options = TaskOptions::default().with_max_result(1024);
    let next = Envelope::new(
        TaskMode::Normal,
        Bytes::from(vec![7; 4096]),
        origin(),
        None,
        &options,
    );
    let admission = crate::storage::TaskAdmission {
        id: crate::service::next_id(),
        task_type: crate::storage::StoredTaskType {
            kind: 4_096,
            name: "envelope.next".into(),
            version: 1,
        },
        input: next.encode().unwrap(),
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: [3; 32],
        actor: kxed_core::audit::Actor::system(),
        priority: crate::TaskPriority::High,
        trace: None,
        exclusive: None,
        unique: None,
    };
    let followers = Followers {
        then: vec![Follower::new(TaskMode::Normal, admission.clone())],
        catch: vec![Follower::new(TaskMode::Map, admission)],
    };
    let parent = Envelope::new(
        TaskMode::Normal,
        Bytes::from_static(b"payload"),
        origin(),
        None,
        &options.with_followers(followers.clone()),
    );
    let decoded = Envelope::decode(&parent.encode().unwrap()).unwrap();
    assert_eq!(decoded.followers, followers);
    let previous = Envelope::decode(&parent.encode_previous()).unwrap();
    assert_eq!(previous.followers, followers);
}

#[test]
fn a_record_with_max_attempts_near_the_integer_limit_is_corrupt_not_a_panic() {
    let record = [
        ENVELOPE_FORMAT,
        0x00,
        0x00,
        0x00,
        0x00,
        0x00,
        0xff,
        0xff,
        0xff,
        0xff,
        0x0f,
        0x0d,
        0x00,
        0x00,
        0x00,
        0x00,
        0x00,
        0x00,
        0x00,
        0x00,
        0xff,
        0xff,
        0xff,
        0xff,
        0x26,
        0x0d,
        0x00,
    ];
    assert!(matches!(
        Envelope::decode(&record),
        Err(TaskStoreError::CorruptRecord)
    ));
    let mut previous = record;
    previous[0] = PREVIOUS_ENVELOPE_FORMAT;
    assert!(matches!(
        Envelope::decode(&previous[..previous.len() - 1]),
        Err(TaskStoreError::CorruptRecord)
    ));
}

proptest::proptest! {
    #[test]
    fn stored_envelopes_reencode_to_the_same_record(
        mode in proptest::sample::select(vec![TaskMode::Normal, TaskMode::Map, TaskMode::MapReduce]),
        payload in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048),
        deadline_ms in proptest::option::of(proptest::prelude::any::<u32>()),
        result_limit in crate::MIN_ENCODED_RESULT_BYTES..65_536,
        key in proptest::option::of("[A-Za-z0-9-]{1,32}"),
        attempt in 0..MAX_TAKEOVERS,
        handoffs in 0..=MAX_HANDOFFS,
    ) {
        let mut options = TaskOptions::default().with_max_result(result_limit);
        if let Some(key) = key {
            options = options.with_idempotency_key(IdempotencyKey::new(key).unwrap());
        }
        let deadline = deadline_ms.map(|millis| UNIX_EPOCH + Duration::from_millis(u64::from(millis)));
        let mut envelope = Envelope::new(mode, Bytes::from(payload), TaskOrigin::Instance(crate::InstanceTrigger::Now), deadline, &options);
        envelope.attempt = attempt;
        envelope.handoffs = handoffs;
        let record = envelope.encode().unwrap();
        proptest::prop_assert_eq!(Envelope::decode(&record).unwrap().encode().unwrap(), record.clone());
        proptest::prop_assert_eq!(Envelope::decode(&envelope.encode_previous()).unwrap().encode().unwrap(), record);
    }

    #[test]
    fn arbitrary_records_never_panic(record in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..4096)) {
        let _ = Envelope::decode(&record);
    }
}
