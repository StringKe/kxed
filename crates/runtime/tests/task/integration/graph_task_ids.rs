use kxed_runtime::task::{
    ChildKey, ChildOutcomeOf, MapCtx, MapReduceTask, NormalTask, ReduceCtx, TaskCtx, TaskMode,
    TaskOutcome, TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};

/// 返回自身 `ctx.id()` 的探针任务，供 root 与 child 共用同一类型直接比对 ID。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct IdProbe;

impl TaskSpec for IdProbe {
    type Output = String;
    type Error = String;
    const KEY: u64 = 46_001;
    const NAME: &'static str = "test.id-probe";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for IdProbe {
    async fn run(self, ctx: &TaskCtx) -> Result<String, String> {
        Ok(ctx.id().to_string())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct IdMap(u32);

impl TaskSpec for IdMap {
    type Output = Vec<String>;
    type Error = String;
    const KEY: u64 = 46_002;
    const NAME: &'static str = "test.id-map";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 2_048;
}

impl MapReduceTask for IdMap {
    type Child = IdProbe;

    async fn map(&mut self, ctx: &MapCtx<IdProbe>) -> Result<(), String> {
        for ordinal in 0..self.0 {
            ctx.emit_child(ChildKey::new(format!("child-{ordinal}")).unwrap(), IdProbe)
                .await
                .map_err(|error| error.to_string())?;
        }
        ctx.seal().await.map_err(|error| error.to_string())
    }

    async fn reduce(self, ctx: &ReduceCtx<ChildOutcomeOf<IdProbe>>) -> Result<Vec<String>, String> {
        let mut ids = Vec::new();
        while let Some(child) = ctx.next().await.map_err(|error| error.to_string())? {
            if let TaskOutcome::Succeeded(id) = child.outcome.as_ref() {
                ids.push(id.clone());
            }
        }
        Ok(ids)
    }
}

/// Map child 的 `ctx.id()` 与同进程 root 的 `TaskId` 不相交，且不同 ordinal 的 child ID 互不相同。
#[tokio::test]
async fn map_child_context_ids_never_collide_with_root_task_ids() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<IdProbe>().unwrap();
    service.register_map_reduce::<IdMap>().unwrap();

    let root = service.submit(IdMap(8)).max_result(2_048).await.unwrap();
    let TaskOutcome::Succeeded(child_ids) = root.outcome().await.unwrap().as_ref().clone() else {
        panic!("map-reduce root must succeed");
    };

    let mut root_ids = vec![root.id().to_string()];
    for _ in 0..8 {
        let handle = service.submit(IdProbe).max_result(128).await.unwrap();
        assert!(matches!(
            handle.outcome().await.unwrap().as_ref(),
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
