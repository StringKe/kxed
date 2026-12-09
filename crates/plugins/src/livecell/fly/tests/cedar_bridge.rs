//! `FlyDatabaseAccountPlugin` Cedar 授权透传与成员角色 -> `EntityStore` 实时同步端到端回归测试。

use super::seaorm::{Migrator, PASSWORD, TOTP_KEY};
use super::support::Browser;
use crate::livecell::{FlyAccountPlugin, FlyAccounts, Tenancy};
use crate::seaorm::{MigrationLock, SeaOrmPlugin};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::auth::{
    ActionMeta, ActionSchema, ActionSet, Authorizer, AuthzRequest, EntityTypeSchema, PrincipalUid,
    SchemaFragment,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_livecell::fly::account::NewAccount;
use tempfile::NamedTempFile;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnalyticsAction {
    View,
    Manage,
}

const ANALYTICS_ACTIONS: &[ActionMeta] = &[
    ActionMeta {
        id: "Analytics::View",
        namespace: "Analytics",
        name: "View",
        resource_type: None,
        read: true,
        write: false,
        sensitive: false,
    },
    ActionMeta {
        id: "Analytics::Manage",
        namespace: "Analytics",
        name: "Manage",
        resource_type: None,
        read: false,
        write: true,
        sensitive: false,
    },
];

impl ActionSet for AnalyticsAction {
    const NAMESPACE: &'static str = "Analytics";

    fn action_meta(self) -> ActionMeta {
        match self {
            Self::View => ANALYTICS_ACTIONS[0],
            Self::Manage => ANALYTICS_ACTIONS[1],
        }
    }

    fn all_actions() -> &'static [ActionMeta] {
        ANALYTICS_ACTIONS
    }
}

fn analytics_schema() -> SchemaFragment {
    let mut fragment = SchemaFragment::new(None)
        .with_entity(EntityTypeSchema::new("user").with_member_of(["Role"]));
    for meta in ANALYTICS_ACTIONS {
        fragment = fragment.with_action(ActionSchema::from_meta(*meta));
    }
    fragment
}

const ANALYTICS_POLICY: &str = r#"
@id("analytics.admin.manage")
permit(
    principal in Role::"admin",
    action == Analytics::Action::"Manage",
    resource
);

@id("analytics.admin.view")
permit(
    principal in Role::"admin",
    action == Analytics::Action::"View",
    resource
);

@id("analytics.viewer.view")
permit(
    principal in Role::"viewer",
    action == Analytics::Action::"View",
    resource
);
"#;

async fn manage_endpoint(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.auth().authorize_action(AnalyticsAction::Manage).await?;
    Ok("managed")
}

async fn view_endpoint(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.auth().authorize_action(AnalyticsAction::View).await?;
    Ok("viewed")
}

async fn login_as(browser: &mut Browser, username: &str, password: &str) {
    let page = browser.get("/account/login").await;
    let reply = browser
        .post(
            "/account/login",
            &page.csrf(),
            &[("username", username), ("password", password)],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
}

fn test_router() -> Router {
    Router::new()
        .route("/api/manage", get(manage_endpoint))
        .route("/api/view", get(view_endpoint))
}

#[tokio::test]
async fn fly_database_account_plugin_cedar_login_and_member_role_sync_e2e() {
    let fly = FlyAccountPlugin::seaorm("/account", "/admin")
        .unwrap()
        .with_schema_fragment(analytics_schema())
        .with_policies(ANALYTICS_POLICY)
        // 验证后续会触发 assemble() 的 builder 不会丢弃已配置的 Schema / Policy。
        .with_tenancy(Tenancy::Single)
        .with_auth(|auth| auth);

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.cedar.e2e")))
        .plugin(fly)
        .boot_http(test_router(), None)
        .await
        .unwrap();

    let accounts = running.state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let alice = admin
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice",
            password: PASSWORD,
        })
        .await
        .unwrap();
    admin.add_member(alice, "admin").await.unwrap();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    login_as(&mut browser, "alice", PASSWORD).await;

    // 1. admin 角色登录后执行 Manage 与 View 均 Allow (200)。
    let reply = browser.get("/api/manage").await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "admin should be allowed Manage: {}",
        reply.html
    );
    let reply = browser.get("/api/view").await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "admin should be allowed View: {}",
        reply.html
    );

    // 2. update_member 降级为 viewer：Manage 返回 403 Deny，View 仍为 200 Allow。
    admin.update_member(alice, "viewer").await.unwrap();
    let reply = browser.get("/api/manage").await;
    assert_eq!(
        reply.status,
        StatusCode::FORBIDDEN,
        "viewer must be denied Manage"
    );
    let reply = browser.get("/api/view").await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "viewer should still be allowed View"
    );

    // 3. remove_member 移出成员后：
    //    - HTTP 会话在租户校验阶段即被拒绝（401）或授权拒绝（403）；
    //    - 直接向 Cedar Authorizer 查询该主体对 View 的判定也明确返回 Deny（证明 EntityStore 中的 Role 边已实时撤销）。
    admin.remove_member(alice).await.unwrap();
    let reply = browser.get("/api/view").await;
    assert!(
        matches!(reply.status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
        "removed member must be rejected, got {} ({})",
        reply.status,
        reply.html
    );
    let authorizer = running
        .state::<std::sync::Arc<dyn Authorizer>>()
        .expect("Cedar Authorizer registered");
    let decision = authorizer
        .inspect(&AuthzRequest::for_action(
            PrincipalUid::new("user", alice.to_string()).unwrap(),
            AnalyticsAction::View,
        ))
        .await
        .unwrap();
    assert!(
        !decision.allowed,
        "EntityStore must revoke Role::\"viewer\" after remove_member"
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn fly_database_account_plugin_syncs_existing_members_on_startup() {
    let db = NamedTempFile::new().unwrap();
    let db_url = format!("sqlite://{}?mode=rwc", db.path().display());

    // 第一次启动：落库创建用户并赋予 admin 角色。
    {
        let fly = FlyAccountPlugin::seaorm("/account", "/admin")
            .unwrap()
            .with_tenancy(Tenancy::Single);
        let mut running = PluginHarness::new()
            .config_override("database.url", db_url.as_str())
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(
                SeaOrmPlugin::new()
                    .migrate::<Migrator>(MigrationLock::new("fly.cedar.restart.1")),
            )
            .plugin(fly)
            .boot_http(Router::new(), None)
            .await
            .unwrap();
        let accounts = running.state::<FlyAccounts>().unwrap();
        let admin = accounts.admin().unwrap();
        let bob = admin
            .create_user(NewAccount {
                username: "bob",
                display_name: "Bob",
                password: PASSWORD,
            })
            .await
            .unwrap();
        admin.add_member(bob, "admin").await.unwrap();
        running.shutdown().await.unwrap();
    }

    // 第二次冷启动（全新的默认 MemoryEntityStore）：不调用 add_member，直接登录即应 Allow。
    let fly = FlyAccountPlugin::seaorm("/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_schema_fragment(analytics_schema())
        .with_policies(ANALYTICS_POLICY);
    let mut running = PluginHarness::new()
        .config_override("database.url", db_url.as_str())
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(
            SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.cedar.restart.2")),
        )
        .plugin(fly)
        .boot_http(test_router(), None)
        .await
        .unwrap();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    login_as(&mut browser, "bob", PASSWORD).await;

    let reply = browser.get("/api/manage").await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "pre-existing member should be synced into EntityStore on startup: {}",
        reply.html
    );

    running.shutdown().await.unwrap();
}

#[cfg(feature = "auth-sync")]
#[tokio::test]
async fn fly_database_account_plugin_starts_after_mesh_plugin_when_auth_sync_enabled() {
    use crate::auth::sync::AuthSyncSpoke;
    use crate::mesh::config::MeshConfig;
    use crate::mesh::plugin::MeshPlugin;
    use kxed_core::SecretString;

    let mesh_cfg = MeshConfig {
        enabled: true,
        psk: Some(SecretString::from(
            "0123456789abcdef0123456789abcdef".to_owned(),
        )),
        ..MeshConfig::default()
    };
    let fly = FlyAccountPlugin::seaorm("/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_schema_fragment(analytics_schema())
        .with_policies(ANALYTICS_POLICY);

    // 故意把 FlyDatabaseAccountPlugin 注册在 MeshPlugin 之前，验证 declare 中的 after::<MeshPlugin>() 生效。
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .config_override("database.min_connections", 1)
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .config_override("auth.sync.mode", "spoke")
        .config_override("auth.sync.hub_peer", "gw_hub")
        .plugin(
            SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.cedar.mesh_order")),
        )
        .plugin(fly)
        .plugin(MeshPlugin::new().with_config(mesh_cfg))
        .boot()
        .await
        .unwrap();

    let spoke = running.require_state::<AuthSyncSpoke>().unwrap();
    assert!(
        spoke.has_mesh(),
        "FlyDatabaseAccountPlugin must start after MeshPlugin so AuthSyncSpoke attaches Mesh"
    );

    running.shutdown().await.unwrap();
}
