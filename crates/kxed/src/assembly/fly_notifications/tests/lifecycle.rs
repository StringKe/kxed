//! 发布 `PanelNotificationSource` 的私有 plugin 的生命周期：不依赖任何 plugin、就绪、两轮停机都可用、后续 plugin 失败、自身 start 失败或启动被取消时回滚。plugin 是 crate 私有类型，只能在 lib 里注册。

use super::super::FlyNotificationsPlugin;
use crate::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_livecell::fly::sdui::{ComponentFuture, Viewer};
use kxed_livecell::fly::{PanelNotificationPage, PanelNotificationSource, ResourceError};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Seen = Arc<Mutex<Vec<String>>>;
type Answer<'a, T> = ComponentFuture<'a, Result<T, ResourceError>>;

#[derive(Clone, Copy)]
enum Outcome {
    Succeed,
    Fail,
    Hang,
}

/// 依赖方在每个阶段取一次发布的 source，分别以登录用户与匿名 viewer 读未读数，再按 `outcome` 成功、失败或挂起。
struct Dependent {
    seen: Seen,
    outcome: Outcome,
    entered: Arc<Notify>,
}

impl Dependent {
    fn new(seen: &Seen, outcome: Outcome) -> Self {
        Self {
            seen: seen.clone(),
            outcome,
            entered: Arc::new(Notify::new()),
        }
    }

    async fn record(&self, round: &str, state: &crate::plugin::AppState) -> PluginResult {
        let source = state
            .get::<Arc<dyn PanelNotificationSource>>()
            .ok_or_else(|| PluginError::message("the notification source is not published"))?;
        let alice = Viewer::authenticated("alice").with_guard("user");
        let kind = |answer: Result<u64, ResourceError>| match answer {
            Ok(count) => count.to_string(),
            Err(error) => format!("{:?}", error.kind()),
        };
        let signed_in = kind(source.unread_count(&alice).await);
        let anonymous = kind(source.unread_count(&Viewer::anonymous()).await);
        self.seen
            .lock()
            .unwrap()
            .push(format!("{round}:{signed_in}:{anonymous}"));
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<FlyNotificationsPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.record("start", &ctx.app_state()).await?;
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("dependent startup failed")),
            Outcome::Hang => {
                self.entered.notify_one();
                std::future::pending().await
            }
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record("begin_drain", &ctx.app_state()).await
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record("drain", &ctx.app_state()).await
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

/// 没注册 `NotifyPlugin` 时登录用户读到 `Failed`（store 每次调用现取），匿名 viewer 在取 store 之前就是 `Denied`。
const ROUNDS: [&str; 3] = [
    "start:Failed:Denied",
    "begin_drain:Failed:Denied",
    "drain:Failed:Denied",
];

#[tokio::test]
async fn the_source_needs_no_other_plugin_and_stays_published_through_both_drain_rounds() {
    let seen = seen();
    let mut running = PluginHarness::new()
        .plugin(FlyNotificationsPlugin)
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .unwrap();
    assert!(running.status::<FlyNotificationsPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), ROUNDS);
    assert!(
        running
            .state::<Arc<dyn PanelNotificationSource>>()
            .is_none()
    );
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let seen = seen();
    let error = PluginHarness::new()
        .plugin(FlyNotificationsPlugin)
        .plugin(Dependent::new(&seen, Outcome::Fail))
        .boot()
        .await
        .err()
        .expect("the dependent fails start");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(*seen.lock().unwrap(), ROUNDS);
}

/// 同一个 state 已被别人发布时，这个 plugin 自己的 start 失败，启动随之回滚。
#[tokio::test]
async fn its_own_start_failure_fails_the_boot() {
    struct Elsewhere;

    impl PanelNotificationSource for Elsewhere {
        fn unread_count<'a>(&'a self, _: &'a Viewer) -> Answer<'a, u64> {
            Box::pin(async { Ok(0) })
        }

        fn page<'a>(
            &'a self,
            _: &'a Viewer,
            _: Option<&'a str>,
            _: usize,
        ) -> Answer<'a, PanelNotificationPage> {
            Box::pin(async { Ok(PanelNotificationPage::default()) })
        }

        fn mark_read<'a>(&'a self, _: &'a Viewer, _: &'a str) -> Answer<'a, bool> {
            Box::pin(async { Ok(false) })
        }

        fn mark_all_read<'a>(&'a self, _: &'a Viewer) -> Answer<'a, u64> {
            Box::pin(async { Ok(0) })
        }
    }

    let seen = seen();
    let taken: Arc<dyn PanelNotificationSource> = Arc::new(Elsewhere);
    let error = PluginHarness::new()
        .state(taken)
        .plugin(FlyNotificationsPlugin)
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .err()
        .expect("the state is already published");
    assert!(
        error.to_string().contains("PanelNotificationSource"),
        "{error}"
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let seen = seen();
    let dependent = Dependent::new(&seen, Outcome::Hang);
    let entered = dependent.entered.clone();
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing().load().unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.register(FlyNotificationsPlugin).unwrap();
    manager.register(dependent).unwrap();
    {
        let mut boot = Box::pin(manager.boot());
        tokio::select! {
            _ = &mut boot => panic!("the hanging dependent never finishes start"),
            () = entered.notified() => {}
        }
    }
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(seen.lock().unwrap()[0], "start:Failed:Denied");
}
