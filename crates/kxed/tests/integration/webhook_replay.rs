//! `Cache::first_delivery` 按签名覆盖的字节去重：原样重放与改写未签名的 `X-GitHub-Delivery` 都被认出，处理失败后撤掉记录可以重投。

use kxed::crypto::{Webhook, WebhookScheme};
use kxed::plugins::cache::{AppCtxCache, CachePlugin};
use kxed::prelude::*;
use kxed::testing::{config, TestApp};

struct Repo;

impl WebhookSource for Repo {
    const NAME: &'static str = "repo";
}

const BODY: &str = r#"{"action":"published"}"#;

async fn receive(ctx: AppCtx, hook: VerifiedWebhook<Repo>) -> Result<&'static str, AppErr> {
    let cache = ctx.cache()?;
    if !cache.first_delivery(&hook).await? {
        return Ok("duplicate");
    }
    if hook.body()[..] == b"fail"[..] {
        cache.invalidate(hook.replay_key()).await?;
        return Err(AppErr::internal("processing failed"));
    }
    Ok("processed")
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replayed_github_delivery_is_recognised_even_with_a_new_delivery_header() {
    let loader = config()
        .with_override("webhooks.repo.scheme", "github")
        .unwrap()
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
    let failed = deliver(&app, "fail", "guid-3").await;
    let redelivered = deliver(&app, "fail", "guid-3").await;
    app.shutdown().await.unwrap();
    assert_eq!(first, (200, "processed".to_owned()));
    assert_eq!(replayed, (200, "duplicate".to_owned()));
    assert_eq!(failed.0, 500);
    assert_eq!(redelivered.0, 500, "a failed delivery is processed again");
}
