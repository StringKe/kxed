mod budget;
mod passthrough_and_hooks;
mod runtime;
mod validation;

use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use kxed_core::plugin::AppState;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext};
use kxed_runtime::procedure::{
    Access, Delivery, HttpMethod, HttpRoute, Position, Procedure, ProcedureDescriptor,
    ProcedureGovernance, ProcedureKind,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

use crate::rpc::mcp::{
    McpPlugin, RestrictedMcpAuthError, RestrictedMcpAuthenticator, RestrictedMcpIdentity,
    RestrictedMcpRequest,
};

#[derive(Clone)]
pub(super) struct CallCounter(pub(super) Arc<AtomicUsize>);

#[derive(Clone)]
pub(super) struct DropFlag(pub(super) Arc<AtomicBool>);

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub(super) struct AppsInput {
    #[garde(skip)]
    pub(super) filter: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub(super) struct ObservedOutput {
    pub(super) filter: Option<String>,
    pub(super) principal: String,
    pub(super) tenant: Option<String>,
    pub(super) credential_id: Option<String>,
    pub(super) is_restricted_token: bool,
    pub(super) token_abilities: Vec<String>,
    pub(super) is_cookie_session: bool,
    pub(super) auth_scheme: Option<String>,
}

fn apps_input_schema() -> Value {
    kxed_runtime::procedure::schema_of::<AppsInput>()
}

fn observed_output_schema() -> Value {
    kxed_runtime::procedure::schema_of::<ObservedOutput>()
}

fn empty_schema() -> Value {
    kxed_runtime::procedure::schema_of::<()>()
}

#[derive(Clone, Copy)]
pub(super) struct HubListApps;

impl Procedure for HubListApps {
    type Input = AppsInput;
    type Output = ObservedOutput;

    fn descriptor() -> &'static ProcedureDescriptor {
        static DESC: ProcedureDescriptor = ProcedureDescriptor {
            name: "hub_list_iam_apps",
            kind: ProcedureKind::Query,
            http: None,
            stream: false,
            bind: false,
            internal: true,
            public: false,
            position: Position::Local,
            description: "List IAM apps",
            source: "tests",
            input: apps_input_schema,
            output: observed_output_schema,
            fields: None,
            access: Access::NONE,
            layers: &[],
            idempotent: true,
            recent_auth: None,
            errors: &[],
            delivery: Delivery::Ordered,
            event: None,
            snapshot: None,
            governance: ProcedureGovernance::DEFAULT,
        };
        &DESC
    }

    fn invoke(
        ctx: &AppCtx,
        input: Self::Input,
        _checks: kxed_runtime::procedure::Checks,
    ) -> kxed_runtime::procedure::__BoxFuture<'_, Result<Self::Output, AppErr>> {
        Box::pin(async move {
            if let Some(counter) = ctx.state::<CallCounter>() {
                counter.0.fetch_add(1, Ordering::SeqCst);
            }
            let principal = ctx
                .auth()
                .principal()
                .map(|uid| uid.to_string())
                .unwrap_or_default();
            let auth_ctx = ctx.auth().auth_context();
            Ok(ObservedOutput {
                filter: input.filter,
                principal,
                tenant: auth_ctx.tenant,
                credential_id: auth_ctx.credential_id,
                is_restricted_token: auth_ctx.is_restricted_token,
                token_abilities: auth_ctx.token_abilities.into_iter().collect(),
                is_cookie_session: auth_ctx.is_cookie_session,
                auth_scheme: auth_ctx.auth_scheme,
            })
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct SlowQuery;

impl Procedure for SlowQuery {
    type Input = ();
    type Output = String;

    fn descriptor() -> &'static ProcedureDescriptor {
        static DESC: ProcedureDescriptor = ProcedureDescriptor {
            name: "restricted_slow_query",
            kind: ProcedureKind::Query,
            http: None,
            stream: false,
            bind: false,
            internal: true,
            public: false,
            position: Position::Local,
            description: "Slow query for timeout verification",
            source: "tests",
            input: empty_schema,
            output: empty_schema,
            fields: None,
            access: Access::NONE,
            layers: &[],
            idempotent: true,
            recent_auth: None,
            errors: &[],
            delivery: Delivery::Ordered,
            event: None,
            snapshot: None,
            governance: ProcedureGovernance::DEFAULT,
        };
        &DESC
    }

    fn invoke(
        ctx: &AppCtx,
        _input: Self::Input,
        _checks: kxed_runtime::procedure::Checks,
    ) -> kxed_runtime::procedure::__BoxFuture<'_, Result<Self::Output, AppErr>> {
        let drop_flag = ctx.state::<DropFlag>();
        Box::pin(async move {
            struct DropGuard(Option<Arc<DropFlag>>);
            impl Drop for DropGuard {
                fn drop(&mut self) {
                    if let Some(flag) = &self.0 {
                        flag.0.store(true, Ordering::SeqCst);
                    }
                }
            }
            let _guard = DropGuard(drop_flag);
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok("never".to_owned())
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct LargeQuery;

impl Procedure for LargeQuery {
    type Input = ();
    type Output = String;

    fn descriptor() -> &'static ProcedureDescriptor {
        static DESC: ProcedureDescriptor = ProcedureDescriptor {
            name: "restricted_large_query",
            kind: ProcedureKind::Query,
            http: None,
            stream: false,
            bind: false,
            internal: true,
            public: false,
            position: Position::Local,
            description: "Large payload query",
            source: "tests",
            input: empty_schema,
            output: empty_schema,
            fields: None,
            access: Access::NONE,
            layers: &[],
            idempotent: true,
            recent_auth: None,
            errors: &[],
            delivery: Delivery::Ordered,
            event: None,
            snapshot: None,
            governance: ProcedureGovernance::DEFAULT,
        };
        &DESC
    }

    fn invoke(
        _ctx: &AppCtx,
        _input: Self::Input,
        _checks: kxed_runtime::procedure::Checks,
    ) -> kxed_runtime::procedure::__BoxFuture<'_, Result<Self::Output, AppErr>> {
        Box::pin(async move { Ok("x".repeat(2048)) })
    }
}

macro_rules! invalid_procedure {
    ($name:ident, $proc_name:literal, $kind:expr, $pos:expr, $stream:expr, $public:expr, $http:expr) => {
        #[derive(Clone, Copy)]
        pub(super) struct $name;

        impl Procedure for $name {
            type Input = ();
            type Output = ();

            fn descriptor() -> &'static ProcedureDescriptor {
                static DESC: ProcedureDescriptor = ProcedureDescriptor {
                    name: $proc_name,
                    kind: $kind,
                    http: $http,
                    stream: $stream,
                    bind: false,
                    internal: !$public,
                    public: $public,
                    position: $pos,
                    description: "invalid test procedure",
                    source: "tests",
                    input: empty_schema,
                    output: empty_schema,
                    fields: None,
                    access: Access::NONE,
                    layers: &[],
                    idempotent: false,
                    recent_auth: None,
                    errors: &[],
                    delivery: Delivery::Ordered,
                    event: None,
                    snapshot: None,
                    governance: ProcedureGovernance::DEFAULT,
                };
                &DESC
            }

            fn invoke(
                _ctx: &AppCtx,
                _input: Self::Input,
                _checks: kxed_runtime::procedure::Checks,
            ) -> kxed_runtime::procedure::__BoxFuture<'_, Result<Self::Output, AppErr>> {
                Box::pin(async move { Ok(()) })
            }
        }
    };
}

invalid_procedure!(
    InvalidMutation,
    "invalid_mutation",
    ProcedureKind::Mutation,
    Position::Local,
    false,
    false,
    None
);
invalid_procedure!(
    InvalidRemote,
    "invalid_remote",
    ProcedureKind::Query,
    Position::Dispatch,
    false,
    false,
    None
);
invalid_procedure!(
    InvalidStream,
    "invalid_stream",
    ProcedureKind::Query,
    Position::Local,
    true,
    false,
    None
);
invalid_procedure!(
    InvalidPublic,
    "invalid_public",
    ProcedureKind::Query,
    Position::Local,
    false,
    true,
    None
);
invalid_procedure!(
    InvalidHttp,
    "invalid_http",
    ProcedureKind::Query,
    Position::Local,
    false,
    false,
    Some(HttpRoute {
        method: HttpMethod::Get,
        path: "/invalid",
        status: None,
    })
);

#[derive(Clone)]
pub(super) struct StubAuthenticator;

impl RestrictedMcpAuthenticator for StubAuthenticator {
    fn authenticate<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        token: &'a str,
        _request: &'a RestrictedMcpRequest,
    ) -> BoxFuture<'a, Result<RestrictedMcpIdentity, RestrictedMcpAuthError>> {
        Box::pin(async move {
            let principal = PrincipalUid::new("Hub::Employee", "emp-1").unwrap();
            match token {
                "pat-hub-allow" => Ok(RestrictedMcpIdentity::new(principal, "cred-1")
                    .with_tenant("t-acme")
                    .with_scope("hub:mcp.read")),
                "pat-hub-forbid" => Ok(RestrictedMcpIdentity::new(
                    PrincipalUid::new("Hub::Employee", "emp-denied").unwrap(),
                    "cred-2",
                )
                .with_tenant("t-acme")
                .with_scope("hub:mcp.read")),
                "pat-wildcard" => Ok(RestrictedMcpIdentity::new(principal, "cred-wild")
                    .with_tenant("t-acme")
                    .with_scope("*")),
                "pat-legacy" => Ok(RestrictedMcpIdentity::new(principal, "cred-old")
                    .with_tenant("t-acme")
                    .with_scope("hub.apps.read")),
                "pat-forbidden-endpoint" => Err(RestrictedMcpAuthError::Forbidden),
                "pat-unavailable" => Err(RestrictedMcpAuthError::Unavailable),
                _ => Err(RestrictedMcpAuthError::Unauthenticated),
            }
        })
    }
}

pub(super) struct StubAuthorizer {
    pub(super) allowed_actions: BTreeSet<String>,
    pub(super) forbid_subject: Option<String>,
}

impl Authorizer for StubAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if !request.context.is_restricted_token
                || !request.context.token_abilities.contains(&request.action)
            {
                return Ok(AuthzDecision::deny(
                    vec!["builtin-forbid-restricted-token-out-of-scope".to_owned()],
                    DenyReason::RestrictedTokenOutOfScope,
                    0,
                ));
            }
            if self
                .forbid_subject
                .as_deref()
                .is_some_and(|subject| request.principal.id() == subject)
            {
                return Ok(AuthzDecision::deny(
                    vec!["explicit-forbid".to_owned()],
                    DenyReason::ExplicitForbid {
                        policy_ids: vec!["explicit-forbid".to_owned()],
                    },
                    0,
                ));
            }
            if self.allowed_actions.contains(&request.action) {
                Ok(AuthzDecision::allow(vec!["permit-read".to_owned()], 0))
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

pub(super) async fn boot_restricted(
    plugin: McpPlugin,
    authorizer: Option<Arc<dyn Authorizer>>,
    inject_cookie_identity: bool,
) -> (
    RunningPluginHarness,
    Router,
    Arc<AtomicUsize>,
    Arc<AtomicBool>,
) {
    let counter = Arc::new(AtomicUsize::new(0));
    let drop_flag = Arc::new(AtomicBool::new(false));
    let mut harness = PluginHarness::new()
        .state(CallCounter(Arc::clone(&counter)))
        .state(DropFlag(Arc::clone(&drop_flag)));
    if let Some(authorizer) = authorizer {
        harness = harness.state(authorizer);
    }
    let running = harness
        .plugin(plugin)
        .boot_http(Router::new(), None)
        .await
        .expect("restricted mcp boot");
    let http = with_request_context(
        running.http().unwrap(),
        running.app_state(),
        inject_cookie_identity,
    );
    (running, http, counter, drop_flag)
}

fn with_request_context(http: Router, app: AppState, inject_cookie_identity: bool) -> Router {
    http.layer(axum::middleware::from_fn(
        move |mut request: Request, next: Next| {
            let app = app.clone();
            async move {
                let context = RequestContext::new("req-restricted-test", app);
                if inject_cookie_identity {
                    let guard = GuardName::new("employee").unwrap();
                    let identity = Identity::new(guard, "cookie-user", Identity::SESSION_SCHEME)
                        .unwrap()
                        .as_cookie_session();
                    context.set_identity(Arc::new(identity)).unwrap();
                }
                request.extensions_mut().insert(context);
                next.run(request).await
            }
        },
    ))
}

pub(super) async fn post_mcp(
    http: &Router,
    bearer: Option<&str>,
    body: &Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json");
    if let Some(token) = bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let request = builder
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap();
    let response = http.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}
