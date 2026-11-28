//! 积压按队列合计的换算，与发布 `QueueAdmin` 的私有 plugin 的生命周期：依赖 Task、就绪、两轮停机、后续 plugin 失败或启动被取消时回滚。plugin 是 crate 私有类型，只能在 lib 里注册；这些用例不声明 Task。

use super::{merge, FlyQueueAdminPlugin};
use crate::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_livecell::fly::ops::{DeadLetterPage, QueueAdmin, QueueStatus};
use kxed_livecell::fly::sdui::ComponentFuture;
use kxed_livecell::fly::ResourceError;
use kxed_runtime::task::{QueueState, TaskBacklog, TaskPlugin, TaskSettings};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Answer<'a, T> = ComponentFuture<'a, Result<T, ResourceError>>;

/// 积压按声明所在的队列合计，没有声明认领的名字不计入；声明了却不在队列状态里的队列补一行。
#[test]
fn backlog_is_summed_per_queue_of_the_declaration() {
    let counts = |name: &str, queued: u64, waiting_children: u64| TaskBacklog {
        name: name.to_owned(),
        queued,
        waiting_children,
        unfinished: queued + waiting_children,
        ..TaskBacklog::default()
    };
    let queue_of = |name: &str| match name {
        "mail.send" | "mail.digest" => Some("mail"),
        "report" => Some("reports"),
        _ => None,
    };
    let states = Vec::<QueueState>::new();
    let backlog = vec![
        counts("mail.send", 3, 0),
        counts("mail.digest", 1, 2),
        counts("report", 4, 0),
        counts("renamed.long.ago", 9, 0),
    ];
    let queues = merge(states, backlog, queue_of);
    let summary: Vec<(&str, u64, u64)> = queues
        .iter()
        .map(|queue| (queue.name.as_str(), queue.queued, queue.waiting))
        .collect();
    assert_eq!(summary, [("mail", 4, 2), ("reports", 4, 0)]);
    assert_eq!(queues[0].unfinished(), 6);
}

type Seen = Arc<Mutex<Vec<String>>>;

#[derive(Clone, Copy)]
enum Outcome {
    Succeed,
    Fail,
    Hang,
}

/// 依赖方在每个阶段取一次发布的 `QueueAdmin` 并读一次队列，再按 `outcome` 成功、失败或挂起。
struct Dependent {
    seen: Seen,
    outcome: Outcome,
}

impl Dependent {
    fn new(seen: &Seen, outcome: Outcome) -> Self {
        Self {
            seen: seen.clone(),
            outcome,
        }
    }

    async fn record(&self, round: &str, admin: &dyn QueueAdmin) {
        let queues = admin.queues().await.map_or(0, |queues| queues.len());
        self.seen.lock().unwrap().push(format!("{round}:{queues}"));
    }

    async fn probe(&self, ctx: &PluginStop, round: &str) -> PluginResult {
        let admin = ctx.require_state::<Arc<dyn QueueAdmin>>()?;
        self.record(round, &**admin).await;
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<FlyQueueAdminPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let admin = ctx.require_state::<Arc<dyn QueueAdmin>>()?;
        self.record("start", &**admin).await;
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("dependent startup failed")),
            Outcome::Hang => std::future::pending().await,
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.probe(&ctx, "begin_drain").await
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.probe(&ctx, "drain").await
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

/// 内存模式的 Task 只有 `default` 一个队列。
const ROUNDS: [&str; 3] = ["start:1", "begin_drain:1", "drain:1"];

fn harness() -> PluginHarness {
    PluginHarness::new()
        .plugin(TaskPlugin::new(TaskSettings::default()))
        .plugin(FlyQueueAdminPlugin)
}

#[tokio::test]
async fn without_the_task_plugin_registration_fails() {
    let error = PluginHarness::new()
        .plugin(FlyQueueAdminPlugin)
        .boot()
        .await
        .err()
        .expect("the Task plugin is required");
    assert!(error.to_string().contains("TaskPlugin"), "{error}");
}

#[tokio::test]
async fn the_admin_stays_published_through_both_drain_rounds_and_shutdown_stops_it() {
    let seen = seen();
    let mut running = harness()
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .unwrap();
    assert!(running.status::<FlyQueueAdminPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), ROUNDS);
    assert!(running.state::<Arc<dyn QueueAdmin>>().is_none());
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let seen = seen();
    let error = harness()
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

/// 同一个 state 已被别人发布时，这个 plugin 自己的 start 中途失败，已启动的 Task 随之回滚。
#[tokio::test]
async fn its_own_start_failure_rolls_back_the_task_plugin() {
    struct Elsewhere;

    impl QueueAdmin for Elsewhere {
        fn queues(&self) -> Answer<'_, Vec<QueueStatus>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn pause<'a>(&'a self, _: &'a str) -> Answer<'a, ()> {
            Box::pin(async { Ok(()) })
        }

        fn resume<'a>(&'a self, _: &'a str) -> Answer<'a, ()> {
            Box::pin(async { Ok(()) })
        }

        fn dead_letters<'a>(&'a self, _: Option<&'a str>, _: usize) -> Answer<'a, DeadLetterPage> {
            Box::pin(async { Ok(DeadLetterPage::default()) })
        }

        fn replay<'a>(&'a self, id: &'a str) -> Answer<'a, String> {
            Box::pin(async move { Ok(id.to_owned()) })
        }

        fn purge<'a>(&'a self, _: &'a [String]) -> Answer<'a, u64> {
            Box::pin(async { Ok(0) })
        }
    }

    let taken: Arc<dyn QueueAdmin> = Arc::new(Elsewhere);
    let error = harness()
        .state(taken)
        .boot()
        .await
        .err()
        .expect("the state is already published");
    assert!(error.to_string().contains("QueueAdmin"), "{error}");
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let seen = seen();
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing().load().unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager
        .register(TaskPlugin::new(TaskSettings::default()))
        .unwrap();
    manager.register(FlyQueueAdminPlugin).unwrap();
    manager
        .register(Dependent::new(&seen, Outcome::Hang))
        .unwrap();
    let boot = tokio::time::timeout(Duration::from_millis(200), manager.boot()).await;
    assert!(boot.is_err(), "the hanging dependent never finishes start");
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(seen.lock().unwrap()[0], "start:1");
}
