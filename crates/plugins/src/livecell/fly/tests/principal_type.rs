//! 代登录、首屏与 Livecell 命令使用同一主体类型，保留被代登录账户和操作者的 ID。

use super::principal_fixture::{
    PrincipalPage, assert_admin_command, assert_admin_command_with_caps, assert_admin_event,
    principal_types,
};
use super::roster::Roster;
use super::support::Browser;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, EntityUid,
    FilterPlan, FilterRequest, PrincipalUid,
};
use kxed_core::http::Router;
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, GuardName, Identity, RequestContext};
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::NewAccount;
use serde_json::json;
use std::sync::{Arc, Mutex};

const PASSWORD: &str = "correct-horse-battery-staple";

type RecordedRequests = Mutex<Vec<(PrincipalUid, Option<EntityUid>)>>;

struct RecordingAuthorizer {
    principal_type: String,
    requests: RecordedRequests,
}

impl Authorizer for RecordingAuthorizer {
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
            && request.principal.entity_type() == self.principal_type
            && request
                .resource
                .as_ref()
                .is_some_and(|r| r.entity_type() == self.principal_type);
        Box::pin(async move {
            Ok(if allowed {
                AuthzDecision::allow(vec!["impersonate".to_owned()], 0)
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

async fn login(
    principal_type: &str,
    authorizer: Option<Arc<dyn Authorizer>>,
) -> (RunningPluginHarness, Browser, String) {
    let accounts = Arc::new(
        FlyAccounts::new("/account", "/admin", Roster::default())
            .unwrap()
            .with_principal_type(principal_type),
    );
    let mut auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(64).unwrap(), accounts.as_ref().clone())
        .with_sessions();
    if let Some(authorizer) = authorizer {
        auth = auth.with_authorizer(authorizer);
    }
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(auth)
        .plugin(
            FlyAccountPlugin::new(accounts.clone()).with_panels_ctx(move |accounts, _ctx| {
                kxed_livecell::fly::Panel::new("admin", "/admin", accounts)
                    .page("", "Admin Home", || PrincipalPage)
                    .register(&runtime)?;
                Ok(())
            }),
        )
        .plugin(livecell)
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

    (running, browser, root_id)
}

#[tokio::test]
async fn fly_impersonate_and_enrich_viewer_respect_configured_principal_type() {
    for principal_type in principal_types() {
        Box::pin(check_impersonation(&principal_type)).await;
    }
}

async fn check_impersonation(principal_type: &str) {
    let authorizer = Arc::new(RecordingAuthorizer {
        principal_type: principal_type.to_owned(),
        requests: Default::default(),
    });
    let (mut running, mut browser, root_id) = login(principal_type, Some(authorizer.clone())).await;
    let accounts = running.state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let alice_id = admin
        .create_user(NewAccount {
            username: "alice",
            password: PASSWORD,
            display_name: "alice",
        })
        .await
        .unwrap()
        .to_string();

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
    let expected_principal = PrincipalUid::new(principal_type, root_id.as_str()).unwrap();
    let target = EntityUid::new(principal_type, alice_id.as_str()).unwrap();
    for (principal, resource) in recorded {
        assert_eq!(principal, expected_principal);
        assert_eq!(resource.as_ref(), Some(&target));
    }
    assert_admin_event(&mut browser, &target, Some(&root_id)).await;

    let state = running.app_state();
    let identity =
        Identity::new(GuardName::new("user").unwrap(), root_id.as_str(), "session").unwrap();
    let base_viewer = Viewer::authenticated(root_id.as_str()).with_guard("user");

    for authenticated in [Some(&identity), None] {
        let viewer = crate::livecell::viewer_grants::enrich_viewer(
            &state,
            base_viewer.clone(),
            authenticated,
        )
        .await;
        assert_eq!(viewer.principal().as_ref(), Some(&expected_principal));
    }
    let req = RequestContext::new("req", state);
    req.set_identity(Arc::new(identity)).unwrap();
    req.set_principal(PrincipalUid::new("user", root_id.as_str()).unwrap())
        .unwrap();
    let ctx = AppCtx::with_request(req);
    let page_viewer =
        crate::livecell::viewer_grants::ctx_enriched_viewer(&ctx, Some("user"), &HeaderMap::new())
            .await
            .unwrap();
    assert_eq!(page_viewer.principal().as_ref(), Some(&expected_principal));
    let cmd_viewer = crate::livecell::ctx_viewer(&ctx, Some("user")).unwrap();
    assert_eq!(cmd_viewer.principal(), Some(expected_principal));
    let other = crate::livecell::ctx_viewer(&ctx, Some("api")).unwrap();
    assert!(!other.is_authenticated() && other.principal().is_none());
    assert_eq!(
        cmd_viewer, page_viewer,
        "POST /_livecell ctx_viewer must match GET /admin ctx_enriched_viewer"
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn configured_principal_survives_navigation_after_get_admin() {
    for principal_type in principal_types() {
        let (mut running, mut browser, root_id) = login(&principal_type, None).await;
        let expected = PrincipalUid::new(principal_type.as_str(), root_id.as_str()).unwrap();
        let body = assert_admin_command_with_caps(
            &mut browser,
            &expected,
            json!({
                "kind": "navigate", "target": "/admin", "event_id": "nav-1", "payload": {}
            }),
            Some("region-patch"),
        )
        .await;
        assert!(body["effects"].as_array().unwrap().iter().any(|effect| {
            effect["html"]
                .as_str()
                .is_some_and(|html| html.contains(&format!("[{principal_type}#{root_id}]")))
        }));
        let legacy_body = assert_admin_command(
            &mut browser,
            &expected,
            json!({
                "kind": "navigate", "target": "/admin", "event_id": "nav-legacy-1", "payload": {}
            }),
        )
        .await;
        assert!(
            legacy_body["effects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|effect| { effect["kind"] == "redirect" && effect["url"] == "/admin" })
        );
        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn enrich_viewer_uses_auth_config_principal_type_without_fly_accounts() {
    for principal_type in principal_types() {
        let mut running = PluginHarness::new()
            .config_override("auth.default_policy", "anonymous")
            .config_override("auth.principal_type", principal_type.as_str())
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
            Some(PrincipalUid::new(principal_type.as_str(), "42").unwrap())
        );
        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn enrich_viewer_populates_app_roles_and_groups_from_entity_store() {
    use crate::auth::{EntityStore, MemoryEntityStore, StoredEdge};
    use kxed_core::audit::Actor;
    use kxed_core::auth::EntityUid;
    use std::sync::Arc;

    let store = Arc::new(MemoryEntityStore::new());
    let actor = Actor::system();
    let emp = EntityUid::new("Employee", "42").unwrap();
    let direct_role = EntityUid::new("AppRole", "gw_gamestore:site_admin").unwrap();
    let group = EntityUid::new("Group", "media_ops").unwrap();
    let inherited_role = EntityUid::new("AppRole", "gw_gamestore:content_editor").unwrap();
    let expired_role = EntityUid::new("AppRole", "gw_gamestore:expired").unwrap();
    store
        .grant_edge(
            StoredEdge::new(emp.clone(), direct_role, &actor, "test"),
            &actor,
            "test",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(emp.clone(), group.clone(), &actor, "test"),
            &actor,
            "test",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(group, inherited_role, &actor, "test"),
            &actor,
            "test",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(emp, expired_role, &actor, "test").with_expires_at_us(1),
            &actor,
            "test",
        )
        .await
        .unwrap();

    let state = kxed_core::plugin::AppState::default();
    let dyn_store: Arc<dyn EntityStore> = store;
    state.insert("test::entity_store", dyn_store).unwrap();
    let viewer = Viewer::from_principal(PrincipalUid::new("Employee", "42").unwrap());
    let enriched = crate::livecell::viewer_grants::enrich_viewer(&state, viewer, None).await;
    assert_eq!(
        enriched.app_roles(),
        Some(
            &[
                "gw_gamestore:content_editor".to_owned(),
                "gw_gamestore:site_admin".to_owned(),
            ][..]
        )
    );
    assert_eq!(enriched.groups(), Some(&["media_ops".to_owned()][..]));
}
