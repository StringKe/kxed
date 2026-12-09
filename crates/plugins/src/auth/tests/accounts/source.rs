//! 来源额度 `SOURCE_QUOTA`：查库之前原子地占一次，成功的登录原子地退回这一次，失败尝试并发也越不过上限；进程内与 Redis 两个限流后端。

use super::login::{from, wrong};
use super::{harness, password, refused, unique};
use crate::auth::{AuthSessions, LOGIN_QUOTA, SOURCE_QUOTA};
use crate::security::RateLimiter;
use kxed_core::testing::{RunningPluginHarness, TestClock};
use sea_orm::DatabaseConnection;

/// 没注册 `SecurityPlugin` 时账户表用 `AuthPlugin` 发布的进程内计数。
fn limiter(running: &RunningPluginHarness) -> RateLimiter {
    running
        .require_state::<crate::auth::ctx::ProcessTwoFactor>()
        .unwrap()
        .0
        .clone()
}

fn source_key(running: &RunningPluginHarness, ip: &str) -> String {
    let sessions = running.require_state::<AuthSessions>().unwrap();
    format!("{}|{ip}", sessions.guard().as_str())
}

/// 每次尝试先占来源的跨用户名额度；用满后查库之前就 429：账户表删掉后这个来源仍得到 429，另一个来源才看到存储不可用。
#[tokio::test]
async fn sqlite_a_refused_source_is_turned_away_before_the_lookup() {
    use crate::auth::accounts::drop_tables;
    const CHILD: &str = "KXED_TEST_AUTH_SOURCE_QUOTA_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "auth::tests::accounts::source::sqlite_a_refused_source_is_turned_away_before_the_lookup",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "source quota subprocess: {stdout}\n{stderr}"
        );
        return;
    }
    // 固定进程级时钟，SQLite 清表期间不会恢复来源额度，也不会影响同进程的其他用例。
    let clock = TestClock::new();
    clock.freeze();
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("source")));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut running = harness(&url).boot().await.unwrap();
    let hank = unique("hank");
    from(&running, "192.0.2.20")
        .register(&hank, password())
        .await
        .unwrap();
    let source = from(&running, "192.0.2.21");
    for index in 0..LOGIN_QUOTA.burst() + 1 {
        let ghost = unique(&format!("ghost{index}"));
        let status = refused(source.login(&ghost, wrong()).await).0;
        assert!(status == 401 || status == 429, "{status}");
    }
    let key = source_key(&running, "192.0.2.21");
    let limiter = limiter(&running);
    let left = limiter.peek(&SOURCE_QUOTA, &key).await.unwrap().remaining();
    assert!(
        left < SOURCE_QUOTA.burst(),
        "refused attempts are counted per source"
    );
    let filled = limiter.hit(&SOURCE_QUOTA, &key, left).await.unwrap();
    assert_eq!(filled.remaining(), 0);
    let database = running.require_state::<DatabaseConnection>().unwrap();
    drop_tables(&database).await.unwrap();
    assert_eq!(
        refused(source.login(&hank, password()).await),
        (429, "rate_limited".to_owned())
    );
    let other = from(&running, "192.0.2.22").login(&hank, password()).await;
    assert_eq!(
        refused(other).0,
        503,
        "the table is gone, so the 429 came before the lookup"
    );
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

/// 成功的登录恰好退回自己占的一次：失败一次后剩余少一，再成功一次剩余不变，既不多扣也不把失败的那次一起退掉。
#[tokio::test]
async fn sqlite_a_successful_login_gives_back_exactly_its_own_attempt() {
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("refund")));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut running = harness(&url).boot().await.unwrap();
    let iris = unique("iris");
    let source = from(&running, "192.0.2.40");
    source.register(&iris, password()).await.unwrap();
    let key = source_key(&running, "192.0.2.40");
    let limiter = limiter(&running);
    assert_eq!(
        refused(source.login(&unique("ghost"), wrong()).await),
        (401, "invalid_credentials".to_owned())
    );
    let before = limiter.peek(&SOURCE_QUOTA, &key).await.unwrap().remaining();
    assert_eq!(before, SOURCE_QUOTA.burst() - 1, "the failure is counted");
    if let Err(error) = source.login(&iris, password()).await {
        panic!("the correct password logs in from the counted source: {error:?}");
    }
    let after = limiter.peek(&SOURCE_QUOTA, &key).await.unwrap().remaining();
    assert_eq!(after, before, "the success gives back only its own attempt");
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

/// 同一来源并发登录在查库前原子扣减来源配额：抵达查库（401 或哈希繁忙 503 `password_busy`）的请求不超过 `SOURCE_QUOTA`，其余在查库前直接返回 429。
#[tokio::test]
async fn sqlite_concurrent_attempts_from_one_source_stay_within_its_quota() {
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("concurrent")));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut running = harness(&url).boot().await.unwrap();
    let source = from(&running, "192.0.2.30");
    let mut names = Vec::new();
    for index in 0..SOURCE_QUOTA.burst() * 2 {
        let name = unique(&format!("ivy{index}"));
        source.register(&name, password()).await.unwrap();
        names.push(name);
    }
    let mut attempts = tokio::task::JoinSet::new();
    for name in names {
        let source = source.clone();
        attempts.spawn(async move { refused(source.login(&name, wrong()).await) });
    }
    let refusals = attempts.join_all().await;
    let looked_up = reached_table(&refusals);
    let turned_away = refusals
        .iter()
        .filter(|(_, code)| code == "rate_limited")
        .count();
    assert_eq!(looked_up + turned_away, refusals.len(), "{refusals:?}");
    assert!(
        looked_up <= SOURCE_QUOTA.burst() as usize,
        "{looked_up} concurrent attempts reached the account table"
    );
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

/// 混合成功与失败的并发登录中，抵达账户表的失败尝试仍不超过 `SOURCE_QUOTA`（退回与扣减交错的原子性由 `kxed-plugins::security` 的 `refund_contract` 覆盖）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sqlite_failures_among_concurrent_successes_stay_within_the_source_quota() {
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("interleaved")));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut running = harness(&url).boot().await.unwrap();
    let source = from(&running, "192.0.2.50");
    let mut attempts = Vec::new();
    for index in 0..SOURCE_QUOTA.burst() * 2 {
        attempts.push((unique(&format!("jay{index}")), false));
    }
    for index in 0..10 {
        attempts.push((unique(&format!("kim{index}")), true));
    }
    for (name, _) in &attempts {
        source.register(name, password()).await.unwrap();
    }
    let mut running_attempts = tokio::task::JoinSet::new();
    for (name, correct) in attempts {
        let source = source.clone();
        running_attempts.spawn(async move {
            let secret = if correct { password() } else { wrong() };
            (correct, source.login(&name, secret).await.map(drop))
        });
    }
    let outcomes = running_attempts.join_all().await;
    let failures: Vec<_> = outcomes
        .into_iter()
        .filter(|(correct, _)| !correct)
        .map(|(_, outcome)| refused(outcome))
        .collect();
    let looked_up = reached_table(&failures);
    assert!(
        looked_up <= SOURCE_QUOTA.burst() as usize,
        "{looked_up} failed attempts reached the account table: {failures:?}"
    );
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

/// `security.rate_limit.backend = "redis"` 时账户表登录使用 `SecurityPlugin` 发布的 Redis 限流器：失败扣减来源配额，成功仅退回本次占用（每次运行采用随机来源地址以隔离共享 Redis 状态）。
#[cfg(feature = "redis")]
#[tokio::test]
#[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_account_login_counts_the_source_in_redis() {
    let redis = std::env::var("KXED_TEST_REDIS_URL")
        .expect("set KXED_TEST_REDIS_URL to a dedicated Redis or Valkey");
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("redis-source")));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut running = harness(&url)
        .config_override("redis.url", redis.as_str())
        .config_override("security.rate_limit.backend", "redis")
        .plugin(crate::redis::RedisPlugin::new())
        .plugin(crate::security::SecurityPlugin::new())
        .boot()
        .await
        .unwrap();
    let limiter = running.require_state::<RateLimiter>().unwrap();
    assert_eq!(format!("{limiter:?}"), "RateLimiter { backend: \"redis\" }");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
        ^ std::process::id();
    let [_, a, b, c] = nanos.to_be_bytes();
    let ip = format!("10.{a}.{b}.{c}");
    let lena = unique("lena");
    let source = from(&running, &ip);
    source.register(&lena, password()).await.unwrap();
    let key = source_key(&running, &ip);
    assert_eq!(
        refused(source.login(&unique("ghost"), wrong()).await),
        (401, "invalid_credentials".to_owned())
    );
    let before = limiter.peek(&SOURCE_QUOTA, &key).await.unwrap().remaining();
    assert_eq!(
        before,
        SOURCE_QUOTA.burst() - 1,
        "the failure is counted in Redis"
    );
    if let Err(error) = source.login(&lena, password()).await {
        panic!("the correct password logs in from the source counted in Redis: {error:?}");
    }
    let after = limiter.peek(&SOURCE_QUOTA, &key).await.unwrap().remaining();
    assert_eq!(after, before, "the success gives back only its own attempt");
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

/// 401 与哈希并发满额的 503 `password_busy` 都说明这次尝试查过账户表。
fn reached_table(refusals: &[(u16, String)]) -> usize {
    refusals
        .iter()
        .filter(|(_, code)| code == "invalid_credentials" || code == "password_busy")
        .count()
}
