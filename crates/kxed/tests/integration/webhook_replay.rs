//! `Cache::once` 按签名覆盖的字节去重：原样重放与改写未签名的 `X-GitHub-Delivery` 都被认出；处理返回 `Err` 或 panic 后撤销处理中标记；崩溃残留的标记用卡住的处理加应用时钟前移模拟，过了 `WEBHOOK_PROCESSING_TTL` 失效。两种情况下重投都会再处理，成功后的重投按重放返回。

use kxed::crypto::Webhook;
use kxed::plugins::cache::{AppCtxCache, CachePlugin, WEBHOOK_PROCESSING_TTL};
use kxed::prelude::*;
use kxed::testing::{EVENT_LIMIT, TestApp, config};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::Notify;

struct Repo;

impl WebhookSource for Repo {
    const NAME: &'static str = "repo";
    const SCHEME: WebhookScheme = WebhookScheme::Github;
}

static SEEN: Mutex<BTreeSet<Vec<u8>>> = Mutex::new(BTreeSet::new());
static HELD: Notify = Notify::const_new();
static RELEASED: Notify = Notify::const_new();

/// 每个 body 只在第一次处理时失败、panic 或卡住，两个后端的用例用不同的 body 前缀互不影响。
fn first_time(body: &[u8]) -> bool {
    SEEN.lock().unwrap().insert(body.to_vec())
}

async fn receive(ctx: AppCtx, hook: VerifiedWebhook<Repo>) -> Result<&'static str, AppErr> {
    let body = hook.body().clone();
    let processed = ctx
        .cache()?
        .once(&hook, async {
            if body.ends_with(b"fails once") && first_time(&body) {
                return Err(AppErr::internal("processing failed"));
            }
            if body.ends_with(b"panics once") && first_time(&body) {
                panic!("processing panicked");
            }
            if body.ends_with(b"stalls once") && first_time(&body) {
                HELD.notify_one();
                RELEASED.notified().await;
            }
            Ok("processed")
        })
        .await?;
    Ok(processed.unwrap_or("duplicate"))
}

async fn deliver(app: &TestApp, body: &str, delivery: &str) -> (u16, String) {
    let sender = Webhook::new(WebhookScheme::Github, "repo secret").unwrap();
    let mut request = app
        .post("/hooks/repo")
        .header("x-github-delivery", delivery)
        .body(body.to_owned());
    for (name, value) in &sender.sign(body.as_bytes()) {
        request = request.header(name.as_str(), value.to_str().unwrap());
    }
    let response = request.await;
    (response.status(), response.text())
}

fn processed() -> (u16, String) {
    (200, "processed".to_owned())
}

fn duplicate() -> (u16, String) {
    (200, "duplicate".to_owned())
}

/// panic 后的撤销在 drop 时另起任务完成，重投轮询到它生效为止。
async fn redeliver_until_processed(app: &TestApp, body: &str) -> (u16, String) {
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let response = deliver(app, body, "guid-retry").await;
            if response == processed() {
                break response;
            }
            assert_eq!(response, duplicate());
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the processing marker is undone after the panic")
}

fn app(overrides: &[(&str, &str)]) -> App {
    let mut loader = config()
        .with_override("webhooks.repo.secret", "repo secret")
        .unwrap();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    App::new().config(loader).routes(|router| {
        router.post("/hooks/repo", receive);
    })
}

async fn replays_failures_and_crashes(app: App, prefix: &str) {
    Box::pin(async move {
        let app = TestApp::start(app).await.unwrap();
        let body = |name: &str| format!("{prefix} {name}");
        let first = deliver(&app, &body("published"), "guid-1").await;
        let replayed = deliver(&app, &body("published"), "guid-2").await;
        let failed = deliver(&app, &body("fails once"), "guid-3").await;
        let redelivered = deliver(&app, &body("fails once"), "guid-3").await;
        let after_success = deliver(&app, &body("fails once"), "guid-3").await;
        let panicked = deliver(&app, &body("panics once"), "guid-4").await;
        let recovered = redeliver_until_processed(&app, &body("panics once")).await;
        let after_recovery = deliver(&app, &body("panics once"), "guid-4").await;
        let stalled = body("stalls once");
        let crash = async {
            HELD.notified().await;
            let during = deliver(&app, &stalled, "guid-5").await;
            app.clock()
                .travel(WEBHOOK_PROCESSING_TTL + Duration::from_secs(1));
            let after_expiry = deliver(&app, &stalled, "guid-5").await;
            RELEASED.notify_one();
            (during, after_expiry)
        };
        let ((held, (during, after_expiry)), after_crash) =
            tokio::time::timeout(EVENT_LIMIT, async {
                let outcome = tokio::join!(deliver(&app, &stalled, "guid-5"), crash);
                (outcome, deliver(&app, &stalled, "guid-5").await)
            })
            .await
            .expect("the stalled delivery is released");
        app.shutdown().await.unwrap();
        assert_eq!(first, processed());
        assert_eq!(replayed, duplicate());
        assert_eq!(failed.0, 500);
        assert_eq!(
            redelivered,
            processed(),
            "a failed delivery is processed again"
        );
        assert_eq!(after_success, duplicate());
        assert_eq!(panicked.0, 500);
        assert_eq!(recovered, processed());
        assert_eq!(after_recovery, duplicate());
        assert_eq!(
            during,
            duplicate(),
            "a delivery in progress counts as processed"
        );
        assert_eq!(
            after_expiry,
            processed(),
            "a marker older than WEBHOOK_PROCESSING_TTL is left by a crash and no longer blocks"
        );
        assert_eq!(held, processed());
        assert_eq!(after_crash, duplicate());
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn once_recognises_replays_and_reprocesses_after_a_failure_or_a_crash() {
    replays_failures_and_crashes(app(&[]).plugin(CachePlugin::new()), "local").await;
}

/// 同一组场景在共享 Redis cache 上运行：`cargo xtask services rounds --kv <redis|valkey> --only cache`。
#[cfg(feature = "cache-redis")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn once_on_a_redis_cache_reprocesses_after_a_failure_or_a_crash() {
    let url = std::env::var("KXED_TEST_CACHE_REDIS_URL")
        .expect("set KXED_TEST_CACHE_REDIS_URL to a dedicated Redis or Valkey");
    let prefix = format!("test-webhook-{}", std::process::id());
    let overrides = [
        ("redis.url", url.as_str()),
        ("cache.backend", "redis"),
        ("cache.redis.prefix", prefix.as_str()),
    ];
    let app = app(&overrides)
        .plugin(kxed::plugins::redis::RedisPlugin::new())
        .plugin(CachePlugin::new());
    replays_failures_and_crashes(app, &prefix).await;
}
