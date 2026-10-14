//! `Cache::once` 按签名覆盖的字节去重：原样重放与改写未签名的 `X-GitHub-Delivery` 都被认出；
//! 处理返回 `Err` 或 panic 后去重键撤销，对方原样重投会再处理，处理成功后的重投按重放返回。

use kxed::crypto::{Webhook, WebhookScheme};
use kxed::plugins::cache::{AppCtxCache, CachePlugin};
use kxed::prelude::*;
use kxed::testing::{config, TestApp, EVENT_LIMIT};
use std::sync::atomic::{AtomicBool, Ordering};

struct Repo;

impl WebhookSource for Repo {
    const NAME: &'static str = "repo";
    const SCHEME: WebhookScheme = WebhookScheme::Github;
}

const BODY: &str = r#"{"action":"published"}"#;
static FAILED: AtomicBool = AtomicBool::new(false);
static PANICKED: AtomicBool = AtomicBool::new(false);

async fn receive(ctx: AppCtx, hook: VerifiedWebhook<Repo>) -> Result<&'static str, AppErr> {
    let processed = ctx
        .cache()?
        .once(&hook, async {
            if hook.body()[..] == b"fails once"[..] && !FAILED.swap(true, Ordering::SeqCst) {
                return Err(AppErr::internal("processing failed"));
            }
            if hook.body()[..] == b"panics once"[..] && !PANICKED.swap(true, Ordering::SeqCst) {
                panic!("processing panicked");
            }
            Ok("processed")
        })
        .await?;
    Ok(processed.unwrap_or("duplicate"))
}

async fn deliver(app: &TestApp, body: &'static str, delivery: &str) -> (u16, String) {
    let sender = Webhook::new(WebhookScheme::Github, "repo secret").unwrap();
    let mut request = app
        .post("/hooks/repo")
        .header("x-github-delivery", delivery)
        .body(body);
    for (name, value) in &sender.sign(body.as_bytes()) {
        request = request.header(name.as_str(), value.to_str().unwrap());
    }
    let response = request.await;
    (response.status(), response.text())
}

/// panic 后的撤销在 drop 时另起任务完成，重投轮询到它生效为止。
async fn redeliver_until_processed(app: &TestApp, body: &'static str) -> (u16, String) {
    let processed = (200, "processed".to_owned());
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let response = deliver(app, body, "guid-retry").await;
            if response == processed {
                break response;
            }
            assert_eq!(response, (200, "duplicate".to_owned()));
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the replay key is undone after the panic")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn once_recognises_replays_and_reprocesses_a_redelivery_after_a_failure() {
    let loader = config()
        .with_override("webhooks.repo.secret", "repo secret")
        .unwrap();
    let app = App::new()
        .config(loader)
        .plugin(CachePlugin::new())
        .routes(|router| {
            router.post("/hooks/repo", receive);
        });
    let app = TestApp::start(app).await.unwrap();
    let first = deliver(&app, BODY, "guid-1").await;
    let replayed = deliver(&app, BODY, "guid-2").await;
    let failed = deliver(&app, "fails once", "guid-3").await;
    let redelivered = deliver(&app, "fails once", "guid-3").await;
    let after_success = deliver(&app, "fails once", "guid-3").await;
    let panicked = deliver(&app, "panics once", "guid-4").await;
    let recovered = redeliver_until_processed(&app, "panics once").await;
    let after_recovery = deliver(&app, "panics once", "guid-4").await;
    app.shutdown().await.unwrap();
    assert_eq!(first, (200, "processed".to_owned()));
    assert_eq!(replayed, (200, "duplicate".to_owned()));
    assert_eq!(failed.0, 500);
    assert_eq!(
        redelivered,
        (200, "processed".to_owned()),
        "a failed delivery is processed again"
    );
    assert_eq!(after_success, (200, "duplicate".to_owned()));
    assert_eq!(panicked.0, 500);
    assert_eq!(recovered, (200, "processed".to_owned()));
    assert_eq!(after_recovery, (200, "duplicate".to_owned()));
}
