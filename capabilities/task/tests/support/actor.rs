use kxed_core::audit::{current_actor, Actor};
use kxed_task::{
    ChildKey, ChildOutcomeOf, MapContext, MapReduceTask, MapReport, MapTask, NormalTask,
    ReduceContext, TaskContext, TaskFailure, TaskFuture, TaskMode, TaskOutcome, TaskSpec,
};
use serde::{Deserialize, Serialize};

pub type ActorView = (String, Option<String>);

pub fn view(actor: &Actor) -> ActorView {
    (actor.actor_type().to_owned(), actor.id().map(str::to_owned))
}

pub fn admin() -> Actor {
    Actor::new("admin", "42").unwrap()
}

/// 同时带回作用域里的 `current_actor()` 与 `TaskContext::actor()`：两者都必须是提交者。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WhoRuns;

impl TaskSpec for WhoRuns {
    type Output = (ActorView, ActorView);
    type Error = String;
    const KIND: u16 = 46_101;
    const IDENTITY: &'static str = "test.actor.who-runs";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 1_024;
}

impl NormalTask for WhoRuns {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok((view(&current_actor()), view(context.actor()))) })
    }
}

/// Map 模式的结果只有计数，mapper 只能经业务错误带回作用域里的 `current_actor()` 与 `context.actor()`。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapScope;

impl TaskSpec for MapScope {
    type Output = MapReport;
    type Error = (ActorView, ActorView);
    const KIND: u16 = 46_103;
    const IDENTITY: &'static str = "test.actor.map-scope";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 1_024;
}

impl MapTask for MapScope {
    type Child = WhoRuns;

    fn map(self, context: MapContext<WhoRuns>) -> TaskFuture<'static, Result<(), Self::Error>> {
        Box::pin(async move { Err((view(&current_actor()), view(context.task().actor()))) })
    }
}

pub fn mapped_as(actor: &Actor) -> TaskOutcome<MapReport, (ActorView, ActorView)> {
    TaskOutcome::Failed(TaskFailure::Map((view(actor), view(actor))))
}

/// 结果依次是 mapper 作用域、reduce 作用域、reduce context，再按 child 顺序追加每个 child 的两项。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ActorTree {
    mapper: Option<ActorView>,
}

pub const ACTOR_TREE_VIEWS: usize = 7;

impl TaskSpec for ActorTree {
    type Output = Vec<ActorView>;
    type Error = String;
    const KIND: u16 = 46_102;
    const IDENTITY: &'static str = "test.actor.tree";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 1_024;
    const MAX_ENCODED_RESULT_BYTES: usize = 4_096;
}

impl MapReduceTask for ActorTree {
    type Child = WhoRuns;

    fn map<'a>(&'a mut self, context: MapContext<WhoRuns>) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.mapper = Some(view(&current_actor()));
            for key in ["first", "second"] {
                context
                    .emit(ChildKey::new(key).unwrap(), WhoRuns)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            context.seal().await.map_err(|error| error.to_string())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<WhoRuns>>,
    ) -> TaskFuture<'a, Result<Vec<ActorView>, String>> {
        Box::pin(async move {
            let mapper = self
                .mapper
                .clone()
                .ok_or_else(|| "mapper state was lost".to_owned())?;
            let mut seen = vec![mapper, view(&current_actor()), view(context.task().actor())];
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                let TaskOutcome::Succeeded((scoped, carried)) = child.outcome.as_ref() else {
                    return Err(format!("child {} did not succeed", child.child_key));
                };
                seen.extend([scoped.clone(), carried.clone()]);
            }
            Ok(seen)
        })
    }
}
