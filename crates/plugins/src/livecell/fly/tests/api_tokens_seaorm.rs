//! SeaORM + SQLite 端到端集成测试：验证 `FlyAccountPlugin::seaorm` 开启 `.with_api_tokens(..)` 与 `.with_audit_log()` 后，`kxed_audit_log` 审计联动、跨用户越权吊销拦截、模拟登录禁签发以及 `Panel::with_api_tokens` Livecell 面板页全链路。

use super::seaorm::{PASSWORD, TOTP_KEY, database, plugin};
use super::support::Browser;
use crate::auth::AuthSessions;
use crate::livecell::{FlyAccounts, LivecellPlugin};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::extract::Extension;
use kxed_core::http::router::get;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::{AppCtx, AppErr, RequestContext};
use kxed_livecell::fly::Panel;
use kxed_livecell::fly::account::{
    ACTION_ASK_REVOKE, ACTION_CONFIRM_REVOKE, ACTION_ISSUE, AbilityOption, ApiTokenError,
    ApiTokenService, IssueApiTokenRequest, NewAccount,
};
use kxed_livecell::{LiveComponent, RenderCtx, RenderSsr};
use serde_json::json;
use std::sync::{Arc, Mutex};

struct Work;

impl LiveComponent for Work {
    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "Workbench"
    }
}

#[derive(Clone)]
struct AllowOperator(Arc<Mutex<String>>);

impl Authorizer for AllowOperator {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let allowed = request.action == "Auth::Action::\"Impersonate\""
            && request.principal.id() == *self.0.lock().unwrap();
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

fn catalog() -> Vec<AbilityOption> {
    vec![
        AbilityOption::new("reports:read", "Read reports", "Read reports"),
        AbilityOption::new("mcp:invoke", "Invoke MCP", "Call governance tools"),
    ]
}

async fn api_check(
    ctx: AppCtx,
    Extension(request): Extension<RequestContext>,
) -> Result<&'static str, AppErr> {
    let identity = request.identity().ok_or_else(AppErr::unauthorized)?;
    let sessions = ctx.require_state::<AuthSessions>()?;
    if sessions
        .allows(&identity, "reports:read")
        .await
        .map_err(|_| AppErr::unauthorized())?
    {
        Ok("ok")
    } else {
        Err(AppErr::forbidden())
    }
}

fn extract_token(html: &str) -> String {
    let marker = "data-livecell-copy=\"";
    let start = html.find(marker).expect("copy button") + marker.len();
    let end = html[start..].find('"').unwrap();
    html[start..start + end].to_owned()
}

fn extract_hidden(html: &str, name: &str) -> String {
    let needle = format!("name=\"{name}\"");
    let at = html
        .find(&needle)
        .unwrap_or_else(|| panic!("{name} missing"));
    let tag_start = html[..at].rfind('<').unwrap();
    let tag_end = at + html[at..].find('>').unwrap();
    let tag = &html[tag_start..tag_end];
    let val_marker = "value=\"";
    let start = tag.find(val_marker).unwrap() + val_marker.len();
    let end = tag[start..].find('"').unwrap();
    tag[start..start + end].to_owned()
}

async fn sign_in(router: &Router, username: &str) -> Browser {
    let mut browser = Browser {
        router: router.clone(),
        cookie: None,
    };
    let login = browser.get("/account/login").await;
    let posted = browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", username), ("password", PASSWORD)],
        )
        .await;
    assert!(posted.location.is_some(), "{}", posted.html);
    browser
}

async fn audit_rows(db: &DatabaseConnection) -> Vec<(String, String, String, String)> {
    let stmt = Statement::from_string(
        db.get_database_backend(),
        "SELECT subject_id, action, actor_id, changes FROM kxed_audit_log WHERE kind = 'auth' ORDER BY id",
    );
    db.query_all_raw(stmt)
        .await
        .unwrap()
        .into_iter()
        .map(|row| {
            (
                row.try_get_by_index::<String>(0).unwrap(),
                row.try_get_by_index::<String>(1).unwrap(),
                row.try_get_by_index::<String>(2).unwrap(),
                row.try_get_by_index::<String>(3).unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn seaorm_pat_audit_log_cross_user_revoke_block_impersonation_block_and_panel_page() {
    let operator = Arc::new(Mutex::new(String::new()));
    let authorizer: Arc<dyn Authorizer> = Arc::new(AllowOperator(operator.clone()));

    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let panel_runtime = runtime.clone();
    let fly = plugin()
        .with_authorizer(authorizer)
        .with_api_tokens(catalog())
        .with_audit_log()
        .with_panels(move |panels| {
            Panel::new("admin", "/t/{tenant}", panels.accounts())
                .tenant_parameter("tenant")
                .page("admin", "Workbench", || Work)
                .with_api_tokens(catalog())
                .register(&panel_runtime)?;
            Ok(())
        });

    let mut running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "365d")
        .plugin(livecell)
        .bundle(fly)
        .boot_http(Router::new().route("/api/check", get(api_check)), None)
        .await
        .unwrap();

    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("alpha", "Alpha").await.unwrap();
    let mut ids = Vec::new();
    for username in ["root", "alice", "bob"] {
        let id = admin
            .create_user(NewAccount {
                username,
                display_name: username,
                password: PASSWORD,
            })
            .await
            .unwrap();
        admin
            .add_member_in_tenant(id, "alpha", "member")
            .await
            .unwrap();
        ids.push(id);
    }
    let (root_id, alice_id) = (ids[0].to_string(), ids[1].to_string());
    *operator.lock().unwrap() = root_id.clone();

    let router = running.http().unwrap();
    let mut alice = sign_in(&router, "alice").await;
    let mut bob = sign_in(&router, "bob").await;
    let mut root = sign_in(&router, "root").await;

    let page = alice.get("/account/tokens").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    let issued = alice
        .post(
            "/account/tokens",
            &page.csrf(),
            &[
                ("name", "Nightly Export"),
                ("abilities", "reports:read"),
                ("expires_in_days", "365"),
            ],
        )
        .await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.html);
    let plain = extract_token(&issued.html);
    let token_id = extract_hidden(&issued.html, "token_id");

    let db = running.require_state::<DatabaseConnection>().unwrap();
    let rows = audit_rows(&db).await;
    assert!(
        rows.iter()
            .any(|(subject, action, actor, changes)| subject == &alice_id
                && action == "token_issued"
                && actor == &alice_id
                && changes.contains("Nightly Export")
                && !changes.contains(&plain)),
        "{rows:?}"
    );

    let bob_page = bob.get("/account/tokens").await;
    assert!(!bob_page.html.contains("Nightly Export"));
    let cross_revoke = bob
        .post(
            "/account/tokens/revoke",
            &bob_page.csrf(),
            &[("token_id", token_id.as_str())],
        )
        .await;
    assert_eq!(cross_revoke.status, StatusCode::NOT_FOUND);

    let ok_req = Request::get("/api/check")
        .header(header::AUTHORIZATION, format!("Bearer {plain}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().call_oneshot(ok_req).await.status(),
        StatusCode::OK
    );

    let confirm = root
        .get(&format!("/account/impersonate?user={alice_id}"))
        .await;
    assert_eq!(confirm.status, StatusCode::OK);
    let entered = root
        .post(
            "/account/impersonate",
            &confirm.csrf(),
            &[("user", alice_id.as_str())],
        )
        .await;
    assert!(entered.location.is_some());

    let imp_page = root.get("/account/tokens").await;
    assert_eq!(imp_page.status, StatusCode::OK);
    assert!(
        imp_page
            .html
            .contains("Personal API tokens cannot be issued while acting as another user")
    );
    let blocked = root
        .post(
            "/account/tokens",
            &imp_page.csrf(),
            &[
                ("name", "Forbidden"),
                ("abilities", "reports:read"),
                ("expires_in_days", "7"),
            ],
        )
        .await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN);

    let sessions = running.require_state::<AuthSessions>().unwrap();
    let imp_session = sessions
        .sessions(&alice_id)
        .await
        .unwrap()
        .into_iter()
        .find(|info| info.impersonator.as_deref() == Some(root_id.as_str()))
        .unwrap();
    let imp_viewer = kxed_livecell::Viewer::authenticated(alice_id.as_str())
        .with_guard("user")
        .with_impersonator(root_id.as_str())
        .with_auth_session(imp_session.id.as_str());
    assert_eq!(
        accounts
            .issue(
                &imp_viewer,
                IssueApiTokenRequest {
                    name: "Direct".into(),
                    abilities: vec!["reports:read".into()],
                    expires_in_days: 7,
                },
            )
            .await,
        Err(ApiTokenError::ImpersonationForbidden)
    );

    let alice_session = sessions
        .sessions(&alice_id)
        .await
        .unwrap()
        .into_iter()
        .find(|info| info.kind == crate::auth::AuthKind::Session && info.impersonator.is_none())
        .unwrap();
    let alice_viewer = kxed_livecell::Viewer::authenticated(alice_id.as_str())
        .with_guard("user")
        .with_tenant("alpha")
        .with_auth_session(alice_session.id.as_str());
    let mut panel_page = runtime
        .test("/t/alpha/account/tokens", alice_viewer.clone())
        .await
        .unwrap();
    assert!(panel_page.html().contains("Nightly Export"));
    panel_page
        .set("field:name", "Panel MCP")
        .set("field:abilities", json!(["mcp:invoke"]))
        .set("field:expires_in_days", "30");
    panel_page.submit(ACTION_ISSUE).await.unwrap();
    let panel_plain = extract_token(panel_page.html());
    assert!(panel_plain.starts_with("kxt2_"));
    let panel_reloaded = runtime
        .test("/t/alpha/account/tokens", alice_viewer)
        .await
        .unwrap();
    assert!(!panel_reloaded.html().contains(&panel_plain));
    assert!(panel_reloaded.html().contains("Panel MCP"));

    panel_page
        .call(ACTION_ASK_REVOKE, [json!(token_id.clone())])
        .await
        .unwrap();
    panel_page
        .call(ACTION_CONFIRM_REVOKE, [json!(token_id)])
        .await
        .unwrap();
    assert!(!panel_page.html().contains("Nightly Export"));

    let after_revoke = Request::get("/api/check")
        .header(header::AUTHORIZATION, format!("Bearer {plain}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().call_oneshot(after_revoke).await.status(),
        StatusCode::UNAUTHORIZED
    );

    const AUDIT_POLL_STEP: std::time::Duration = std::time::Duration::from_millis(20);
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let mut rows;
    loop {
        rows = audit_rows(&db).await;
        if rows.iter().any(|(subject, action, actor, _)| {
            subject == &alice_id && action == "revoke" && actor == &alice_id
        }) {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("missing revoke audit row: {rows:?}");
        }
        tokio::time::sleep(AUDIT_POLL_STEP).await;
    }

    running.shutdown().await.unwrap();
}
