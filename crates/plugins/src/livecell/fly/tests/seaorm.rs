//! `FlyAccountPlugin::seaorm` 的一站式合同：缺 `SeaOrmPlugin` 或 `fly.accounts.totp_key` 时预检与启动给出同一结论；start 用 `SeaOrmPlugin` 的连接自建账户 service 再交给 `with_panels`，回调失败时启动回滚；成员角色缺省就是账户 guard 的 `Grants`。

use super::support::Browser;
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlyDatabaseAccountPlugin};
use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use crate::seaorm::{MigrationLock, SeaOrmPlugin};
use axum::http::StatusCode;
use kxed_core::plugin::{Plugin, PluginError, PluginId, PluginResult, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_livecell::fly::account::{AccountError, NewAccount};
use kxed_livecell::fly::seaorm::{AccountTables, SeaOrmAccountService};
use kxed_livecell::Viewer;
use std::sync::{Arc, Mutex};

pub(super) const TOTP_KEY: &str =
    "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
pub(super) const PASSWORD: &str = "seaorm-entry-password";

/// 应用自己构造账户 service 的用例用它加密 TOTP 密钥。
pub(super) fn vault() -> crate::livecell::TotpVault {
    crate::livecell::TotpVault::new(kxed_core::crypto::AppKey::from_bytes(&[7; 64]).unwrap())
}

pub(super) fn tables() -> AccountTables {
    AccountTables::with_prefix("test_fly").unwrap()
}

pub(super) struct Migrator;

impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = crate::seaorm::audit::history_migrations();
        migrations.extend(SeaOrmAccountService::migrations(tables()));
        migrations
    }
}

pub(super) fn plugin() -> FlyDatabaseAccountPlugin {
    FlyAccountPlugin::seaorm("/account", "/t/{tenant}/admin", tables()).unwrap()
}

pub(super) fn database() -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.tests")))
}

fn preflight(overrides: &[(&str, &str)], registered: Vec<PluginId>) -> Result<(), String> {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    let probe = ProcessLocalProbe::new(
        loader.load().map_err(|error| error.to_string())?,
        registered,
    );
    plugin()
        .check_config(&probe)
        .map_err(|error| error.to_string())
}

async fn boot_error(harness: PluginHarness) -> String {
    harness
        .boot()
        .await
        .err()
        .expect("boot must fail")
        .to_string()
}

/// 装配代码直接 `?`：base 或 home 不合规则时是配置错误，文案与 `FlyAccounts::new` 相同。
#[test]
fn an_invalid_base_or_home_is_a_configuration_error_for_assembly_code() {
    fn assemble(base: &str, home: &str) -> PluginResult<FlyDatabaseAccountPlugin> {
        Ok(FlyAccountPlugin::seaorm(base, home, tables())?.with_panels(|_| Ok(())))
    }
    for (base, home, says) in [
        ("/", "/admin", "local absolute paths"),
        ("/account", "/account/work", "account base"),
        ("/账户", "/admin", "must be ASCII"),
    ] {
        let error = assemble(base, home).err().expect("rejected paths");
        assert!(matches!(error, PluginError::Config(_)), "{error}");
        assert!(error.to_string().contains(says), "{error}");
    }
    assert!(assemble("/account", "/t/{tenant}/admin").is_ok());
}

#[tokio::test]
async fn a_missing_seaorm_plugin_or_totp_key_fails_the_check_and_start_alike() {
    let key = [("fly.accounts.totp_key", TOTP_KEY)];
    let checked = preflight(&key, Vec::new()).expect_err("no SeaOrmPlugin");
    let started = boot_error(
        PluginHarness::new()
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(plugin()),
    )
    .await;
    for message in [&checked, &started] {
        assert!(message.contains("require SeaOrmPlugin"), "{message}");
    }

    let seaorm = || vec![PluginId::of::<SeaOrmPlugin>()];
    let checked = preflight(&[], seaorm()).expect_err("no totp_key");
    let started = boot_error(database().plugin(plugin())).await;
    for message in [&checked, &started] {
        assert!(message.contains("fly.accounts.totp_key"), "{message}");
    }

    let malformed = [("fly.accounts.totp_key", "not-a-hex-secret")];
    let checked = preflight(&malformed, seaorm()).expect_err("malformed totp_key");
    assert!(checked.contains("64 hexadecimal"), "{checked}");
    assert!(!checked.contains("not-a-hex-secret"), "{checked}");
    preflight(&key, seaorm()).expect("SeaOrmPlugin and a valid key pass");
    let app_key =
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
            .to_owned();
    preflight(&[("app.key", app_key.as_str())], seaorm())
        .expect("without totp_key the TOTP key is derived from app.key");
    let orphan = [("fly.accounts.previous_totp_keys", TOTP_KEY)];
    assert!(preflight(&orphan, seaorm()).is_err());
}

/// `with_panels` 拿到的账户句柄已经接上自建的 service：开户、加成员与按租户读角色都可用，Auth 的授权来源判的就是成员角色。
#[tokio::test]
async fn start_builds_the_service_and_member_roles_become_grants() {
    let handed: Arc<Mutex<Option<Arc<FlyAccounts>>>> = Arc::default();
    let slot = handed.clone();
    let plugin = plugin().with_panels(move |ready| {
        *slot.lock().unwrap() = Some(ready.accounts());
        let _ = ready.connection();
        Ok(())
    });
    let mut running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let accounts = handed.lock().unwrap().clone().expect("panels ran in start");
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let account = NewAccount {
        username: "alice",
        display_name: "Alice",
        password: "seaorm-entry-password",
    };
    let alice = admin.create_user(account).await.unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "admin")
        .await
        .unwrap();

    let viewer = Viewer::authenticated(alice.to_string())
        .with_guard("user")
        .with_tenant("acme");
    assert_eq!(
        accounts.member_role_of(&viewer).await.unwrap().as_deref(),
        Some("admin")
    );
    // 另一套用户体系里同一个数字是另一个人：成员角色与参考实现的按 viewer 读写都不认它。
    let stranger = viewer.clone().with_guard("shop");
    assert_eq!(accounts.member_role_of(&stranger).await.unwrap(), None);
    let service = accounts.service().unwrap();
    assert_eq!(service.profile(&viewer).await.unwrap().identifier, "alice");
    assert_eq!(
        service.profile(&stranger).await.unwrap_err(),
        AccountError::Denied
    );
    running.shutdown().await.unwrap();
}

/// 真实 SeaORM service 上，登录中的账户被停用或删除后，下一次账户表单提交是 401 `SignedOut`，链接到登录页。
#[tokio::test]
async fn a_disabled_or_deleted_account_ends_the_sign_in_on_the_next_form() {
    for delete in [false, true] {
        let mut running = database()
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(plugin())
            .boot_http(axum::Router::new(), None)
            .await
            .unwrap();
        let accounts = running.require_state::<FlyAccounts>().unwrap();
        let admin = accounts.admin().unwrap();
        let account = NewAccount {
            username: "frank",
            display_name: "Frank",
            password: PASSWORD,
        };
        let id = admin.create_user(account).await.unwrap();
        let mut browser = Browser {
            router: running.http().unwrap(),
            cookie: None,
        };
        let page = browser.get("/account/login").await;
        let credentials = [("username", "frank"), ("password", PASSWORD)];
        let signed_in = browser
            .post("/account/login", &page.csrf(), &credentials)
            .await;
        assert_eq!(signed_in.location.as_deref(), Some("/account/profile"));
        let profile = browser.get("/account/profile").await;
        assert_eq!(profile.status, StatusCode::OK, "{}", profile.html);
        if delete {
            admin.delete_user(id).await.unwrap();
        } else {
            admin.set_disabled(id, true).await.unwrap();
        }
        let fields = [("display_name", "Frank")];
        let ended = browser
            .post("/account/profile", &profile.csrf(), &fields)
            .await;
        assert_eq!(ended.status, StatusCode::UNAUTHORIZED, "{delete}");
        assert!(
            ended.html.contains("Your sign-in has ended"),
            "{}",
            ended.html
        );
        assert!(
            ended.html.contains("href=\"/account/login\""),
            "{}",
            ended.html
        );
        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn a_failing_panels_callback_fails_start_and_rolls_the_accounts_back() {
    let handed: Arc<Mutex<Option<Arc<FlyAccounts>>>> = Arc::default();
    let slot = handed.clone();
    let plugin = plugin().with_panels(move |ready| {
        *slot.lock().unwrap() = Some(ready.accounts());
        Err("the order store could not be built".into())
    });
    let message = boot_error(
        database()
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(plugin),
    )
    .await;
    assert!(message.contains("Fly panels: the order store"), "{message}");
    let accounts = handed.lock().unwrap().clone().expect("panels ran in start");
    assert!(
        accounts.installed().is_err(),
        "rollback uninstalls the account routes"
    );
}

#[tokio::test]
async fn auto_migrate_publishes_fly_account_and_audit_migrations_without_explicit_migrator() {
    use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("fly.auto_migrate")))
        .plugin(plugin().with_audit_log())
        .boot()
        .await
        .expect("FlyDatabaseAccountPlugin must auto-publish account and audit migrations");

    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let user = admin
        .create_user(NewAccount {
            username: "auto-migrated",
            display_name: "Auto",
            password: PASSWORD,
        })
        .await
        .unwrap();
    admin
        .add_member_in_tenant(user, "acme", "admin")
        .await
        .unwrap();

    let db = running.require_state::<DatabaseConnection>().unwrap();
    db.execute_unprepared("SELECT COUNT(*) FROM kxed_audit_log")
        .await
        .expect("with_audit_log must auto-publish kxed_audit_log migration");

    running.shutdown().await.unwrap();
}

struct AllowEverything;

impl kxed_core::auth::Authorizer for AllowEverything {
    fn inspect<'a>(
        &'a self,
        _request: &'a kxed_core::auth::AuthzRequest,
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<kxed_core::auth::AuthzDecision, kxed_core::auth::AuthzError>,
    > {
        Box::pin(async { Ok(kxed_core::auth::AuthzDecision::allow(Vec::new(), 0)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a kxed_core::auth::FilterRequest,
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<kxed_core::auth::FilterPlan, kxed_core::auth::AuthzError>,
    > {
        Box::pin(async { Ok(kxed_core::auth::FilterPlan::AllowAll) })
    }
}

/// Fly 提交被拒时框架总会往 `kxed_audit_log` 写一行 `denied`。应用接了自己的 `Authorizer`、又没开 `with_audit_log` 与 `with_export_audit` 时，也要有这张表。
#[tokio::test]
async fn denied_submit_rows_have_their_table_without_any_audit_opt_in() {
    use crate::seaorm::audit::history::{AuditLogStore, LogLine};
    use kxed_core::audit::Actor;

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("fly.denied_table")))
        .plugin(plugin().with_authorizer(Arc::new(AllowEverything)))
        .boot()
        .await
        .expect("boot without any audit opt-in");

    let store = running
        .require_state::<Arc<dyn AuditLogStore>>()
        .expect("the Fly database plugin installs the default audit store");
    let actor = Actor::new("web", "1").unwrap();
    store
        .write(LogLine {
            kind: "denied",
            subject: "orders",
            subject_id: "1",
            tenant_id: "acme",
            action: "export",
            changes: serde_json::json!({}),
            actor: &actor,
        })
        .await
        .expect("the denied row must find kxed_audit_log");

    running.shutdown().await.unwrap();
}
