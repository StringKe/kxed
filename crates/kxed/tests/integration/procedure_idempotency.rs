//! 真实 HTTP 请求经 `/_rpc` 提交 task 位置的 procedure：同一个 `Idempotency-Key` 只提交一次，不同的键或不同的用户各提交各的；
//! 跨源的 SPA 用 Bearer 不被 CSRF 判定拦下。cookie 身份的判定在 `crates/runtime/tests/procedure/integration/http.rs`。

use kxed::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use kxed::identity::Identity;
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

static RUNS: AtomicU32 = AtomicU32::new(0);

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

struct EveryoneAuthorizer;

impl Authorizer for EveryoneAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if request.action == "jobs.run" {
                Ok(AuthzDecision::allow(vec!["jobs-run".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

#[mutation(name = "it.idempotent_run", permission = "jobs.run", task)]
async fn idempotent_run(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(RUNS.fetch_add(1, Ordering::SeqCst) + 1)
}

/// CSRF 用例单独一个 procedure：与上面共用 `RUNS` 时，两个用例同进程并发会互相改计数。
#[mutation(name = "it.cross_site_write", permission = "jobs.run")]
async fn cross_site_write(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

async fn started() -> (kxed::app::Running, reqwest::Client, String) {
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active)
        .with_authorizer(Arc::new(EveryoneAuthorizer));
    let key = serde_json::json!(
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
    );
    let config = crate::ephemeral::config()
        .with_override("app.key", key)
        .unwrap();
    let running = App::new()
        .config(config)
        .plugin(auth)
        .start()
        .await
        .expect("start");
    let address = format!("http://{}", running.http_addr());
    (
        running,
        reqwest::Client::builder().no_proxy().build().unwrap(),
        address,
    )
}

async fn token(running: &kxed::app::Running, subject: &str) -> String {
    let sessions = running.require_state::<AuthGuards>().unwrap();
    let sessions = sessions.get("user").expect("default guard").clone();
    let issued = sessions
        .issue_token(AuthPrincipal::new(subject), LoginOptions::default())
        .await
        .unwrap();
    issued.token.expose_secret().to_owned()
}

async fn submit(
    client: &reqwest::Client,
    address: &str,
    token: &str,
    key: Option<&str>,
) -> serde_json::Value {
    let mut request = client
        .post(format!("{address}/_rpc/it.idempotent_run"))
        .bearer_auth(token)
        .header("content-type", "application/json")
        .body("null");
    if let Some(key) = key {
        request = request.header("idempotency-key", key);
    }
    let response = tokio::time::timeout(EVENT_LIMIT, request.send())
        .await
        .expect("answer in time")
        .expect("response");
    assert_eq!(response.status().as_u16(), 200);
    response.json().await.unwrap()
}

fn task_id(running: &kxed::app::Running, subject: &str, reply: &serde_json::Value) -> String {
    let token = reply["task"].as_str().expect("signed task ref");
    let guard = kxed::identity::GuardName::new("user").expect("valid guard");
    let who = Identity::new(guard, subject, "bearer").expect("valid identity");
    let (id, procedure) =
        kxed_runtime::procedure::verify_task_ref(running.app(), &who, token).expect("valid ref");
    assert_eq!(procedure, "it.idempotent_run");
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_idempotency_key_submits_the_task_once() {
    const CHILD: &str = "KXED_TEST_IDEMPOTENCY_CLOCK";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "procedure_idempotency::one_idempotency_key_submits_the_task_once",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    RUNS.store(0, Ordering::SeqCst);
    let (running, client, address) = started().await;
    let ann = token(&running, "7").await;
    let bob = token(&running, "8").await;

    let clock = kxed_core::testing::TestClock::new();
    clock.freeze();
    let first = submit(&client, &address, &ann, Some("import-1")).await;
    let first_id = task_id(&running, "7", &first);
    for seconds in [0, 1, 2] {
        clock.travel(std::time::Duration::from_secs(seconds));
        let again = submit(&client, &address, &ann, Some("import-1")).await;
        assert_eq!(
            first_id,
            task_id(&running, "7", &again),
            "the same key names the same task"
        );
    }
    clock.travel_back();
    let other_key = submit(&client, &address, &ann, Some("import-2")).await;
    assert_ne!(first_id, task_id(&running, "7", &other_key));
    let other_user = submit(&client, &address, &bob, Some("import-1")).await;
    assert_ne!(
        first_id,
        task_id(&running, "8", &other_user),
        "keys are scoped by the caller"
    );
    let unkeyed = submit(&client, &address, &ann, None).await;
    assert_ne!(first_id, task_id(&running, "7", &unkeyed));

    let all_ran = tokio::time::timeout(EVENT_LIMIT, async {
        while RUNS.load(Ordering::SeqCst) < 4 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(all_ran.is_ok(), "the four distinct tasks did not all run");
    assert_eq!(
        RUNS.load(Ordering::SeqCst),
        4,
        "seven submissions including three retries are four tasks"
    );

    let invalid = client
        .post(format!("{address}/_rpc/it.idempotent_run"))
        .bearer_auth(&ann)
        .header("content-type", "application/json")
        .header("idempotency-key", "")
        .body("null")
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status().as_u16(), 400);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bearer_call_from_another_site_is_not_refused_by_the_csrf_check() {
    let (running, client, address) = started().await;
    let ann = token(&running, "7").await;
    let cross_site = client
        .post(format!("{address}/_rpc/it.cross_site_write"))
        .bearer_auth(&ann)
        .header("content-type", "application/json")
        .header("sec-fetch-site", "cross-site")
        .header("origin", "https://spa.example.com")
        .body("null")
        .send()
        .await
        .unwrap();
    assert_eq!(
        cross_site.status().as_u16(),
        200,
        "Bearer is exempt from the CSRF check"
    );
    running.shutdown().await.unwrap();
}
