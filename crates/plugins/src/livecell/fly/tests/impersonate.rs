//! 用户管理页的「以此用户身份」：确认页与提交都经应用的 `Policy<AuthPrincipal>`，无权 403；模拟期间请求的审计操作者是真实操作者，「退出模拟」换回操作者自己的登录。

use super::roster::Roster;
use super::seaorm::{PASSWORD, TOTP_KEY, database, plugin};
use super::support::Browser;
use crate::auth::AppCtxAuth;
use crate::livecell::{FlyAccountPlugin, FlyAccounts};
use crate::seaorm::SeaOrmPlugin;
use kxed_core::RequestContext;
use kxed_core::audit::{current_actor, within_request};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::Extension;
use kxed_core::http::extract::Json;
use kxed_core::http::router::get;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::Viewer as LiveViewer;
use kxed_livecell::fly::ResourceContract;
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::sdui::table::TableQuery;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// 每次判定收到的 target subject。
type Targets = Arc<Mutex<Vec<String>>>;

/// 只放行 `operator` 里记下的那个账户，并记下每次模拟判定的 target。
#[derive(Clone)]
struct Operators {
    operator: Arc<Mutex<String>>,
    targets: Targets,
}

impl Authorizer for Operators {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let is_operator = request.principal.id() == *self.operator.lock().unwrap();
        if request.action == "Auth::Action::\"Impersonate\"" {
            let target_id = request
                .resource
                .as_ref()
                .map(|r| r.id().to_owned())
                .unwrap_or_default();
            self.targets.lock().unwrap().push(target_id);
        }
        let allowed = is_operator
            && (request.action == "Auth::Action::\"Impersonate\""
                || request.action == "Account::Action::ManageUsers");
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

/// 这个请求的身份与 handler 里 `current_actor()` 记下的有效审计操作者（模拟期间为 `impersonator`）。
async fn acting(Extension(request): Extension<RequestContext>) -> Json<Value> {
    let actor = within_request(request.clone(), async { current_actor() }).await;
    let identity = request.identity();
    let effective_actor = actor
        .impersonator()
        .map(|impersonator| impersonator.id())
        .or_else(|| actor.id());
    Json(json!({
        "subject": identity.as_ref().map(|identity| identity.subject().to_owned()),
        "actor": effective_actor,
    }))
}

pub(super) struct Fixture {
    pub(super) running: RunningPluginHarness,
    pub(super) root: i64,
    pub(super) alice: i64,
    targets: Targets,
}

impl Fixture {
    pub(super) async fn boot() -> Self {
        let policy = Operators {
            operator: Arc::default(),
            targets: Targets::default(),
        };
        let authorizer: Arc<dyn Authorizer> = Arc::new(policy.clone());
        let harness = database()
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .bundle(plugin().with_authorizer(authorizer));
        Self::boot_with(harness, policy).await
    }

    /// 账户在应用自己的 service 里，不在 SeaORM 账户表：目标的安全戳只经管理面读出。
    async fn on_roster() -> Self {
        let policy = Operators {
            operator: Arc::default(),
            targets: Targets::default(),
        };
        let authorizer: Arc<dyn Authorizer> = Arc::new(policy.clone());
        let accounts = FlyAccounts::new("/account", "/admin", Roster::default()).unwrap();
        let harness = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .plugin(SeaOrmPlugin::new())
            .bundle(FlyAccountPlugin::database(Arc::new(accounts)).with_authorizer(authorizer));
        Self::boot_with(harness, policy).await
    }

    async fn boot_with(harness: PluginHarness, policy: Operators) -> Self {
        let running = harness
            .boot_http(Router::new().route("/acting", get(acting)), None)
            .await
            .unwrap();
        let accounts = running.require_state::<FlyAccounts>().unwrap();
        let admin = accounts.admin().unwrap();
        let mut ids = Vec::new();
        for username in ["root", "alice", "mallory"] {
            let account = NewAccount {
                username,
                display_name: username,
                password: PASSWORD,
            };
            ids.push(admin.create_user(account).await.unwrap());
        }
        *policy.operator.lock().unwrap() = ids[0].to_string();
        Self {
            running,
            root: ids[0],
            alice: ids[1],
            targets: policy.targets,
        }
    }

    pub(super) async fn signed_in(&self, username: &str) -> Browser {
        let mut browser = Browser {
            router: self.running.http().unwrap(),
            cookie: None,
        };
        let page = browser.get("/account/login").await;
        let credentials = [("username", username), ("password", PASSWORD)];
        let signed_in = browser
            .post("/account/login", &page.csrf(), &credentials)
            .await;
        assert!(signed_in.location.is_some(), "{}", signed_in.html);
        browser
    }
}

async fn acting_as(browser: &mut Browser) -> (Option<String>, Option<String>) {
    let reply = browser.get("/acting").await;
    let value: Value = serde_json::from_str(&reply.html).unwrap();
    let text = |key: &str| value[key].as_str().map(str::to_owned);
    (text("subject"), text("actor"))
}

#[tokio::test]
async fn an_operator_acts_as_the_user_and_writes_are_recorded_as_the_operator() {
    acts_as_the_user(Fixture::boot().await).await;
}

#[tokio::test]
async fn impersonation_runs_on_an_application_account_service() {
    acts_as_the_user(Fixture::on_roster().await).await;
}

async fn acts_as_the_user(mut fixture: Fixture) {
    let mut browser = fixture.signed_in("root").await;
    let (root, alice) = (fixture.root.to_string(), fixture.alice.to_string());
    let confirm = browser
        .get(&format!("/account/impersonate?user={alice}"))
        .await;
    assert_eq!(confirm.status, StatusCode::OK, "{}", confirm.html);
    assert!(confirm.html.contains("Act as alice"), "{}", confirm.html);

    let fields = [("user", alice.as_str())];
    let entered = browser
        .post("/account/impersonate", &confirm.csrf(), &fields)
        .await;
    assert!(entered.location.is_some(), "{}", entered.html);
    // 确认页一次，提交时 Fly 与 `AuthSessions::impersonate` 各一次，三次的 target 都是目标账户。
    let targets = fixture.targets.lock().unwrap().clone();
    assert_eq!(targets, vec![alice.clone(), alice.clone(), alice.clone()]);
    let acting = acting_as(&mut browser).await;
    assert_eq!(acting, (Some(alice.clone()), Some(root.clone())));

    let again = browser
        .get(&format!("/account/impersonate?user={root}"))
        .await;
    assert_eq!(
        again.status,
        StatusCode::FORBIDDEN,
        "an impersonated session cannot impersonate"
    );

    let stop = browser.get("/account/stop-impersonating").await;
    assert_eq!(stop.status, StatusCode::OK, "{}", stop.html);
    let back = browser
        .post("/account/stop-impersonating", &stop.csrf(), &[])
        .await;
    assert!(back.location.is_some(), "{}", back.html);
    assert_eq!(
        acting_as(&mut browser).await,
        (Some(root.clone()), Some(root))
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_user_the_policy_refuses_gets_403_and_stays_themselves() {
    let mut fixture = Fixture::boot().await;
    let mut browser = fixture.signed_in("mallory").await;
    let alice = fixture.alice.to_string();
    let confirm = browser
        .get(&format!("/account/impersonate?user={alice}"))
        .await;
    assert_eq!(confirm.status, StatusCode::FORBIDDEN, "{}", confirm.html);
    let profile = browser.get("/account/profile").await;
    let fields = [("user", alice.as_str())];
    let refused = browser
        .post("/account/impersonate", &profile.csrf(), &fields)
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.html);
    let (subject, actor) = acting_as(&mut browser).await;
    assert_ne!(subject, Some(alice));
    assert_eq!(subject, actor);
    fixture.running.shutdown().await.unwrap();
}

/// 目标是自己时确认页与提交同一个 403 结论，不先给出确认页。
#[tokio::test]
async fn acting_as_yourself_is_refused_on_the_confirmation_page() {
    let mut fixture = Fixture::boot().await;
    let mut browser = fixture.signed_in("root").await;
    let root = fixture.root.to_string();
    let confirm = browser
        .get(&format!("/account/impersonate?user={root}"))
        .await;
    assert_eq!(confirm.status, StatusCode::FORBIDDEN, "{}", confirm.html);
    let profile = browser.get("/account/profile").await;
    let fields = [("user", root.as_str())];
    let refused = browser
        .post("/account/impersonate", &profile.csrf(), &fields)
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.html);
    fixture.running.shutdown().await.unwrap();
}

/// 运维 `root` 打开用户管理页时 `alice` 那一行带不带「以此用户身份」的确认页地址。
async fn offered_on_users_page(running: &RunningPluginHarness, root: i64, alice: i64) -> bool {
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("ops", "Ops").await.unwrap();
    admin
        .add_member_in_tenant(root, "ops", "operator")
        .await
        .unwrap();
    let page = accounts.users_resource().unwrap();
    let guard = running.app().default_guard().unwrap();
    let mut viewer = LiveViewer::authenticated(root.to_string())
        .with_guard(guard.as_str())
        .with_tenant("ops")
        .with_principal(PrincipalUid::new(guard.as_str(), root.to_string()).unwrap());
    let authz: Arc<dyn Authorizer> = Arc::new(Operators {
        operator: Arc::new(Mutex::new(root.to_string())),
        targets: Targets::default(),
    });
    viewer = viewer.with_authorizer(authz);
    let rows = page.list(&viewer, &TableQuery::default()).await.unwrap();
    let row = rows
        .records()
        .iter()
        .find(|row| row.key() == alice.to_string());
    row.expect("alice is listed").value()["impersonate_url"].is_string()
}

/// 已注册 `Authorizer` 时用户管理页提供「以此用户身份」链接；未配置任何允许策略的默认 `CedarAuthorizer` 对确认页按 fail-closed 返回 403。
#[tokio::test]
async fn the_users_page_offers_acting_as_only_with_a_registered_policy() {
    let mut fixture = Fixture::boot().await;
    let offered = offered_on_users_page(&fixture.running, fixture.root, fixture.alice).await;
    assert!(offered, "a registered Authorizer enables the link");
    fixture.running.shutdown().await.unwrap();

    let mut running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .bundle(plugin())
        .boot()
        .await
        .unwrap();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let mut ids = Vec::new();
    for username in ["root", "alice"] {
        let account = NewAccount {
            username,
            display_name: username,
            password: PASSWORD,
        };
        ids.push(admin.create_user(account).await.unwrap());
    }
    assert!(offered_on_users_page(&running, ids[0], ids[1]).await);
    let default_authz = running.require_state::<Arc<dyn Authorizer>>().unwrap();
    let guard = running.app().default_guard().unwrap();
    let actor_uid = PrincipalUid::new(guard.as_str(), ids[0].to_string()).unwrap();
    let target_uid = kxed_core::auth::EntityUid::new(guard.as_str(), ids[1].to_string()).unwrap();
    let req = AuthzRequest::new(actor_uid, "Auth::Action::\"Impersonate\"")
        .with_resource(target_uid, std::collections::BTreeMap::new());
    let decision = default_authz.inspect(&req).await.unwrap();
    assert!(
        !decision.is_allowed(),
        "default empty Cedar policy must deny impersonation"
    );
    running.shutdown().await.unwrap();
}

/// Policy 先于读账户表：无权的人探测不存在的 id 与探测存在的 id 都是 403，按 404 枚举不出账户；有权的人才看到 404。
#[tokio::test]
async fn a_refused_user_probing_a_missing_account_gets_403_not_404() {
    let mut fixture = Fixture::boot().await;
    let missing = (fixture.alice + 1000).to_string();
    let mut mallory = fixture.signed_in("mallory").await;
    let probe = format!("/account/impersonate?user={missing}");
    let confirm = mallory.get(&probe).await;
    assert_eq!(confirm.status, StatusCode::FORBIDDEN, "{}", confirm.html);
    let profile = mallory.get("/account/profile").await;
    let fields = [("user", missing.as_str())];
    let submitted = mallory
        .post("/account/impersonate", &profile.csrf(), &fields)
        .await;
    assert_eq!(
        submitted.status,
        StatusCode::FORBIDDEN,
        "{}",
        submitted.html
    );

    let mut root = fixture.signed_in("root").await;
    let found = root.get(&probe).await;
    assert_eq!(found.status, StatusCode::NOT_FOUND, "{}", found.html);
    fixture.running.shutdown().await.unwrap();
}
