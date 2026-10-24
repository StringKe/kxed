use super::support::{admission, Fixture};
use kxed_core::testing::STORAGE_SETTLE;
use kxed_task::storage::TaskStore;
use std::process::Command;
use std::time::{Duration, Instant};

const SERVER_PORT: &str = "6379";
/// 一次存储调用在黑洞下的最长耗时：命令期限即 `connect_timeout`，再留调度余量。
const SLACK: Duration = Duration::from_secs(2);

/// 辅助容器共享专用容器的网络命名空间，持 NET_ADMIN 丢弃服务端口的入站包；
/// 规则只在 Linux netfilter 生效，Docker Desktop 与 OrbStack 的容器同样运行在 Linux 内核里。
pub(super) struct Blackhole<'a> {
    container: &'a str,
    image: &'a str,
}

impl<'a> Blackhole<'a> {
    pub(super) fn new(container: &'a str, image: &'a str) -> Self {
        iptables(container, image, "-I");
        Self { container, image }
    }
}

impl Drop for Blackhole<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = command(self.container, self.image, "-D").status();
        } else {
            iptables(self.container, self.image, "-D");
        }
    }
}

/// 服务端当前的连接数（含查询用的这一条），经容器内的 CLI 读取，不受黑洞规则影响。
pub(super) fn clients(container: &str) -> usize {
    let output = Command::new("docker")
        .args(["exec", container, "sh", "-c"])
        .arg("redis-cli info clients || valkey-cli info clients")
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.trim().strip_prefix("connected_clients:"))
        .unwrap()
        .parse()
        .unwrap()
}

/// 黑洞期间卡在握手里的连接要等规则解除后才被服务端回收；不等它们退出，后面按连接数断言的用例会把它们算进基线。
pub(super) async fn drained(container: &str, baseline: usize) {
    let deadline = Instant::now() + STORAGE_SETTLE;
    while clients(container) > baseline {
        assert!(Instant::now() < deadline, "connections never drained");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn command(container: &str, image: &str, action: &str) -> Command {
    let mut command = Command::new("docker");
    command
        .args(["run", "--rm", "--pull", "never", "--cap-add", "NET_ADMIN"])
        .args(["--network", &format!("container:{container}"), image])
        .args([
            "iptables",
            action,
            "INPUT",
            "!",
            "-i",
            "lo",
            "-p",
            "tcp",
            "--dport",
            SERVER_PORT,
        ])
        .args(["-j", "DROP"]);
    command
}

fn iptables(container: &str, image: &str, action: &str) {
    let status = command(container, image, action).status().unwrap();
    assert!(
        status.success(),
        "iptables {action} in {container} failed: {status}"
    );
}

/// 黑洞后立即停机：在途命令挡在 QUIT 前面，close 在自己的期限内强制关闭连接并成功返回。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires dedicated KXED_TEST_TASK_REDIS_CONTAINER, KXED_TEST_TASK_REDIS_URL and KXED_TEST_NETFILTER_IMAGE"]
async fn closing_right_after_a_blackhole_completes_within_its_budget() {
    let _exclusive = super::pause_scenario::EXCLUSIVE.lock().await;
    let container =
        super::pause_scenario::container("KXED_TEST_TASK_REDIS_CONTAINER", "kxed-task-");
    let image = std::env::var("KXED_TEST_NETFILTER_IMAGE")
        .expect("KXED_TEST_NETFILTER_IMAGE must name an image with iptables");
    let baseline = clients(&container);
    let fixture = Fixture::new().await;
    let store = fixture.store.clone();
    let bound = fixture.config.connect_timeout + SLACK;

    {
        let _blackhole = Blackhole::new(&container, &image);
        let in_flight = (0..4)
            .map(|_| {
                let store = store.clone();
                tokio::spawn(async move { store.health().await })
            })
            .collect::<Vec<_>>();
        tokio::time::sleep(Duration::from_millis(200)).await;
        tokio::time::timeout(bound, store.close())
            .await
            .expect("close outlived its budget under a blackhole")
            .expect("close under a blackhole is a normal completion");
        for call in in_flight {
            assert!(call.await.unwrap().is_err());
        }
    }

    drop(store);
    fixture.close().await;
    drained(&container, baseline).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires dedicated KXED_TEST_TASK_REDIS_CONTAINER, KXED_TEST_TASK_REDIS_URL and KXED_TEST_NETFILTER_IMAGE"]
async fn a_blackholed_server_fails_bounded_and_recovers_without_a_new_store() {
    let _exclusive = super::pause_scenario::EXCLUSIVE.lock().await;
    let container =
        super::pause_scenario::container("KXED_TEST_TASK_REDIS_CONTAINER", "kxed-task-");
    let image = std::env::var("KXED_TEST_NETFILTER_IMAGE")
        .expect("KXED_TEST_NETFILTER_IMAGE must name an image with iptables");
    let baseline = clients(&container);
    let fixture = Fixture::new().await;
    let store = fixture.store.clone();
    let before = admission();
    let id = before.id;
    store.admit(before).await.unwrap();
    let bound = fixture.config.connect_timeout + SLACK;

    {
        let _blackhole = Blackhole::new(&container, &image);
        for _ in 0..3 {
            let health = tokio::time::timeout(bound * 2, store.health())
                .await
                .expect("health call outlived its deadline under a blackhole");
            assert!(health.is_err());
        }
        let admitted = tokio::time::timeout(bound * 2, store.admit(admission()))
            .await
            .expect("admission outlived its deadline under a blackhole");
        assert!(admitted.is_err());
    }

    let restored = Instant::now();
    while store.health().await.is_err() {
        assert!(
            restored.elapsed() < STORAGE_SETTLE,
            "the same store never reconnected"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(store.inspect(id).await.unwrap().found().is_some());
    store.admit(admission()).await.unwrap();
    drop(store);
    fixture.close().await;
    drained(&container, baseline).await;
}
