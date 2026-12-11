//! 受限只读 MCP 模式示例：PAT 认证 + 精确产品 scope + Cedar 策略裁决 + 行级数据隔离。

use crate::orders::{Order, OrderLookup, Orders};
use kxed::auth::{ActionSchema, BoxFuture, EntityTypeSchema, PrincipalUid, SchemaRegistry};
use kxed::plugins::auth::{AuthError, AuthGuard, AuthGuards, AuthPlugin, CedarAuthorizer};
use kxed::plugins::rpc::mcp::{
    McpPlugin, RestrictedMcpAuthError, RestrictedMcpAuthenticator, RestrictedMcpIdentity,
    RestrictedMcpRequest,
};
use kxed::prelude::*;
use std::sync::Arc;
use std::time::Duration;

pub const PAT_GUARD: &str = "pat";
pub const CUSTOMER_ENTITY: &str = "Shop::Customer";
pub const ORDER_SCOPE: &str = "orders:mcp.read";
pub const ORDER_READ_ACTION: &str = r#"Shop::Action::"OrderRead""#;

const CEDAR_POLICY: &str = r#"
@id("permit-restricted-order-read")
permit(
    principal in Shop::Customer::"1",
    action == Shop::Action::"OrderRead",
    resource
) when {
    context.is_restricted_token
};

@id("permit-customer-2-order-read")
permit(
    principal in Shop::Customer::"2",
    action == Shop::Action::"OrderRead",
    resource
) when {
    context.is_restricted_token
};
"#;

/// Read one order owned by the authenticated PAT caller.
#[query(name = "restricted_order_status", internal)]
pub async fn restricted_order_status(ctx: &AppCtx, input: OrderLookup) -> Result<Order, AppErr> {
    let caller = ctx.require_identity().await?;
    ctx.require_state::<Orders>()?
        .find(caller.subject(), input.order)
}

/// 基于 `AuthGuards` PAT 守卫的受限 MCP 认证器：仅接受 Bearer PAT，撤销后立即 401。
#[derive(Clone, Copy, Debug, Default)]
pub struct PatAuthenticator;

impl RestrictedMcpAuthenticator for PatAuthenticator {
    fn authenticate<'a>(
        &'a self,
        ctx: &'a AppCtx,
        token: &'a str,
        _request: &'a RestrictedMcpRequest,
    ) -> BoxFuture<'a, Result<RestrictedMcpIdentity, RestrictedMcpAuthError>> {
        Box::pin(async move {
            let guards = ctx
                .require_state::<AuthGuards>()
                .map_err(|_| RestrictedMcpAuthError::Unavailable)?;
            let sessions = guards
                .get(PAT_GUARD)
                .ok_or(RestrictedMcpAuthError::Unavailable)?;
            let verified =
                sessions
                    .authenticate_token(token)
                    .await
                    .map_err(|error| match error {
                        AuthError::Unavailable => RestrictedMcpAuthError::Unavailable,
                        _ => RestrictedMcpAuthError::Unauthenticated,
                    })?;
            let principal = PrincipalUid::new(CUSTOMER_ENTITY, verified.subject())
                .map_err(|_| RestrictedMcpAuthError::Forbidden)?;
            let scopes = verified
                .abilities()
                .into_iter()
                .flatten()
                .map(|scope| scope.as_ref().to_owned());
            let mut identity =
                RestrictedMcpIdentity::new(principal, verified.credential_id().unwrap_or_default())
                    .with_scopes(scopes);
            if let Some(tenant) = verified.tenant() {
                identity = identity.with_tenant(tenant);
            }
            Ok(identity)
        })
    }
}

pub fn build_authorizer() -> Result<Arc<dyn Authorizer>, AppErr> {
    let mut registry = SchemaRegistry::new();
    registry
        .register_entity(EntityTypeSchema::new(CUSTOMER_ENTITY))
        .map_err(|err| AppErr::internal(err.to_string()))?;
    registry
        .register_action(ActionSchema {
            id: "Shop::OrderRead".to_owned(),
            namespace: "Shop".to_owned(),
            name: "OrderRead".to_owned(),
            principal_types: vec![CUSTOMER_ENTITY.to_owned()],
            resource_types: vec!["Resource".to_owned()],
            read: true,
            write: false,
            sensitive: false,
        })
        .map_err(|err| AppErr::internal(err.to_string()))?;
    let authorizer = CedarAuthorizer::in_memory(&registry, CEDAR_POLICY)
        .map_err(|err| AppErr::internal(err.to_string()))?;
    Ok(Arc::new(authorizer))
}

pub fn app(loader: ConfigLoader) -> kxed::Result<App> {
    let guard = AuthGuard::personal_access_token(PAT_GUARD)
        .map_err(|err| AppErr::internal(err.to_string()))?;
    let authorizer = build_authorizer()?;
    Ok(App::new()
        .config(loader)
        .provide(Orders::demo())
        .plugin(AuthPlugin::new().guard(guard).with_authorizer(authorizer))
        .plugin(
            McpPlugin::restricted(PatAuthenticator)
                .with_query::<restricted_order_status>(ORDER_SCOPE, ORDER_READ_ACTION)
                .with_timeout(Duration::from_secs(4))
                .with_max_response_bytes(64 * 1024),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::serde_json::{json, Value};
    use kxed::testing::TestApp;

    const ACCEPT: &str = "application/json, text/event-stream";

    async fn start() -> TestApp {
        TestApp::start(app(kxed::testing::config()).unwrap())
            .await
            .unwrap()
    }

    async fn post_mcp(app: &TestApp, token: Option<&str>, body: &Value) -> (u16, Value) {
        let client = match token {
            Some(value) => app.client().with_token(value),
            None => app.client(),
        };
        let response = client
            .post("/mcp")
            .header("accept", ACCEPT)
            .json(body)
            .await;
        let status = response.status();
        let payload = kxed::serde_json::from_slice(&response.bytes()).unwrap_or(Value::Null);
        (status, payload)
    }

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn restricted_mcp_enforces_pat_scope_cedar_row_isolation_and_revocation() {
        let app = start().await;
        let guards = app.app().require_state::<AuthGuards>().unwrap();
        let pat = guards.pat(PAT_GUARD).unwrap();

        let list_req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        let call_42 = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "restricted_order_status", "arguments": { "order": 42 } }
        });
        let call_44 = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "restricted_order_status", "arguments": { "order": 44 } }
        });

        // 1. 匿名请求 tools/list 直接 401。
        let (status, _) = post_mcp(&app, None, &list_req).await;
        assert_eq!(status, 401);

        // 2. 通配符或错误 scope 不得见到或调用受限工具。
        let wildcard = pat
            .issue("1", "wildcard", ["*"], Some(Duration::from_secs(600)))
            .await
            .unwrap();
        let (status, listed) =
            post_mcp(&app, Some(wildcard.token.expose_secret()), &list_req).await;
        assert_eq!(status, 200);
        assert_eq!(listed["result"]["tools"], json!([]));

        // 3. 合法 PAT + 精确 scope + Cedar 放行：目录仅见已注册只读查询，行级隔离生效。
        let allowed = pat
            .issue("1", "agent", [ORDER_SCOPE], Some(Duration::from_secs(600)))
            .await
            .unwrap();
        let token = allowed.token.expose_secret().to_owned();
        let (status, listed) = post_mcp(&app, Some(&token), &list_req).await;
        assert_eq!(status, 200);
        assert_eq!(listed["result"]["tools"].as_array().unwrap().len(), 1);
        assert_eq!(
            listed["result"]["tools"][0]["name"],
            "restricted_order_status"
        );

        let (status, own_order) = post_mcp(&app, Some(&token), &call_42).await;
        assert_eq!(status, 200);
        assert_ne!(own_order["result"]["isError"], true, "{own_order}");
        assert_eq!(own_order["result"]["structuredContent"]["id"], 42);
        assert_eq!(
            own_order["result"]["structuredContent"]["status"],
            "shipped"
        );

        let (status, other_order) = post_mcp(&app, Some(&token), &call_44).await;
        assert_eq!(status, 200);
        assert_eq!(other_order["result"]["isError"], true, "{other_order}");

        // 4. Cedar 未授权主体即使持精确 scope 也被拒绝。
        let denied = pat
            .issue(
                "3",
                "blocked",
                [ORDER_SCOPE],
                Some(Duration::from_secs(600)),
            )
            .await
            .unwrap();
        let (status, denied_list) =
            post_mcp(&app, Some(denied.token.expose_secret()), &list_req).await;
        assert_eq!(status, 200);
        assert_eq!(denied_list["result"]["tools"], json!([]));
        let (status, denied_call) =
            post_mcp(&app, Some(denied.token.expose_secret()), &call_42).await;
        assert_eq!(status, 200);
        assert_eq!(denied_call["result"]["isError"], true);
        assert_eq!(
            denied_call["result"]["structuredContent"]["error"]["status"],
            403
        );

        // 5. 撤销 PAT 后立刻 401。
        assert!(pat.revoke("1", &allowed.session.id).await.unwrap());
        let (status, _) = post_mcp(&app, Some(&token), &list_req).await;
        assert_eq!(status, 401);
        let (status, _) = post_mcp(&app, Some(&token), &call_42).await;
        assert_eq!(status, 401);

        app.shutdown().await.unwrap();
    }
}
