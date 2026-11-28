use super::blackhole::Blackhole;
use super::pause_scenario::{Paused, EXCLUSIVE};
use super::support::Fixture;
use fred::clients::Pool;
use fred::interfaces::{ClientLike, LuaInterface};
use fred::prelude::{Builder, Config, ReconnectPolicy};
use fred::socket2::TcpKeepalive;
use fred::types::config::UnresponsiveConfig;
use kxed_core::ExposeSecret;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const WORKERS: usize = 32;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_secs(3);
const PAYLOADS: [usize; 4] = [0, 1024, 256 * 1024, 2 * 1024 * 1024];

#[derive(Default)]
struct Tally {
    paired: AtomicU64,
    mismatched: AtomicU64,
    failed: AtomicU64,
    abandoned: AtomicU64,
}

/// 与 `RedisTaskStoreConfig::pool` 的 Fred 连接参数一致，只把命令期限缩短以便在用例时长内多次断连重连。
fn pool(url: &str) -> Pool {
    let url = url.replacen("valkey://", "redis://", 1);
    Builder::from_config(Config::from_url(&url).unwrap())
        .with_connection_config(|connection| {
            connection.connection_timeout = COMMAND_TIMEOUT;
            connection.internal_command_timeout = COMMAND_TIMEOUT;
            connection.max_command_attempts = 1;
            connection.max_command_buffer_len = 1024;
            connection.tcp.nodelay = Some(true);
            connection.unresponsive = UnresponsiveConfig {
                max_timeout: Some(COMMAND_TIMEOUT),
                interval: COMMAND_TIMEOUT / 3,
            };
            connection.tcp.keepalive = Some(
                TcpKeepalive::new()
                    .with_time(Duration::from_secs(15))
                    .with_interval(Duration::from_secs(5)),
            );
        })
        .with_performance_config(|performance| {
            performance.default_command_timeout = COMMAND_TIMEOUT
        })
        .set_policy(ReconnectPolicy::new_exponential(0, 100, 1000, 2))
        .build_pool(4)
        .unwrap()
}

/// 每次调用让服务端回显本次的随机 token；回复体积与外层期限都随机，覆盖部分写入、命令超时与调用方丢弃 future。
async fn probe(pool: Pool, stop: Arc<AtomicBool>, tally: Arc<Tally>) {
    while !stop.load(Ordering::Acquire) {
        let token = uuid::Uuid::new_v4();
        let entropy = token.as_u128();
        let payload = "p".repeat(PAYLOADS[(entropy % 4) as usize]);
        let budget = Duration::from_millis(((entropy >> 8) % 3_000) as u64 + 1);
        let call = pool.next_connected().eval::<String, _, _, _>(
            "return ARGV[1]",
            Vec::<String>::new(),
            vec![token.to_string(), payload],
        );
        match tokio::time::timeout(budget, call).await {
            Ok(Ok(reply)) if reply == token.to_string() => &tally.paired,
            Ok(Ok(_)) => &tally.mismatched,
            Ok(Err(_)) => &tally.failed,
            Err(_) => &tally.abandoned,
        }
        .fetch_add(1, Ordering::Relaxed);
    }
}

fn docker(args: &[&str]) {
    let status = Command::new("docker").args(args).status().unwrap();
    assert!(status.success(), "docker {args:?} failed: {status}");
}

/// Fred 在冻结、服务端挂起、连接被杀、重启与黑洞下断连重连；每个成功回复都必须是本次调用的 token。
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "requires dedicated KXED_TEST_TASK_REDIS_CONTAINER, KXED_TEST_TASK_REDIS_URL and KXED_TEST_NETFILTER_IMAGE"]
async fn fred_replies_stay_paired_through_pause_kill_restart_and_blackhole() {
    let _exclusive = EXCLUSIVE.lock().await;
    let container =
        super::pause_scenario::container("KXED_TEST_TASK_REDIS_CONTAINER", "kxed-task-");
    let image = std::env::var("KXED_TEST_NETFILTER_IMAGE")
        .expect("KXED_TEST_NETFILTER_IMAGE must name an image with iptables");
    let fixture = Fixture::new().await;
    let pool = pool(fixture.config.url.expose_secret());
    let drivers = pool.connect_pool();
    pool.wait_for_connect().await.unwrap();
    let (stop, tally) = (Arc::new(AtomicBool::new(false)), Arc::new(Tally::default()));
    let workers: Vec<_> = (0..WORKERS)
        .map(|_| tokio::spawn(probe(pool.clone(), stop.clone(), tally.clone())))
        .collect();
    tokio::time::sleep(SETTLE).await;
    for freeze in [Duration::from_secs(1), Duration::from_secs(5)] {
        let _paused = Paused::new(&container);
        tokio::time::sleep(freeze).await;
    }
    tokio::time::sleep(SETTLE).await;
    let _: String = fixture
        .client
        .custom(fred::cmd!("CLIENT"), vec!["PAUSE", "3000", "ALL"])
        .await
        .unwrap();
    tokio::time::sleep(SETTLE * 2).await;
    let _: u64 = fixture
        .client
        .custom(
            fred::cmd!("CLIENT"),
            vec!["KILL", "TYPE", "normal", "SKIPME", "yes"],
        )
        .await
        .unwrap();
    tokio::time::sleep(SETTLE).await;
    docker(&["restart", "-t", "0", &container]);
    tokio::time::sleep(SETTLE * 2).await;
    {
        let _blackhole = Blackhole::new(&container, &image);
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    tokio::time::sleep(SETTLE * 3).await;
    stop.store(true, Ordering::Release);
    for worker in workers {
        worker.await.unwrap();
    }
    let counts = [
        &tally.paired,
        &tally.mismatched,
        &tally.failed,
        &tally.abandoned,
    ]
    .map(|count| count.load(Ordering::Relaxed));
    eprintln!(
        "reply pairing: paired={} mismatched={} failed={} abandoned={}",
        counts[0], counts[1], counts[2], counts[3]
    );
    assert_eq!(counts[1], 0, "a call received another call's reply");
    assert!(
        counts[0] > 1_000 && counts[2] > 0 && counts[3] > 0,
        "{counts:?}"
    );
    let probe = tokio::time::timeout(
        COMMAND_TIMEOUT,
        pool.next_connected().eval::<String, _, _, _>(
            "return ARGV[1]",
            Vec::<String>::new(),
            vec!["after"],
        ),
    )
    .await;
    assert_eq!(probe.unwrap().unwrap(), "after");
    pool.quit().await.unwrap();
    for driver in drivers {
        let _ = driver.await;
    }
    fixture.close().await;
}
