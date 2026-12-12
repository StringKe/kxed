//! 回归测试：配置 `principal_type = "Employee"`（经 `FlyAccounts::with_principal_type` 或 `auth.principal_type`）后，
//! `/account/impersonate` 的 `Auth::Action::"Impersonate"` 请求主体与资源均为 `Employee::"<id>"`，
//! 且 `enrich_viewer` / Livecell 页面入口产出的 `Viewer.principal()` 为 `Employee::"<id>"`（不退化为 `user::"<id>"`）。

use super::roster::Roster;
use super::support::Browser;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::http::{HeaderMap, StatusCode};
use axum::Router;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, EntityUid,
    FilterPlan, FilterRequest, PrincipalUid,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, GuardName, Identity, RequestContext};
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::Viewer;
use std::sync::{Arc, Mutex};

const PASSWORD: &str = "correct-horse-battery-staple";

type RecordedRequests = Arc<Mutex<Vec<(PrincipalUid, Option<EntityUid>)>>>;

#[derive(Clone, Default)]
struct RecordingEmployeeAuthorizer {
    requests: RecordedRequests,
}

impl Authorizer for RecordingEmployeeAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        if request.action == "Auth::Action::\"Impersonate\"" {
            self.requests
                .lock()
                .unwrap()
                .push((request.principal.clone(), request.resource.clone()));
        }
        let allowed = request.action == "Auth::Action::\"Impersonate\""
            && request.principal.entity_type() == "Employee"
            && request
                .resource
                .as_ref()
                .is_some_and(|r| r.entity_type() == "Employee");
        Box::pin(async move {
            Ok(if allowed {
                AuthzDecision::allow(vec!["employee-impersonate".to_owned()], 0)
            } else {
                AuthzDecision::deny(Vec::new(), DenyReason::NoMatchingPermit, 0)
            })
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

#[tokio::test]
async fn fly_impersonate_and_enrich_viewer_respect_configured_employee_principal_type() {
    let authorizer = RecordingEmployeeAuthorizer::default();
    let accounts = Arc::new(
        FlyAccounts::new("/account", "/admin", Roster::default())
            .unwrap()
            .with_principal_type("Employee"),
    );
    let auth_store = MemoryAuthStore::new(64).unwrap();
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(auth_store, accounts.as_ref().clone())
                .with_sessions()
                .with_authorizer(Arc::new(authorizer.clone())),
        )
        .plugin(LivecellPlugin::new())
        .plugin(FlyAccountPlugin::new(accounts.clone()))
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let admin = accounts.admin().unwrap();
    let root_id = admin
        .create_user(NewAccount {
            username: "root",
            password: PASSWORD,
            display_name: "root",
        })
        .await
        .unwrap()
        .to_string();
    let alice_id = admin
        .create_user(NewAccount {
            username: "alice",
            password: PASSWORD,
            display_name: "alice",
        })
        .await
        .unwrap()
        .to_string();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let login_page = browser.get("/account/login").await;
    let signed_in = browser
        .post(
            "/account/login",
            &login_page.csrf(),
            &[("username", "root"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);

    let confirm = browser
        .get(&format!("/account/impersonate?user={alice_id}"))
        .await;
    assert_eq!(confirm.status, StatusCode::OK, "{}", confirm.html);

    let submitted = browser
        .post(
            "/account/impersonate",
            &confirm.csrf(),
            &[("user", alice_id.as_str())],
        )
        .await;
    assert_eq!(
        submitted.status,
        StatusCode::SEE_OTHER,
        "{}",
        submitted.html
    );

    let recorded = authorizer.requests.lock().unwrap().clone();
    assert_eq!(
        recorded.len(),
        3,
        "confirm (1) + submit admitted (1) + AuthSessions::impersonate (1) must all inspect Auth::Action::\"Impersonate\""
    );
    let expected_principal = PrincipalUid::new("Employee", root_id.as_str()).unwrap();
    let expected_resource = Some(EntityUid::new("Employee", alice_id.as_str()).unwrap());
    for (principal, resource) in recorded {
        assert_eq!(principal, expected_principal);
        assert_eq!(resource, expected_resource);
    }

    // enrich_viewer（含 HTTP / WS / SSE 与 forward inbound 无 identity 路径）均产出 Employee::"<id>"
    let state = running.app_state();
    let identity =
        Identity::new(GuardName::new("user").unwrap(), root_id.as_str(), "session").unwrap();
    let base_viewer = Viewer::authenticated(root_id.as_str()).with_guard("user");

    let enriched_with_id =
        crate::livecell::viewer_grants::enrich_viewer(&state, base_viewer.clone(), Some(&identity))
            .await;
    assert_eq!(
        enriched_with_id.principal(),
        Some(expected_principal.clone())
    );

    let enriched_without_id =
        crate::livecell::viewer_grants::enrich_viewer(&state, base_viewer, None).await;
    assert_eq!(
        enriched_without_id.principal(),
        Some(expected_principal.clone())
    );

    // ctx_enriched_viewer 即使上游 RequestContext 挂的是 user::"<id>" 也不得退化
    let req = RequestContext::new("req", state.clone());
    req.set_identity(Arc::new(identity)).unwrap();
    req.set_principal(PrincipalUid::new("user", root_id.as_str()).unwrap())
        .unwrap();
    let ctx = AppCtx::with_request(req);
    let page_viewer =
        crate::livecell::viewer_grants::ctx_enriched_viewer(&ctx, Some("user"), &HeaderMap::new())
            .await
            .unwrap();
    assert_eq!(page_viewer.principal(), Some(expected_principal));

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn enrich_viewer_uses_auth_config_principal_type_without_fly_accounts() {
    let mut running = PluginHarness::new()
        .config_override("auth.default_policy", "anonymous")
        .config_override("auth.principal_type", "Employee")
        .plugin(AuthPlugin::new())
        .plugin(LivecellPlugin::new())
        .boot()
        .await
        .unwrap();

    let state = running.app_state();
    let identity = Identity::new(GuardName::new("user").unwrap(), "42", "session").unwrap();
    let viewer = Viewer::authenticated("42").with_guard("user");
    let enriched =
        crate::livecell::viewer_grants::enrich_viewer(&state, viewer, Some(&identity)).await;
    assert_eq!(
        enriched.principal(),
        Some(PrincipalUid::new("Employee", "42").unwrap())
    );
    running.shutdown().await.unwrap();
}
