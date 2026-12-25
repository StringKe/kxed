use super::worker::{HostState, ProcessTask, append};
use kxed_core::AppCtxAccess as _;
use kxed_runtime::task::{
    ChildKey, ChildOutcomeOf, MapCtx, MapReduceTask, ReduceCtx, TaskMode, TaskOutcome, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Pause {
    None,
    Map,
    Sealed,
    Reduce,
    /// 每个进程上的 mapper 都停住不返回，测试据此在 mapper 运行中杀掉任意 owner。
    Hang,
}

impl Pause {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Map => "map",
            Self::Sealed => "sealed",
            Self::Reduce => "reduce",
            Self::Hang => "hang",
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct ProcessFold {
    pub children: u8,
    pub offset: u32,
    pub pause: Pause,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub offset: u32,
    pub children: Vec<(String, u32)>,
}

impl TaskSpec for ProcessFold {
    type Output = Summary;
    type Error = String;
    const KEY: u64 = 44_312;
    const NAME: &'static str = "test.stored-process-fold";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 1024;
}

impl MapReduceTask for ProcessFold {
    type Child = ProcessTask;

    async fn map(&mut self, ctx: &MapCtx<ProcessTask>) -> Result<(), String> {
        let state = ctx.task().app().state::<HostState>().unwrap();
        append(&state.log, &format!("map:{}", ctx.task().id()));
        if matches!(self.pause, Pause::Hang) {
            std::future::pending::<()>().await;
        }
        for child in 0..self.children {
            ctx.emit_child(
                ChildKey::new(child.to_string()).unwrap(),
                ProcessTask { delay_ms: 200 },
            )
            .await
            .map_err(|error| error.to_string())?;
            if child == 0 && state.host == 1 && matches!(self.pause, Pause::Map) {
                pause(&state, self.pause, ctx.task().id()).await;
            }
        }
        ctx.seal().await.map_err(|error| error.to_string())?;
        if state.host == 1 && matches!(self.pause, Pause::Sealed) {
            pause(&state, self.pause, ctx.task().id()).await;
        }
        self.offset += 100;
        Ok(())
    }

    async fn reduce(self, ctx: &ReduceCtx<ChildOutcomeOf<ProcessTask>>) -> Result<Summary, String> {
        let state = ctx.task().app().state::<HostState>().unwrap();
        append(&state.log, &format!("reduce:{}", ctx.task().id()));
        let mut children = Vec::new();
        while let Some(child) = ctx.next().await.map_err(|error| error.to_string())? {
            let TaskOutcome::Succeeded(host) = child.outcome.as_ref() else {
                return Err("child failed".into());
            };
            children.push((child.child_key.to_string(), *host));
            if state.host == 1 && matches!(self.pause, Pause::Reduce) {
                pause(&state, self.pause, ctx.task().id()).await;
            }
        }
        Ok(Summary {
            offset: self.offset,
            children,
        })
    }
}

pub(super) const STAGE_PAUSE: Duration = Duration::from_secs(2);
pub(super) const WAIT_FOR_JOINER: &str = "wait-for-joiner";

async fn pause(state: &HostState, pause: Pause, id: kxed_runtime::task::TaskId) {
    let pending = state.log.with_file_name(WAIT_FOR_JOINER);
    append(&state.log, &format!("{}-paused:{id}", pause.label()));
    if pending.exists() {
        while pending.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    } else {
        tokio::time::sleep(STAGE_PAUSE).await;
    }
    append(&state.log, &format!("{}-continued:{id}", pause.label()));
}
