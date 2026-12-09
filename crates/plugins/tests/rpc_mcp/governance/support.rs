use crate::{item, RefundLedger};
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use kxed_core::plugin::AppState;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{GuardName, Identity, RequestContext};
use kxed_plugins::rpc::mcp::McpPlugin;
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, Database, DatabaseConnection,
};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

struct RoleAuthorizer;

impl Authorizer for RoleAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let allowed = matches!(
                (request.principal.id(), request.action.as_str()),
                ("alice", "role:finance") | ("root", "role:finance" | "role:admin")
            );
            if allowed {
                Ok(AuthzDecision::allow(vec!["mcp-gov-role".to_owned()], 0))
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

pub(crate) async fn memory_db() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let table = Table::create()
        .table("mcp_items")
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(64).not_null())
        .col(
            ColumnDef::new("lock_version")
                .big_integer()
                .not_null()
                .default(0),
        )
        .to_owned();
    db.execute(&table).await.unwrap();
    item::ActiveModel {
        id: Set(1),
        title: Set("initial".to_owned()),
        lock_version: Set(0),
    }
    .insert(&db)
    .await
    .unwrap();
    db
}

pub(crate) async fn boot(plugin: McpPlugin) -> (RunningPluginHarness, Router) {
    let db = memory_db().await;
    let authorizer: Arc<dyn Authorizer> = Arc::new(RoleAuthorizer);

    let running = PluginHarness::new()
        .state(authorizer)
        .state(db)
        .state(RefundLedger::default())
        .plugin(plugin)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let http = with_user_middleware(running.http().unwrap(), running.app_state());
    (running, http)
}

fn with_user_middleware(http: Router, app: AppState) -> Router {
    http.layer(axum::middleware::from_fn(
        move |mut request: Request, next: Next| {
            let app = app.clone();
            async move {
                let context = RequestContext::new("mcp-gov-test", app);
                if let Some(subject) = request
                    .headers()
                    .get("x-test-user")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
                {
                    let guard = GuardName::new("user").unwrap();
                    let identity = Identity::new(guard, subject, "bearer").unwrap();
                    context.set_identity(Arc::new(identity)).unwrap();
                }
                request.extensions_mut().insert(context);
                next.run(request).await
            }
        },
    ))
}

pub(crate) async fn mcp_post(
    http: &Router,
    user: Option<&str>,
    extra_headers: &[(&str, &str)],
    payload: &Value,
) -> (StatusCode, Value) {
    let mut builder = axum::http::Request::post("/mcp").header("content-type", "application/json");
    if let Some(subject) = user {
        builder = builder.header("x-test-user", subject);
    }
    for (name, value) in extra_headers {
        builder = builder.header(*name, *value);
    }
    let body = serde_json::to_string(payload).unwrap();
    let request = builder.body(Body::from(body)).unwrap();
    let response = http.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, json)
}
