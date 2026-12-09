//! 受限 token 经真实 HTTP 与 `AuthPlugin` 调用 task 位置的 procedure：worker 里没有认证会话，权限仍按 token 的 abilities 收窄。

use kxed::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::procedure::{find, Caller, WireOutput};
use std::sync::Arc;

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

struct EditorAuthorizer;

impl Authorizer for EditorAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let scope_ok = !request.context.is_restricted_token
                || request.context.token_abilities.contains("*")
                || request.context.token_abilities.contains(&request.action);
            if request.action.starts_with("posts.") && scope_ok {
                Ok(AuthzDecision::allow(vec!["editor".to_owned()], 0))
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

/// 结果是 worker 里看到的受限 token 权限集合。
#[mutation(name = "it.token_task_grants", permission = "posts.view", task)]
async fn token_task_grants(ctx: &AppCtx) -> Result<Vec<String>, AppErr> {
    let auth_ctx = ctx.auth().auth_context();
    assert!(auth_ctx.is_restricted_token);
    Ok(auth_ctx.token_abilities.into_iter().collect())
}

async fn status(ctx: &AppCtx, task: &str) -> serde_json::Value {
    let registration = find("task.status").expect("task.status is registered");
    let input = serde_json::json!({ "task": task });
    match (registration.call)(ctx.clone(), Caller::in_process(), input).await {
        Ok(WireOutput::Value(view)) => view,
        other => panic!("task.status answered {:?}", other.err()),
    }
}

async fn start(ctx: AppCtx) -> Result<Json<serde_json::Value>, AppErr> {
    let task = ctx.call(token_task_grants, ()).await?;
    loop {
        let view = status(&ctx, task.as_str()).await;
        if !matches!(
            view["status"].as_str(),
            Some("queued" | "running" | "scheduled")
        ) {
            return Ok(Json(view));
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restricted_token_stays_narrowed_inside_the_task_worker() {
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active)
        .with_authorizer(Arc::new(EditorAuthorizer));
    let key = serde_json::json!(
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
    );
    let config = crate::ephemeral::config()
        .with_override("app.key", key)
        .unwrap();
    let running = App::new()
        .config(config)
        .plugin(auth)
        .routes(|router| {
            router.post("/grants-later", start);
        })
        .start()
        .await
        .expect("start");
    let sessions = running.require_state::<AuthGuards>().unwrap();
    let sessions = sessions.get("user").expect("default guard").clone();
    let options = LoginOptions {
        abilities: vec!["posts.view".to_owned()],
        ..LoginOptions::default()
    };
    let issued = sessions
        .issue_token(AuthPrincipal::new("7"), options)
        .await
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let response = client
        .post(format!("http://{}/grants-later", running.http_addr()))
        .bearer_auth(issued.token.expose_secret())
        .send();
    let response = tokio::time::timeout(EVENT_LIMIT, response)
        .await
        .expect("answer in time")
        .expect("response");
    assert_eq!(response.status().as_u16(), 200);
    let view: serde_json::Value = response.json().await.unwrap();
    assert_eq!(view["status"], "succeeded", "{view}");
    assert_eq!(view["output"], serde_json::json!(["posts.view"]));
    running.shutdown().await.unwrap();
}
