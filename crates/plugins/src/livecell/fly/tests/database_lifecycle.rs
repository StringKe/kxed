//! `FlyDatabaseAccountPlugin` 停机时依赖方在两轮 drain 中仍取得到内嵌 Session 与 Auth 的 state，Auth 的 drain 在依赖方 shutdown 之前关闭口令校验；启动被取消时同样关闭。

use super::service::Directory;
use crate::auth::{AuthGuards, PasswordVerifier, PasswordVerifyError};
use crate::livecell::{FlyAccountCapability, FlyAccountPlugin, FlyAccounts};
use crate::seaorm::SeaOrmPlugin;
use crate::session::SessionReader;
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginId, PluginManager, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessLocalSurface, ProcessTopology, SecretString, WsRoutes};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Seen = Arc<Mutex<Vec<String>>>;

fn accounts() -> Arc<FlyAccounts> {
    Arc::new(FlyAccounts::new("/account", "/admin", Arc::new(Directory::default())).unwrap())
}

/// 依赖组合 plugin 的业务 plugin：每轮记下 Session 与 Auth 的 state 是否仍可用；`started` 存在时 start 挂起。
struct Dependent {
    seen: Seen,
    started: Option<Arc<Notify>>,
}

fn available(round: &str, guards: bool, sessions: bool) -> String {
    format!("{round}:guards={guards},sessions={sessions}")
}

/// 停机按依赖反序：本 plugin 的 shutdown 先于组合 plugin，此时只有 Auth 的 drain 关过口令校验。
async fn verifier_closed(verifier: &PasswordVerifier) -> bool {
    let result = verifier
        .verify_and_upgrade(SecretString::from("password"), None)
        .await;
    result == Err(PasswordVerifyError::Unavailable)
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<FlyAccountCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let round = available(
            "start",
            ctx.require_state::<AuthGuards>().is_ok(),
            ctx.require_state::<SessionReader>().is_ok(),
        );
        self.seen.lock().unwrap().push(round);
        match &self.started {
            Some(started) => {
                started.notify_one();
                std::future::pending().await
            }
            None => Ok(()),
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record("begin_drain", &ctx);
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record("drain", &ctx);
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        let closed = verifier_closed(&*ctx.require_state::<PasswordVerifier>()?).await;
        self.seen
            .lock()
            .unwrap()
            .push(format!("shutdown:password_closed={closed}"));
        Ok(())
    }
}

impl Dependent {
    fn record(&self, round: &str, ctx: &PluginStop) {
        let round = available(
            round,
            ctx.require_state::<AuthGuards>().is_ok(),
            ctx.require_state::<SessionReader>().is_ok(),
        );
        self.seen.lock().unwrap().push(round);
    }
}

#[tokio::test]
async fn drain_rounds_keep_embedded_state_and_auth_drain_closes_passwords() {
    let seen = Seen::default();
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .bundle(FlyAccountPlugin::database(accounts()))
        .plugin(Dependent {
            seen: seen.clone(),
            started: None,
        })
        .boot()
        .await
        .unwrap();
    assert!(running.readiness().is_ready());
    assert!(running.status::<FlyAccountPlugin>().unwrap().ready);
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(
        *seen.lock().unwrap(),
        [
            available("start", true, true),
            available("begin_drain", true, true),
            available("drain", true, true),
            "shutdown:password_closed=true".to_owned(),
        ]
    );
}

/// 进程内数据面是内嵌 Session、Auth 与账户路由各自登记的合并：内存 SQLite 上 session 与认证记录都只在本进程，没注册 SecurityPlugin 时 JSON 两步登录的失败计数也在本进程。
#[test]
fn process_local_surfaces_merge_the_embedded_session_and_auth() {
    let config = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(config, vec![PluginId::of::<SeaOrmPlugin>()]);
    let (session, auth, fly) = FlyAccountPlugin::database(accounts()).into_plugins();
    let mut surfaces = Vec::new();
    for used in session
        .process_local_surfaces(&probe)
        .unwrap()
        .into_iter()
        .chain(auth.process_local_surfaces(&probe).unwrap())
        .chain(fly.process_local_surfaces(&probe).unwrap())
    {
        surfaces.push(used.surface);
    }
    assert_eq!(
        surfaces,
        [
            ProcessLocalSurface::Session,
            ProcessLocalSurface::Auth,
            ProcessLocalSurface::RateLimit
        ]
    );
}

#[tokio::test]
async fn a_cancelled_boot_closes_the_embedded_auth_password_check() {
    let seen = Seen::default();
    let started = Arc::new(Notify::new());
    let config = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager
        .provide_framework_state(WsRoutes::default())
        .unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager
        .register_bundle(FlyAccountPlugin::database(accounts()))
        .unwrap();
    manager
        .register(Dependent {
            seen: seen.clone(),
            started: Some(started.clone()),
        })
        .unwrap();
    tokio::select! {
        _ = manager.boot() => panic!("the dependent never finishes start"),
        _ = started.notified() => {}
    }
    let state = manager.app_state();
    let verifier = state.require::<PasswordVerifier>().unwrap();
    assert!(state.require::<SessionReader>().is_ok());

    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(verifier_closed(&verifier).await);
    assert_eq!(seen.lock().unwrap()[0], available("start", true, true));
}
