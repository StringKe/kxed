use super::worker::{append, HostState, ProcessTask};
use kxed_task::{
    ChildKey, ChildOutcomeOf, MapContext, MapReduceTask, ReduceContext, TaskFuture, TaskMode,
    TaskOutcome, TaskSpec,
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
    const KIND: u16 = 44_312;
    const IDENTITY: &'static str = "test.stored-process-fold";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 1024;
}

impl MapReduceTask for ProcessFold {
    type Child = ProcessTask;

    fn map<'a>(
        &'a mut self,
        context: MapContext<ProcessTask>,
    ) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let state = context.task().app().state::<HostState>().unwrap();
            append(&state.log, &format!("map:{}", context.task().id()));
            if matches!(self.pause, Pause::Hang) {
                std::future::pending::<()>().await;
            }
            for child in 0..self.children {
                context
                    .emit(
                        ChildKey::new(child.to_string()).unwrap(),
                        ProcessTask { delay_millis: 200 },
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                if child == 0 && state.host == 1 && matches!(self.pause, Pause::Map) {
                    pause(&state, self.pause, context.task().id()).await;
                }
            }
            context.seal().await.map_err(|error| error.to_string())?;
            if state.host == 1 && matches!(self.pause, Pause::Sealed) {
                pause(&state, self.pause, context.task().id()).await;
            }
            self.offset += 100;
            Ok(())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<ProcessTask>>,
    ) -> TaskFuture<'a, Result<Summary, String>> {
        Box::pin(async move {
            let state = context.task().app().state::<HostState>().unwrap();
            append(&state.log, &format!("reduce:{}", context.task().id()));
            let mut children = Vec::new();
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                let TaskOutcome::Succeeded(host) = child.outcome.as_ref() else {
                    return Err("child failed".into());
                };
                children.push((child.child_key.to_string(), *host));
                if state.host == 1 && matches!(self.pause, Pause::Reduce) {
                    pause(&state, self.pause, context.task().id()).await;
                }
            }
            Ok(Summary {
                offset: self.offset,
                children,
            })
        })
    }
}

async fn pause(state: &HostState, pause: Pause, id: kxed_task::TaskId) {
    append(&state.log, &format!("{}-paused:{id}", pause.label()));
    tokio::time::sleep(Duration::from_secs(2)).await;
    append(&state.log, &format!("{}-continued:{id}", pause.label()));
}
