use super::support::{admission, claim, until, Fixture};
use bytes::Bytes;
use fred::interfaces::ClientLike;
use kxed_task::storage::{TaskCheckpoint, TaskStore, TaskStoreError};
use kxed_task::TaskStatus;
use std::time::Duration;

fn progress(
    attempt: u32,
    sequence: u64,
    input: &'static [u8],
    status: TaskStatus,
) -> TaskCheckpoint {
    TaskCheckpoint {
        input: Bytes::from_static(input),
        due_unix_millis: 0,
        status,
        attempt,
        sequence,
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_late_checkpoint_cannot_roll_back_the_attempt_within_its_lease() {
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture.store.claim(claim(1)).await.unwrap()[0]
        .lease
        .unwrap();
    let begin = progress(1, 1, b"begin-1", TaskStatus::Running);
    let retry = progress(2, 2, b"retry-2", TaskStatus::Scheduled);
    assert!(fixture
        .store
        .checkpoint(lease, begin.clone())
        .await
        .unwrap());
    assert!(fixture
        .store
        .checkpoint(lease, retry.clone())
        .await
        .unwrap());
    // 已写出的 begin 晚于 retry 到达：拒绝写入，记录保持下一次 attempt。
    assert!(!fixture.store.checkpoint(lease, begin).await.unwrap());
    let saved = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(saved.admission.input, retry.input);
    assert_eq!(saved.status, TaskStatus::Scheduled);
    assert!(fixture.store.checkpoint(lease, retry).await.unwrap());
    assert!(fixture.store.release(lease).await.unwrap());
    let next = fixture.store.claim(claim(2)).await.unwrap()[0]
        .lease
        .unwrap();
    let fresh = progress(0, 1, b"next-lease", TaskStatus::Running);
    assert!(fixture.store.checkpoint(next, fresh).await.unwrap());
    fixture.close().await;
}

/// interrupt 与 begin 写同一 attempt，只靠写序号区分先后：迟到的 begin 若覆盖 interrupt，
/// 记录回到已开始，下一个 owner 会多计一次接管。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_late_begin_cannot_overwrite_an_interrupt_of_the_same_attempt() {
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture.store.claim(claim(1)).await.unwrap()[0]
        .lease
        .unwrap();
    let begin = progress(1, 1, b"begin-1", TaskStatus::Running);
    let interrupt = progress(1, 2, b"interrupted-1", TaskStatus::Scheduled);
    assert!(fixture
        .store
        .checkpoint(lease, begin.clone())
        .await
        .unwrap());
    assert!(fixture
        .store
        .checkpoint(lease, interrupt.clone())
        .await
        .unwrap());
    assert!(!fixture.store.checkpoint(lease, begin).await.unwrap());
    let saved = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(saved.admission.input, interrupt.input);
    assert_eq!(saved.status, TaskStatus::Scheduled);
    assert!(fixture.store.release(lease).await.unwrap());
    let next = fixture.store.claim(claim(2)).await.unwrap()[0]
        .lease
        .unwrap();
    let rerun = progress(1, 1, b"begin-1-again", TaskStatus::Running);
    assert!(fixture.store.checkpoint(next, rerun).await.unwrap());
    fixture.close().await;
}

fn docker(args: &[&str]) {
    let status = std::process::Command::new("docker")
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "docker {args:?} failed: {status}");
}

/// 服务端不重启、脚本缓存不丢：黑洞挡住重连时，排在重连队列里（尚未写出）的接纳，调用方放弃后不能在恢复后补写。
/// 已写进 socket 的在途命令恢复后落地属于 `CommitUnknown` 的定义，所以先断开已建连接再提交。
#[tokio::test]
#[ignore = "requires dedicated KXED_TEST_TASK_REDIS_CONTAINER, KXED_TEST_TASK_REDIS_URL and KXED_TEST_NETFILTER_IMAGE"]
async fn admissions_abandoned_during_a_blackhole_are_not_written_after_it_lifts() {
    let container =
        super::pause_scenario::container("KXED_TEST_TASK_REDIS_CONTAINER", "kxed-task-");
    let _exclusive = super::pause_scenario::EXCLUSIVE.lock().await;
    let Ok(image) = std::env::var("KXED_TEST_NETFILTER_IMAGE") else {
        eprintln!("UNKNOWN: blackhole case needs KXED_TEST_NETFILTER_IMAGE with iptables");
        return;
    };
    let baseline = super::blackhole::clients(&container);
    let fixture = Fixture::new().await;
    fixture.store.admit(admission()).await.unwrap();
    let abandoned: Vec<_> = (0..2 * fixture.config.max_connections)
        .map(|_| admission())
        .collect();
    {
        let _blackhole = super::blackhole::Blackhole::new(&container, &image);
        docker(&[
            "exec",
            &container,
            "sh",
            "-c",
            "redis-cli client kill type normal skipme yes || valkey-cli client kill type normal skipme yes",
        ]);
        until(async || !fixture.client.is_connected()).await;
        for task in &abandoned {
            let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
            let admitted = fixture.store.admit_within(task.clone(), deadline).await;
            assert_eq!(admitted, Err(TaskStoreError::CommitUnknown(task.id)));
        }
    }
    let healthy = async || {
        let probe = tokio::time::timeout(Duration::from_secs(1), fixture.store.health());
        matches!(probe.await, Ok(Ok(())))
    };
    until(healthy).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    for task in &abandoned {
        assert!(fixture.store.inspect(task.id).await.unwrap().is_none());
    }
    fixture.close().await;
    super::blackhole::drained(&container, baseline).await;
}

/// Redis 停机时排在 fred 重连队列里的接纳，调用方到期放弃后不能在重连后落地；
/// 否则已取消的 linked 任务会在监听放弃之后出现并被执行。
#[tokio::test]
#[ignore = "requires dedicated KXED_TEST_TASK_REDIS_CONTAINER and KXED_TEST_TASK_REDIS_URL"]
async fn admissions_abandoned_while_redis_is_down_are_not_written_after_reconnect() {
    let container =
        super::pause_scenario::container("KXED_TEST_TASK_REDIS_CONTAINER", "kxed-task-");
    let _exclusive = super::pause_scenario::EXCLUSIVE.lock().await;
    let fixture = Fixture::new().await;
    docker(&["stop", "--signal", "SIGKILL", "--timeout", "0", &container]);
    until(async || !fixture.client.is_connected()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let abandoned: Vec<_> = (0..2 * fixture.config.max_connections)
        .map(|_| admission())
        .collect();
    for task in &abandoned {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
        let admitted = fixture.store.admit_within(task.clone(), deadline).await;
        assert_eq!(admitted, Err(TaskStoreError::CommitUnknown(task.id)));
    }
    docker(&["start", &container]);
    let healthy = async || {
        let probe = tokio::time::timeout(Duration::from_secs(1), fixture.store.health());
        matches!(probe.await, Ok(Ok(())))
    };
    until(healthy).await;
    // 每个池内客户端各自重连并清空排队命令，退避上限 1s。
    tokio::time::sleep(Duration::from_secs(3)).await;
    for task in &abandoned {
        assert!(fixture.store.inspect(task.id).await.unwrap().is_none());
    }
    fixture.close().await;
}
