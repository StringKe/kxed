use super::server::Server;
use super::service_support::{settings, settled, Host, Probe, EVENT_LIMIT};
use super::support::Fixture;
use kxed_core::AppErr;
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{ResultReadError, TaskLookupError, TaskOutcome, TaskStatusError};
use std::sync::Arc;
use std::time::Duration;

mod backward;
mod misfire;

const RESULT_TTL: Duration = Duration::from_secs(300);
/// 与持久 dispatcher 的回收参数一致：宽限期等于 `result_ttl`。
const PRUNE_LIMIT: usize = 64;

/// 连接地址为 `valkey://` 时启动 Valkey 的 faketime 镜像，否则启动 Redis 的 faketime 镜像。
fn faketime_image() -> String {
    let url = std::env::var("KXED_TEST_TASK_REDIS_URL")
        .expect("KXED_TEST_TASK_REDIS_URL must select a dedicated Redis or Valkey instance");
    let variable = if url.starts_with("valkey") {
        "KXED_TEST_VALKEY_FAKETIME_IMAGE"
    } else {
        "KXED_TEST_REDIS_FAKETIME_IMAGE"
    };
    std::env::var(variable).unwrap_or_else(|_| {
        panic!("{variable} must name the image built by `docker compose --profile tools build`")
    })
}

/// 镜像经 libfaketime 读偏移文件，运行中改偏移就是服务器墙钟跳变；monotonic 时钟不受影响，与 NTP 步进一致。
/// 先写临时文件再 rename：libfaketime 每次取时间都重读偏移文件，读到截断后的空文件会让服务器进程 exit。
fn jump_to(server: &Server, offset_secs: i64) {
    server.shell(&format!("echo {offset_secs:+} > /var/lib/faketime/offset.next && mv /var/lib/faketime/offset.next /var/lib/faketime/offset"));
}

fn status_of(error: impl Into<AppErr>) -> u16 {
    error.into().status().as_u16()
}

/// 服务器墙钟在运行中前跳超过 `result_ttl`：已成功的 Task 在宽限期内读成 410，按 dispatcher 参数执行的回收与同键重提都不删它；前跳越过 `result_ttl` 加宽限期后回收才删除，之后读成 404。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL and the faketime image of the same server (KXED_TEST_REDIS_FAKETIME_IMAGE or KXED_TEST_VALKEY_FAKETIME_IMAGE)"]
async fn a_wall_clock_jump_past_the_result_ttl_reads_as_gone_until_the_grace_ends() {
    let server = Server::start(&faketime_image(), &["--maxmemory-policy", "noeviction"]);
    let fixture = Fixture::at(server.url.clone()).await;
    let mut configured = settings();
    configured.result_ttl = RESULT_TTL;
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, configured).await;
    let submit = || {
        host.service
            .submit(Probe {
                wait: false,
                failures: 0,
            })
            .max_result(128)
            .key("clock-jump")
    };
    let handle = submit().await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .expect("the Task settles before the clock jumps")
        .unwrap();
    assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)));
    let before = fixture.store.clock().await.unwrap();

    jump_to(&server, RESULT_TTL.as_secs() as i64 + 100);
    let jumped = fixture.store.clock().await.unwrap() - before;
    assert!(jumped >= 400_000, "server clock moved only {jumped}ms");
    let read = handle.outcome().await.unwrap_err();
    assert!(matches!(read, ResultReadError::ResultExpired), "{read:?}");
    assert_eq!(status_of(read), 410);
    let status = handle.status().await.unwrap_err();
    assert!(matches!(status, TaskStatusError::Expired), "{status:?}");
    let lookup = host
        .service
        .lookup_task::<Probe>(handle.id())
        .await
        .unwrap_err();
    assert!(matches!(lookup, TaskLookupError::Expired), "{lookup:?}");
    assert_eq!(status_of(lookup), 410);
    assert_eq!(
        fixture.store.prune(PRUNE_LIMIT, RESULT_TTL).await.unwrap(),
        0
    );
    let resubmitted = submit().await.unwrap();
    assert_ne!(resubmitted.id(), handle.id());
    assert!(matches!(
        settled(&resubmitted).await.unwrap().as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    let lookup = host
        .service
        .lookup_task::<Probe>(handle.id())
        .await
        .unwrap_err();
    assert!(matches!(lookup, TaskLookupError::Expired), "{lookup:?}");

    jump_to(&server, RESULT_TTL.as_secs() as i64 * 2 + 100);
    assert!(fixture.store.prune(PRUNE_LIMIT, RESULT_TTL).await.unwrap() >= 1);
    let lookup = host
        .service
        .lookup_task::<Probe>(handle.id())
        .await
        .unwrap_err();
    assert!(matches!(lookup, TaskLookupError::NotFound), "{lookup:?}");
    assert_eq!(status_of(lookup), 404);
    host.service.shutdown().await.unwrap();
    fixture.close().await;
}
