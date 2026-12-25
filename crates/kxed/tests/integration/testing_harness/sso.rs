//! `acting_as_sso` 封出的 Cookie 走 stateless spoke 的真实验签与岗位同步：同一路由按岗位分别得到 200 与 403，不用起 Hub。

use kxed::auth::{ActionMeta, ActionSchema, ActionSet, EntityTypeSchema, SchemaFragment};
use kxed::config::SecretString;
use kxed::plugins::livecell::{
    FlyAccountPlugin, FlySsoConfig, RequestViewer, StatelessSsoClaims, Tenancy,
    fly_access_schema_fragment,
};
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::testing::{TestApp, config};
use std::time::{SystemTime, UNIX_EPOCH};

const KEY: &str =
    "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw==";

const MANAGE: ActionMeta = ActionMeta {
    id: "Biz::Manage",
    namespace: "Biz",
    name: "Manage",
    resource_type: None,
    read: false,
    write: true,
    sensitive: false,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Manage;

impl ActionSet for Manage {
    const NAMESPACE: &'static str = "Biz";

    fn action_meta(self) -> ActionMeta {
        MANAGE
    }

    fn all_actions() -> &'static [ActionMeta] {
        &[MANAGE]
    }
}

const POLICY: &str = r#"
@id("biz.admin.manage")
permit(principal in Role::"admin", action == Biz::Action::"Manage", resource);
"#;

async fn manage(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.auth().authorize_action(Manage).await?;
    Ok("managed")
}

async fn roles(viewer: RequestViewer) -> String {
    match viewer.roles() {
        Some(roles) => roles.join(","),
        None => "none".to_owned(),
    }
}

async fn started() -> TestApp {
    let sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_key(SecretString::from(KEY))
        .with_login_url("https://hub.example.com/account/login");
    let schema = SchemaFragment::new(None)
        .with_entity(EntityTypeSchema::new("user").with_member_of(["Role"]))
        .with_action(ActionSchema::from_meta(MANAGE));
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso)
        .with_schema_fragment(schema)
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(POLICY);
    let loader = config()
        .with_override("app.slug", json!("spoke_testing"))
        .unwrap()
        .with_override("app.key", json!(KEY))
        .unwrap()
        .with_override("session.cookie.secure", json!(false))
        .unwrap();
    let app = App::new().config(loader).plugin(fly).routes(|router| {
        router.get("/api/manage", manage);
        router.get("/api/roles", roles);
    });
    TestApp::start(app).await.unwrap()
}

fn claims(roles: &[&str]) -> StatelessSsoClaims {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    StatelessSsoClaims::new("500", now, now + 3600)
        .with_tenant("default")
        .with_roles(roles.iter().copied())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acting_as_sso_reaches_the_route_with_the_roles_in_the_claims() {
    let app = started().await;
    let admin = app
        .acting_as_sso(&claims(&["admin"]))
        .get("/api/manage")
        .await;
    let viewer = app
        .acting_as_sso(&claims(&["viewer"]))
        .get("/api/manage")
        .await;
    let anonymous = app.client().get("/api/manage").await;
    assert_eq!(admin.status(), 200, "{}", admin.text());
    assert_eq!(viewer.status(), 403, "{}", viewer.text());
    assert_ne!(anonymous.status(), 200);
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_viewer_carries_the_roles_of_the_sso_cookie() {
    let app = started().await;
    let staff = app
        .acting_as_sso(&claims(&["admin", "auditor"]))
        .get("/api/roles")
        .await;
    let no_roles = app.acting_as_sso(&claims(&[])).get("/api/roles").await;
    assert_eq!(staff.text(), "admin,auditor");
    assert_eq!(no_roles.text(), "");
    app.shutdown().await.unwrap();
}
