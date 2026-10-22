use super::super::{RetryPolicy, TaskOptions, TaskOptionsError, MAX_RETRY_BACKOFF};
use crate::codec::{decode_bounded, encode_bounded};
use crate::TaskId;
use std::time::Duration;

fn id(seed: u8) -> TaskId {
    TaskId::from_bytes([seed; 16])
}

const SECOND: Duration = Duration::from_secs(1);

/// 第 n 次重试等第 n 项，表用完后一直取最后一项，直到 `max_attempts`；每次等待只叠加至多 25% 的抖动。
#[test]
fn steps_wait_each_entry_in_turn_and_repeat_the_last_one() {
    let table = [SECOND, SECOND * 5, SECOND * 30];
    let retry = RetryPolicy::steps(6, &table);
    assert_eq!((retry.max_attempts(), retry.backoff()), (6, SECOND));
    assert!(!retry.is_exponential());
    let expected = [SECOND, SECOND * 5, SECOND * 30, SECOND * 30, SECOND * 30];
    for (attempt, base) in (1..=5).zip(expected) {
        let delay = retry.delay(id(4), attempt);
        assert!(
            delay >= base && delay <= base + base / 4,
            "attempt {attempt}: {delay:?}"
        );
    }
    assert_eq!(TaskOptions::default().with_retry(retry).validate(), Ok(()));
    assert!(retry.idempotent().is_idempotent());
}

#[test]
fn steps_out_of_bounds_are_reported_by_validate() {
    let reported = |retry: RetryPolicy| TaskOptions::default().with_retry(retry).validate();
    assert_eq!(
        reported(RetryPolicy::steps(3, &[])),
        Err(TaskOptionsError::InvalidRetryPolicy)
    );
    assert_eq!(
        reported(RetryPolicy::steps(3, &[SECOND; 17])),
        Err(TaskOptionsError::InvalidRetryPolicy)
    );
    assert_eq!(reported(RetryPolicy::steps(3, &[SECOND; 16])), Ok(()));
    assert_eq!(
        reported(RetryPolicy::steps(3, &[SECOND, MAX_RETRY_BACKOFF + SECOND])),
        Err(TaskOptionsError::RetryBackoffTooLarge)
    );
}

/// 没有退避表的策略编码与加入退避表之前逐字节相同（信封、Cron 模板、wire 与幂等指纹都按它写），
/// 带退避表的策略在末尾追加表，读回相等。
#[test]
fn policies_without_steps_keep_their_encoded_bytes() {
    let cases: [(RetryPolicy, &[u8]); 4] = [
        (RetryPolicy::none(), &[0x01, 0x00, 0x00, 0x00, 0x00]),
        (
            RetryPolicy::fixed(2, Duration::from_millis(250)).with_attempt_timeout(SECOND * 5),
            &[0x02, 0x00, 0x80, 0xe5, 0x9a, 0x77, 0x01, 0x05, 0x00, 0x00],
        ),
        (
            RetryPolicy::at_least_once(),
            &[0x0a, 0x00, 0x80, 0xca, 0xb5, 0xee, 0x01, 0x00, 0x03],
        ),
        (
            RetryPolicy::steps(3, &[SECOND, SECOND * 30]),
            &[0x03, 0x01, 0x00, 0x00, 0x04, 0x02, 0x01, 0x00, 0x1e, 0x00],
        ),
    ];
    for (policy, bytes) in cases {
        let encoded = encode_bounded(&policy, 256).unwrap();
        assert_eq!(&encoded[..], bytes, "{policy:?}");
        assert_eq!(decode_bounded::<RetryPolicy>(bytes).unwrap(), policy);
    }
}

/// 上一版按四个字段读 `RetryPolicy`，标志位只认 1 与 2，下一个字段是幂等键的 `Option` 标记（只有 0 与 1 合法）。
/// 带退避表的策略标志位总有上一版不认识的位，紧跟其后的项数在两项及以上时不是合法的 `Option` 标记。
#[test]
fn a_steps_policy_is_unreadable_under_the_previous_layout() {
    const PREVIOUS_FLAGS: u8 = 1 | 2;
    for count in 1..=16 {
        let table = vec![SECOND; count];
        let policy = RetryPolicy::steps(3, &table).idempotent();
        let encoded = encode_bounded(&policy, 256).unwrap();
        assert_eq!(&encoded[..4], &[0x03, 0x01, 0x00, 0x00], "{count}");
        assert_ne!(encoded[4] & !PREVIOUS_FLAGS, 0, "{count}");
        assert_eq!(usize::from(encoded[5]), count);
    }
}

#[test]
fn the_cron_options_digest_separates_retry_steps() {
    let options = |table: &[Duration]| {
        TaskOptions::default()
            .with_max_result(128)
            .with_retry(RetryPolicy::steps(3, table))
    };
    let short = options(&[SECOND]);
    assert_eq!(
        short.cron_options_digest(),
        options(&[SECOND]).cron_options_digest()
    );
    assert_ne!(
        short.cron_options_digest(),
        options(&[SECOND, SECOND]).cron_options_digest()
    );
    let fixed = TaskOptions::default()
        .with_max_result(128)
        .with_retry(RetryPolicy::fixed(3, SECOND));
    assert_ne!(short.cron_options_digest(), fixed.cron_options_digest());
}
