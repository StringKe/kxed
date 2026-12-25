//! Item 2 (`allows_mesh_iam_spoke` / `mesh_accessible_apps`) 与 Item 3 (`StatelessSsoClaims` 角色 -> `EntityStore` 映射) 单元测试。

mod access_cases;
mod audit_log_cases;
mod employee_principal_cases;
mod sso_full_snapshot_cases;
mod sso_role_cases;
mod ws_revalidation_cases;

use super::sso::b64_key;
use crate::livecell::FlySsoConfig;
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime, now_unix};
use kxed_core::auth::{
    ActionMeta, ActionSchema, ActionSet, Authorizer, AuthzDecision, AuthzError, AuthzRequest,
    BoxFuture, EntityTypeSchema, FilterPlan, FilterRequest, SchemaFragment,
};
use kxed_core::http::Router;
use kxed_core::http::router::get;
use kxed_core::{AppCtx, AppErr, GuardName, SecretString};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpokeBizAction {
    View,
    Manage,
}

const SPOKE_BIZ_ACTIONS: &[ActionMeta] = &[
    ActionMeta {
        id: "SpokeBiz::View",
        namespace: "SpokeBiz",
        name: "View",
        resource_type: None,
        read: true,
        write: false,
        sensitive: false,
    },
    ActionMeta {
        id: "SpokeBiz::Manage",
        namespace: "SpokeBiz",
        name: "Manage",
        resource_type: None,
        read: false,
        write: true,
        sensitive: false,
    },
];

impl ActionSet for SpokeBizAction {
    const NAMESPACE: &'static str = "SpokeBiz";

    fn action_meta(self) -> ActionMeta {
        match self {
            Self::View => SPOKE_BIZ_ACTIONS[0],
            Self::Manage => SPOKE_BIZ_ACTIONS[1],
        }
    }

    fn all_actions() -> &'static [ActionMeta] {
        SPOKE_BIZ_ACTIONS
    }
}

fn spoke_biz_schema() -> SchemaFragment {
    let mut fragment = SchemaFragment::new(None)
        .with_entity(EntityTypeSchema::new("user").with_member_of(["Role", "AppRole"]))
        .with_entity(EntityTypeSchema::new("AppRole"));
    for meta in SPOKE_BIZ_ACTIONS {
        fragment = fragment.with_action(ActionSchema::from_meta(*meta));
    }
    fragment
}

const SPOKE_BIZ_POLICY: &str = r#"
@id("spoke.panel.admin")
permit(
    principal in Role::"admin",
    action == Fly::Action::"Panel.Access",
    resource
);

@id("spoke.panel.viewer.work")
permit(
    principal in Role::"viewer",
    action == Fly::Action::"Panel.Access",
    resource == Resource::"admin:/admin/work"
);

@id("spoke.app.hub")
permit(
    principal in Role::"viewer",
    action == Fly::Action::"App.Access",
    resource == Resource::"app:hub"
);

@id("spoke.app.orders")
permit(
    principal in Role::"viewer",
    action == Fly::Action::"App.Access",
    resource == Resource::"app:orders"
);

@id("spoke.app.evil")
permit(
    principal in Role::"viewer",
    action == Fly::Action::"App.Access",
    resource == Resource::"app:evil"
);

@id("spoke.biz.admin.manage")
permit(
    principal in Role::"admin",
    action == SpokeBiz::Action::"Manage",
    resource
);

@id("spoke.biz.admin.view")
permit(
    principal in Role::"admin",
    action == SpokeBiz::Action::"View",
    resource
);

@id("spoke.biz.viewer.view")
permit(
    principal in Role::"viewer",
    action == SpokeBiz::Action::"View",
    resource
);

@id("spoke.biz.approle.manage")
permit(
    principal in AppRole::"gw_igaming:finance",
    action == SpokeBiz::Action::"Manage",
    resource
);
"#;

async fn biz_manage(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.auth().authorize_action(SpokeBizAction::Manage).await?;
    Ok("managed")
}

async fn biz_view(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.auth().authorize_action(SpokeBizAction::View).await?;
    Ok("viewed")
}

fn biz_router() -> Router {
    Router::new()
        .route("/api/manage", get(biz_manage))
        .route("/api/view", get(biz_view))
}

pub(super) fn test_spoke_sso(key_seed: u8) -> FlySsoConfig {
    FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_cookie_key(SecretString::from(b64_key(key_seed)))
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["spoke.example.com"])
}

pub(super) fn seal_sso_cookie(
    sso: &FlySsoConfig,
    user_id: &str,
    tenant: &str,
    roles: &[&str],
) -> String {
    let rt = StatelessSsoRuntime::from_config(
        sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let now = now_unix().unwrap();
    let claims = StatelessSsoClaims::new(user_id, now, now + 3600)
        .with_tenant(tenant)
        .with_roles(roles.iter().copied());
    let token = rt.seal(&claims).unwrap();
    format!("kxed_sso={token}")
}

/// 模拟求值报错的 Authorizer，用于验证 fail-closed 行为。
struct ErroringAuthorizer;

impl Authorizer for ErroringAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async { Err(AuthzError::Unavailable("cedar engine unavailable".into())) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Err(AuthzError::Unavailable("cedar engine unavailable".into())) })
    }
}

/// 模拟返回带 errors 的 AuthzDecision（即便 allowed=true 也必须被 enforce_fail_closed 判拒）。
struct EvalErrorDecisionAuthorizer;

impl Authorizer for EvalErrorDecisionAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async {
            let mut decision = AuthzDecision::allow(vec!["buggy".into()], 1);
            decision.errors.push("attribute missing".into());
            Ok(decision)
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Err(AuthzError::Internal("not used".into())) })
    }
}
