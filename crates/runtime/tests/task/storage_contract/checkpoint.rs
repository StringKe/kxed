use super::{admission, claim, Store};
use bytes::Bytes;
use kxed_runtime::task::storage::TaskCheckpoint;
use kxed_runtime::task::TaskStatus;

fn progress(
    attempt: u32,
    sequence: u64,
    input: &'static [u8],
    status: TaskStatus,
) -> TaskCheckpoint {
    TaskCheckpoint {
        input: Bytes::from_static(input),
        due_unix_ms: 0,
        status,
        attempt,
        sequence,
    }
}

/// 已写出的 begin 晚于 retry 到达：同一租约内拒绝 attempt 倒退的写入，换租约后重新计。
pub async fn a_late_checkpoint_cannot_roll_back_the_attempt_within_its_lease(
    store: Store,
    other: Store,
) {
    let task = admission();
    store.admit(task.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let begin = progress(1, 1, b"begin-1", TaskStatus::Running);
    let retry = progress(2, 2, b"retry-2", TaskStatus::Scheduled);
    assert!(store.checkpoint(lease, begin.clone()).await.unwrap());
    assert!(store.checkpoint(lease, retry.clone()).await.unwrap());
    assert!(!other.checkpoint(lease, begin).await.unwrap());
    let saved = other.get(task.id).await.unwrap().unwrap();
    assert_eq!(saved.admission.input, retry.input);
    assert_eq!(saved.status, TaskStatus::Scheduled);
    assert!(store.checkpoint(lease, retry).await.unwrap());
    assert!(store.release(lease).await.unwrap());
    let next = other.claim(claim(2)).await.unwrap()[0].lease.unwrap();
    let fresh = progress(0, 1, b"next-lease", TaskStatus::Running);
    assert!(other.checkpoint(next, fresh).await.unwrap());
}

/// interrupt 与 begin 写同一 attempt，只靠写序号区分先后：迟到的 begin 若覆盖 interrupt，记录会回到已开始并导致下一任持有者多计一次接管。
pub async fn a_late_begin_cannot_overwrite_an_interrupt_of_the_same_attempt(
    store: Store,
    other: Store,
) {
    let task = admission();
    store.admit(task.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let begin = progress(1, 1, b"begin-1", TaskStatus::Running);
    let interrupt = progress(1, 2, b"interrupted-1", TaskStatus::Scheduled);
    assert!(store.checkpoint(lease, begin.clone()).await.unwrap());
    assert!(store.checkpoint(lease, interrupt.clone()).await.unwrap());
    assert!(!other.checkpoint(lease, begin).await.unwrap());
    let saved = other.get(task.id).await.unwrap().unwrap();
    assert_eq!(saved.admission.input, interrupt.input);
    assert_eq!(saved.status, TaskStatus::Scheduled);
    assert!(store.release(lease).await.unwrap());
    let next = other.claim(claim(2)).await.unwrap()[0].lease.unwrap();
    let rerun = progress(1, 1, b"begin-1-again", TaskStatus::Running);
    assert!(other.checkpoint(next, rerun).await.unwrap());
}

/// `TaskCtx::checkpoint` 在租约下把更大的输入（信封连同业务进度）写回 Running 的同一 attempt，随后的 retry 检查点保留该输入供下一任持有者领取；已交还的租约写入被拒，输入保持不变。
pub async fn a_progress_checkpoint_grows_the_input_for_the_next_owner(store: Store, other: Store) {
    let task = admission();
    store.admit(task.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let begin = progress(1, 1, b"begin-1", TaskStatus::Running);
    assert!(store.checkpoint(lease, begin).await.unwrap());
    let grown = TaskCheckpoint {
        input: Bytes::from(vec![7; 96 * 1024]),
        ..progress(1, 2, b"", TaskStatus::Running)
    };
    assert!(store.checkpoint(lease, grown.clone()).await.unwrap());
    let retry = TaskCheckpoint {
        input: grown.input.clone(),
        ..progress(2, 3, b"", TaskStatus::Scheduled)
    };
    assert!(store.checkpoint(lease, retry).await.unwrap());
    assert!(store.release(lease).await.unwrap());
    let stale = progress(2, 4, b"stale-progress", TaskStatus::Running);
    assert!(!other.checkpoint(lease, stale).await.unwrap());
    let claimed = other.claim(claim(2)).await.unwrap().pop().unwrap();
    assert_eq!(claimed.admission.input, grown.input);
    assert_eq!(claimed.admission.id, task.id);
    assert_ne!(claimed.lease, Some(lease));
}

/// 无法解释的记录计数只在有效租约下递增；已交还的租约调用返回 `None`。
pub async fn unexplained_claims_count_only_under_a_live_lease(store: Store, other: Store) {
    let task = admission();
    store.admit(task.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    assert_eq!(store.hold_unexplained(lease).await.unwrap(), Some(1));
    assert_eq!(other.hold_unexplained(lease).await.unwrap(), Some(2));
    assert!(store.release(lease).await.unwrap());
    assert_eq!(other.hold_unexplained(lease).await.unwrap(), None);
    let next = other.claim(claim(2)).await.unwrap()[0].lease.unwrap();
    assert_eq!(other.hold_unexplained(next).await.unwrap(), Some(3));
}
