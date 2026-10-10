use super::support::{admission, until, Fixture};
use fred::interfaces::ClientLike;
use kxed_task::storage::{Inspection, TaskAdmission, TaskStore, TaskStoreError};
use std::time::Duration;

/// 单次健康探测的上限；外层 `until` 才是等待恢复的事件期限。
const HEALTH_PROBE: Duration = Duration::from_secs(1);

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
    let image = std::env::var("KXED_TEST_NETFILTER_IMAGE")
        .expect("KXED_TEST_NETFILTER_IMAGE must name an image with iptables");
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
        let probe = tokio::time::timeout(HEALTH_PROBE, fixture.store.health());
        matches!(probe.await, Ok(Ok(())))
    };
    until(healthy).await;
    retire(&fixture, &container, baseline + 1).await;
    assert_absent(&fixture, &abandoned).await;
    fixture.close().await;
    super::blackhole::drained(&container, baseline).await;
}

/// 关闭 store 并等服务端回收它的全部连接（`remaining` 是其余连接数，含查询用的一条）。
/// 服务端处理完一条连接上送达的全部命令才回收它，所以此后读到的 Absent 不会再被迟到写入推翻。
async fn retire(fixture: &Fixture, container: &str, remaining: usize) {
    until(async || fixture.client.is_connected()).await;
    let _closed = fixture.store.close().await;
    super::blackhole::drained(container, remaining).await;
}

async fn assert_absent(fixture: &Fixture, abandoned: &[TaskAdmission]) {
    let reader = fixture.reconnect().await;
    for task in abandoned {
        let inspection = reader.inspect(task.id).await.unwrap();
        assert!(matches!(inspection, Inspection::Absent));
    }
    reader.close().await.unwrap();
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
        let probe = tokio::time::timeout(HEALTH_PROBE, fixture.store.health());
        matches!(probe.await, Ok(Ok(())))
    };
    until(healthy).await;
    // 重启后的服务端只剩 fixture 的直连客户端与查询用的一条。
    retire(&fixture, &container, 2).await;
    assert_absent(&fixture, &abandoned).await;
    fixture.close().await;
}
