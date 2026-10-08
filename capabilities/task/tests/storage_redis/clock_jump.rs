use super::service_support::{options, settings, settled, Host, Probe, EVENT_LIMIT};
use super::support::Fixture;
use kxed_core::AppErr;
use kxed_task::storage::TaskStore;
use kxed_task::{
    IdempotencyKey, InstanceTrigger, ResultReadError, TaskLookupError, TaskOutcome, TaskStatusError,
};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

const RESULT_TTL: Duration = Duration::from_secs(300);
/// 与持久 dispatcher 的回收参数一致：宽限期等于 `result_ttl`。
const PRUNE_LIMIT: usize = 64;

/// 专用 Valkey 容器经 libfaketime 读偏移文件，运行中改偏移就是服务器墙钟跳变；monotonic 时钟不受影响，与 NTP 步进一致。
struct FakeClockServer {
    name: String,
    url: String,
}

impl FakeClockServer {
    fn start(image: &str) -> Self {
        let name = format!("kxed-task-faketime-{}", uuid::Uuid::new_v4().simple());
        docker(&[
            "run",
            "-d",
            "--pull",
            "never",
            "--name",
            &name,
            "-p",
            "127.0.0.1::6379",
            image,
            "valkey-server",
            "--save",
            "",
            "--appendonly",
            "no",
            "--maxmemory-policy",
            "noeviction",
        ]);
        let mut server = Self {
            url: String::new(),
            name,
        };
        let port = docker(&["port", &server.name, "6379/tcp"]);
        let address = port
            .lines()
            .next()
            .expect("published port")
            .trim()
            .to_owned();
        let deadline = Instant::now() + Duration::from_secs(30);
        while !docker_ok(&["exec", &server.name, "valkey-cli", "ping"]) {
            assert!(
                Instant::now() < deadline,
                "{} never answered PING",
                server.name
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        server.url = format!("valkey://{address}/0");
        server
    }

    /// 先写临时文件再 rename：libfaketime 每次取时间都重读偏移文件，读到截断后的空文件会让服务器进程 exit。
    fn jump_to(&self, offset: Duration) {
        let line = format!("echo +{} > /var/lib/faketime/offset.next && mv /var/lib/faketime/offset.next /var/lib/faketime/offset", offset.as_secs());
        docker(&["exec", &self.name, "sh", "-c", &line]);
    }
}

impl Drop for FakeClockServer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .output();
    }
}

fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn docker_ok(args: &[&str]) -> bool {
    Command::new("docker")
        .args(args)
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout.starts_with(b"PONG"))
}

fn status_of(error: impl Into<AppErr>) -> u16 {
    error.into().status().as_u16()
}

/// 服务器墙钟在运行中前跳超过 `result_ttl`：已成功的 Task 在宽限期内读成 410，dispatcher 参数的回收与同键重提都不删它；
/// 前跳越过 `result_ttl` 加宽限期后回收才删除，之后读成 404。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_VALKEY_FAKETIME_IMAGE (docker compose --profile tools build valkey-faketime)"]
async fn a_wall_clock_jump_past_the_result_ttl_reads_as_gone_until_the_grace_ends() {
    let image = std::env::var("KXED_TEST_VALKEY_FAKETIME_IMAGE").expect("KXED_TEST_VALKEY_FAKETIME_IMAGE must name the image built by `docker compose --profile tools build valkey-faketime`");
    let server = FakeClockServer::start(&image);
    let fixture = Fixture::at(server.url.clone()).await;
    let mut configured = settings();
    configured.result_ttl = RESULT_TTL;
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, configured).await;
    let key = IdempotencyKey::new("clock-jump").unwrap();
    let submit = || {
        let options = options().with_idempotency_key(key.clone());
        host.service.submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options,
        )
    };
    let handle = submit().await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .expect("the Task settles before the clock jumps")
        .unwrap();
    assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)));
    let before = fixture.store.clock().await.unwrap();

    server.jump_to(RESULT_TTL + Duration::from_secs(100));
    let jumped = fixture.store.clock().await.unwrap() - before;
    assert!(jumped >= 400_000, "server clock moved only {jumped}ms");
    let read = handle.result().await.unwrap_err();
    assert!(matches!(read, ResultReadError::ResultExpired), "{read:?}");
    assert_eq!(status_of(read), 410);
    let status = handle.status().await.unwrap_err();
    assert!(matches!(status, TaskStatusError::Expired), "{status:?}");
    let lookup = host.service.lookup::<Probe>(handle.id()).await.unwrap_err();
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
    let lookup = host.service.lookup::<Probe>(handle.id()).await.unwrap_err();
    assert!(matches!(lookup, TaskLookupError::Expired), "{lookup:?}");

    server.jump_to(RESULT_TTL * 2 + Duration::from_secs(100));
    assert!(fixture.store.prune(PRUNE_LIMIT, RESULT_TTL).await.unwrap() >= 1);
    let lookup = host.service.lookup::<Probe>(handle.id()).await.unwrap_err();
    assert!(matches!(lookup, TaskLookupError::NotFound), "{lookup:?}");
    assert_eq!(status_of(lookup), 404);
    host.service.shutdown().await.unwrap();
    fixture.close().await;
}
