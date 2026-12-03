//! `AccountApiPlugin` 的 Plugin 合同：依赖、预检与启动同一结论、ready、回滚、两轮 drain 与 shutdown。

use super::{harness, plugin, unique};
use crate::auth::{AccountApiPlugin, AuthPlugin};
use crate::seaorm::SeaOrmPlugin;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::command::RouteInfo;
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginId, PluginManager, PluginResult,
    PluginRun, PluginStop, ProcessLocalProbe,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Seen = Arc<Mutex<Vec<&'static str>>>;

/// 排在 `AccountApiPlugin` 之后启动，按 `outcome` 成功、失败或挂起，并记下自己经过的 hook。
struct Later {
    seen: Seen,
    outcome: Outcome,
    entered: Arc<Notify>,
}

#[derive(Clone, Copy)]
enum Outcome {
    Succeed,
    Fail,
    Hang,
}

impl Plugin for Later {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.after::<AccountApiPlugin>();
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        self.seen.lock().unwrap().push("start");
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("later startup failed")),
            Outcome::Hang => {
                self.entered.notify_one();
                std::future::pending().await
            }
        }
    }

    async fn begin_drain(&mut self, _ctx: PluginStop) -> PluginResult {
        self.seen.lock().unwrap().push("begin_drain");
        Ok(())
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        self.seen.lock().unwrap().push("drain");
        Ok(())
    }
}

fn later(outcome: Outcome) -> (Seen, Later) {
    let seen = Seen::default();
    let plugin = Later {
        seen: seen.clone(),
        outcome,
        entered: Arc::new(Notify::new()),
    };
    (seen, plugin)
}

fn database() -> (std::path::PathBuf, String) {
    let file = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("account-lifecycle")));
    let name = file.display().to_string();
    (file, name)
}

#[tokio::test]
async fn the_plugin_is_ready_and_both_drain_rounds_reach_shutdown() {
    let (file, name) = database();
    let (seen, later) = later(Outcome::Succeed);
    let mut running = harness(&name)
        .plugin(plugin())
        .plugin(later)
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    assert!(running.status::<AccountApiPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), ["start", "begin_drain", "drain"]);
    let _ = std::fs::remove_file(file);
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let (file, name) = database();
    let (seen, later) = later(Outcome::Fail);
    let error = harness(&name)
        .plugin(plugin())
        .plugin(later)
        .boot()
        .await
        .err()
        .expect("the later plugin fails start");
    assert!(
        error.to_string().contains("later startup failed"),
        "{error}"
    );
    assert_eq!(*seen.lock().unwrap(), ["start", "begin_drain", "drain"]);
    let _ = std::fs::remove_file(file);
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let (file, name) = database();
    let (seen, later) = later(Outcome::Hang);
    let entered = later.entered.clone();
    let config = ConfigLoader::testing()
        .with_override("database.url", format!("sqlite://{name}?mode=rwc"))
        .unwrap()
        .with_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                7u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.register(AuthPlugin::new().with_accounts()).unwrap();
    manager.register(plugin()).unwrap();
    manager.register(later).unwrap();
    {
        // 账户 plugin 已启动、后一个 plugin 挂在 start 里时丢弃 boot，等同进程在启动中途被取消。
        let mut boot = Box::pin(manager.boot());
        tokio::select! {
            _ = &mut boot => panic!("the hanging plugin never finishes start"),
            () = entered.notified() => {}
        }
    }
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(!manager.readiness().is_ready());
    assert_eq!(*seen.lock().unwrap(), ["start", "begin_drain", "drain"]);
    let _ = std::fs::remove_file(file);
}

/// 没有 `with_accounts()` 时没有账户表可挂：启动是配置错误，指向缺的那一行。
#[tokio::test]
async fn start_without_the_account_table_is_a_configuration_error() {
    let error = PluginHarness::new()
        .plugin(AuthPlugin::new())
        .plugin(plugin())
        .boot()
        .await
        .err()
        .expect("the account routes need the account table");
    assert!(error.is_configuration(), "{error}");
    assert!(
        error
            .to_string()
            .contains("AuthPlugin::new().with_accounts()"),
        "{error}"
    );
}

/// 没有 `AuthPlugin` 时依赖图在启动前就拒绝。
#[tokio::test]
async fn start_without_auth_names_the_missing_capability() {
    let error = PluginHarness::new()
        .plugin(plugin())
        .boot()
        .await
        .err()
        .expect("the plugin requires AuthCapability");
    assert!(error.to_string().contains("AuthCapability"), "{error}");
}

fn checked(plugin: &AccountApiPlugin) -> String {
    let probe = ProcessLocalProbe::new(
        ConfigLoader::testing().load().unwrap(),
        vec![PluginId::of::<AuthPlugin>()],
    );
    plugin
        .check_config(&probe)
        .expect_err("the check must fail")
        .to_string()
}

/// `config check` 预检与 start 对同一份错误配置给出同一结论。
#[tokio::test]
async fn an_invalid_prefix_or_issuer_fails_the_preflight_and_start_alike() {
    for bad in [
        AccountApiPlugin::new("api/auth"),
        AccountApiPlugin::new("/api/auth/"),
        AccountApiPlugin::new("/api/../auth"),
        AccountApiPlugin::new("/api/auth").with_issuer("  "),
        AccountApiPlugin::new("/api/auth").with_issuer("bad\nissuer"),
    ] {
        let preflight = checked(&bad);
        let (file, name) = database();
        let started = harness(&name)
            .plugin(bad)
            .boot()
            .await
            .err()
            .expect("boot must fail");
        let _ = std::fs::remove_file(file);
        assert!(started.is_configuration(), "{started}");
        assert!(
            started.to_string().contains(&preflight),
            "{started}\n{preflight}"
        );
    }
}

#[test]
fn routes_list_every_mounted_path_and_registration_adds_one() {
    let config = ConfigLoader::testing().load().unwrap();
    let listed = |plugin: AccountApiPlugin| -> Vec<String> {
        plugin
            .routes(&config)
            .unwrap()
            .iter()
            .map(|route: &RouteInfo| route.path.clone())
            .collect()
    };
    let closed = listed(AccountApiPlugin::new("/api/auth"));
    assert_eq!(closed.len(), 6);
    assert!(closed.contains(&"/api/auth/totp/confirm".to_owned()));
    assert!(!closed.contains(&"/api/auth/register".to_owned()));
    let open = listed(plugin());
    assert_eq!(open.len(), 7);
    assert!(open.contains(&"/api/auth/register".to_owned()));
    assert!(listed(AccountApiPlugin::new("/")).contains(&"/login".to_owned()));
}
