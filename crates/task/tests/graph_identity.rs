use kxed_task::{
    ChildKey, ChildOutcomeOf, InstanceTrigger, MapContext, MapReduceTask, NormalTask,
    ReduceContext, TaskContext, TaskFuture, TaskMode, TaskOptions, TaskOutcome, TaskService,
    TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};

/// 回报自己 `ctx.id()` 的 Task：root 与 child 用同一个类型，两侧 id 因此可以
/// 直接比较。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct IdProbe;

impl TaskSpec for IdProbe {
    type Output = String;
    type Error = String;
    const KIND: u16 = 46_001;
    const IDENTITY: &'static str = "test.id-probe";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for IdProbe {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<String, String>> {
        let id = context.id().to_string();
        Box::pin(async move { Ok(id) })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct IdMap(u32);

impl TaskSpec for IdMap {
    type Output = Vec<String>;
    type Error = String;
    const KIND: u16 = 46_002;
    const IDENTITY: &'static str = "test.id-map";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 2_048;
}

impl MapReduceTask for IdMap {
    type Child = IdProbe;

    fn map<'a>(&'a mut self, context: MapContext<IdProbe>) -> TaskFuture<'a, Result<(), String>> {
        let count = self.0;
        Box::pin(async move {
            for ordinal in 0..count {
                context
                    .emit(ChildKey::new(format!("child-{ordinal}")).unwrap(), IdProbe)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            context.seal().await.map_err(|error| error.to_string())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<IdProbe>>,
    ) -> TaskFuture<'a, Result<Vec<String>, String>> {
        Box::pin(async move {
            let mut ids = Vec::new();
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                if let TaskOutcome::Succeeded(id) = child.outcome.as_ref() {
                    ids.push(id.clone());
                }
            }
            Ok(ids)
        })
    }
}

/// Map child 的 `ctx.id()` 与同进程 root 的 `TaskId` 必须不相交。历史上的 XOR
/// 派生会必然碰撞：`next_id` 低 8 字节是连续计数器，计数器 L 的第 k 个 child
/// 与计数器 `L ^ k` 的 root 逐字节相同，而 `L ^ k` 一定落在已发号区间里。
#[tokio::test]
async fn map_child_context_ids_never_collide_with_root_task_ids() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<IdProbe>().unwrap();
    service.register_map_reduce::<IdMap>().unwrap();

    let root = service
        .submit(
            IdMap(8),
            InstanceTrigger::Now,
            TaskOptions::new(2_048).unwrap(),
        )
        .await
        .unwrap();
    let TaskOutcome::Succeeded(child_ids) = root.result().await.unwrap().as_ref().clone() else {
        panic!("map-reduce root must succeed");
    };

    let mut root_ids = vec![root.id().to_string()];
    for _ in 0..8 {
        let handle = service
            .submit(
                IdProbe,
                InstanceTrigger::Now,
                TaskOptions::new(128).unwrap(),
            )
            .await
            .unwrap();
        assert!(matches!(
            handle.result().await.unwrap().as_ref(),
            TaskOutcome::Succeeded(_)
        ));
        root_ids.push(handle.id().to_string());
    }

    assert_eq!(child_ids.len(), 8);
    for id in &child_ids {
        assert!(
            !root_ids.contains(id),
            "child id {id} 与某个 root TaskId 逐字节相同"
        );
    }
    let mut unique = child_ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        unique.len(),
        child_ids.len(),
        "不同 ordinal 的 child id 必须互不相同"
    );
    service.shutdown().await.unwrap();
}
