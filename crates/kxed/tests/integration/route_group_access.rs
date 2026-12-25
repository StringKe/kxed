//! 组级 `layer` 的中间件直接取 `AppCtx`：经真实 App 与 `AuthPlugin`，组内每条路由都先过角色检查，结局与在 handler 里调用 `require_role` 相同；组外路由与未匹配的路径不经过它。

use kxed::auth::{
    ActionMeta, ActionSet, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture,
    DenyReason, FilterPlan, FilterRequest,
};
use kxed::http::Request;
use kxed::http::Response;
use kxed::http::middleware::{Next, from_fn};
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use std::sync::Arc;

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpsAction {
    Operator,
}

impl ActionSet for OpsAction {
    const NAMESPACE: &'static str = "Ops";

    fn action_meta(self) -> ActionMeta {
        ActionMeta {
            id: "ops.operator",
            namespace: Self::NAMESPACE,
            name: "Operator",
            resource_type: None,
            read: true,
            write: false,
            sensitive: false,
        }
    }

    fn all_actions() -> &'static [ActionMeta] {
        &[ActionMeta {
            id: "ops.operator",
            namespace: Self::NAMESPACE,
            name: "Operator",
            resource_type: None,
            read: true,
            write: false,
            sensitive: false,
        }]
    }
}

/// 账户 `7` 是 operator，其余账户没有角色。
struct OperatorsAuthorizer;

impl Authorizer for OperatorsAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let allowed = request.principal.id() == "7" && request.action == "ops.operator";
            if allowed {
                Ok(AuthzDecision::allow(vec!["operator".to_owned()], 0))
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

async fn operators_only(request: Request, next: Next) -> Result<Response, AppErr> {
    let (mut parts, body) = request.into_parts();
    let ctx =
        <AppCtx as kxed::http::extract::FromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await?;
    ctx.auth().authorize_action(OpsAction::Operator).await?;
    Ok(next.run(Request::from_parts(parts, body)).await)
}

async fn whoami(ctx: AppCtx) -> Result<String, AppErr> {
    Ok(ctx.require_identity().await?.subject().to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_layer_checks_the_role_through_app_ctx() {
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active)
        .with_authorizer(Arc::new(OperatorsAuthorizer));
    // 全站认证层放行匿名请求，401 与 403 都出自组里的中间件。
    let config = crate::ephemeral::config()
        .with_override("auth.default_policy", kxed::serde_json::json!("anonymous"))
        .unwrap();
    let running = App::new()
        .config(config)
        .plugin(auth)
        .routes(|router| {
            router
                .get("/open", || async { "open" })
                .group("/admin", |admin| {
                    admin
                        .layer(from_fn(operators_only))
                        .get("/me", whoami)
                        .get("/reports/{id}", whoami);
                });
        })
        .start()
        .await
        .expect("start");
    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").expect("default guard").clone();
    let mut tokens = Vec::new();
    for subject in ["7", "8"] {
        // 空 abilities 的 token 没有任何角色，`*` 才取到 `Operators` 给出的全部 grants。
        let options = LoginOptions {
            abilities: vec!["*".to_owned()],
            ..LoginOptions::default()
        };
        let issued = sessions
            .issue_token(AuthPrincipal::new(subject), options)
            .await
            .unwrap();
        tokens.push(issued.token.expose_secret().to_owned());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let base = format!("http://{}", running.http_addr());
    let get = |path: &'static str, token: Option<&str>| {
        let request = client.get(format!("{base}{path}"));
        let request = match token {
            Some(token) => request.bearer_auth(token),
            None => request,
        };
        async move {
            let response = request.send().await.expect("response");
            let status = response.status().as_u16();
            (status, response.text().await.expect("body"))
        }
    };
    let (operator, viewer) = (tokens[0].as_str(), tokens[1].as_str());

    assert_eq!(get("/open", None).await, (200, "open".to_owned()));
    assert_eq!(
        get("/admin/me", Some(operator)).await,
        (200, "7".to_owned())
    );
    assert_eq!(get("/admin/reports/3", Some(operator)).await.0, 200);
    assert_eq!(get("/admin/me", None).await.0, 401);
    assert_eq!(get("/admin/me", Some(viewer)).await.0, 403);
    assert_eq!(get("/admin/reports/3", Some(viewer)).await.0, 403);
    // 中间件只包匹配到的路由：组前缀下不存在的路径仍是 404，不被改成 401。
    assert_eq!(get("/admin/missing", None).await.0, 404);

    // 撤销之后中间件里的检查与 handler 里的一样按认证记录拒绝。
    assert_eq!(sessions.revoke("7", RevokeScope::All).await.unwrap(), 1);
    assert_eq!(get("/admin/me", Some(operator)).await.0, 401);
    running.shutdown().await.expect("shutdown");
}
