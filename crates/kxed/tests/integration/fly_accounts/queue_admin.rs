//! `with_panels` 回调经 `FlyPanels::queue_admin()` 拿到 facade 发布的 `Arc<dyn QueueAdmin>`，在回调里注册的队列页与死信页经统一 `Authorizer` 对运维渲染出来。

use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::fly::ops::{DeadLettersResource, QueuesResource};
use kxed::plugins::livecell::fly::seaorm::{AccountTables, SeaOrmAccountService};
use kxed::plugins::livecell::fly::{Panel, PanelAccess};
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin, Viewer};
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;
use kxed::plugins::seaorm::{async_trait, MigrationLock, SeaOrmPlugin};
use kxed::App;
use kxed_core::AppCtxAccess;
use serde_json::json;
use std::sync::{Arc, Mutex};

fn account_tables() -> AccountTables {
    AccountTables::with_prefix("test_ops").unwrap()
}

struct Accounts;

#[async_trait]
impl MigratorTrait for Accounts {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        SeaOrmAccountService::migrations(account_tables())
    }
}

/// 页面开放与否由两页自己的运维判定决定，Panel 这一层全部放行。
struct Open;

impl PanelAccess for Open {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_queue_admin_reaches_the_panels_callback_and_its_pages_render() {
    let policy_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        policy_dir.path().join("ops.cedar"),
        r#"@id("allow-ops-tenant")
permit(principal, action, resource)
when { context has tenant && context.tenant == "ops" };
"#,
    )
    .unwrap();

    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let registered = runtime.clone();
    let reached = Arc::new(Mutex::new(false));
    let seen = reached.clone();
    let plugin = FlyAccountPlugin::seaorm("/account", "/ops", account_tables())
        .unwrap()
        .with_panels(move |ready| {
            let admin = ready
                .queue_admin()
                .ok_or("the facade publishes the queue admin")?;
            *seen.lock().unwrap() = true;
            Panel::new("ops", "/ops", Arc::new(Open))
                .resource(QueuesResource::new(admin.clone()))
                .resource(DeadLettersResource::new())
                .register(&registered)?;
            Ok(())
        });
    let config =
        crate::transport_limits::transport_config(&[("session.cookie.secure", json!(false))])
            .with_override("database.url", json!("sqlite::memory:"))
            .and_then(|loader| {
                loader.with_override(
                    "auth.policies_dir",
                    json!(policy_dir.path().to_str().unwrap()),
                )
            })
            .and_then(|loader| {
                loader.with_override(
                    "app.key",
                    "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw==",
                )
            })
            .unwrap();
    let running = App::new()
        .config(config)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<Accounts>(MigrationLock::new("fly_queue_admin.migrations")),
        )
        .plugin(plugin)
        .plugin(livecell)
        .start()
        .await
        .unwrap();
    assert!(
        *reached.lock().unwrap(),
        "the callback ran with a queue admin"
    );

    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice",
            password: "test-password",
        })
        .await
        .unwrap();
    let user = admin.find_user_id("alice").await.unwrap().unwrap();

    let mut unscoped = super::Browser::new(running.http);
    unscoped.login().await;
    for path in ["/ops/queues", "/ops/dead-letters"] {
        let (status, page) = unscoped.request("GET", path, "").await;
        assert_eq!(status, 403, "{path}");
        assert!(page.contains("Access denied"), "{path}");
    }

    assert!(admin
        .provision_tenant("ops", "Operations", user, "operator")
        .await
        .unwrap());

    let mut browser = super::Browser::new(running.http);
    browser.login().await;
    // 这里只验接线：queue admin 到达回调、两页挂载并渲染标题；运维范围的判定在 `fly` 的 ops 单测里覆盖。
    let (status, queues) = browser.request("GET", "/ops/queues", "").await;
    assert_eq!(status, 200);
    assert!(queues.contains("Queues"), "{queues}");
    assert!(!queues.contains("data-state=\"error\""), "{queues}");
    let (status, dead) = browser.request("GET", "/ops/dead-letters", "").await;
    assert_eq!(status, 200);
    assert!(dead.contains("Dead letters"), "{dead}");
    assert!(!dead.contains("data-state=\"error\""), "{dead}");

    running.shutdown().await.unwrap();
}
