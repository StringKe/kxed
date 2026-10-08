use super::super::service_support::{until, Probe, ProbeState};
use super::super::support::DatabaseFixture;
use super::support::{result, single_slot, Host, Stages};
use kxed_task::{
    ChildKey, ChildOutcomeOf, InstanceTrigger, MapCtx, MapEmitError, MapReduceTask, ReduceCtx,
    TaskMode, TaskOptions, TaskOutcome, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// mapper 先 `emit_children` 前 `split` 个 child，再 `emit_children` 其余 child；`pause` 让 host 1 停在两批之间。
#[derive(Clone, Serialize, Deserialize)]
pub struct Spread {
    pub children: u8,
    pub split: u8,
    pub pause: bool,
    pub duplicate: bool,
}

impl Spread {
    pub fn new(children: u8, split: u8) -> Self {
        Self {
            children,
            split,
            pause: false,
            duplicate: false,
        }
    }
}

impl TaskSpec for Spread {
    type Output = Vec<String>;
    type Error = String;
    const KEY: u64 = 44_314;
    const IDENTITY: &'static str = "test.stored-spread";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 1024;
}

impl MapReduceTask for Spread {
    type Child = Probe;

    async fn map(&mut self, context: &MapCtx<Probe>) -> Result<(), String> {
        let stages = context.task().app().state::<Stages>().unwrap();
        let host = context.task().app().state::<ProbeState>().unwrap().host;
        stages.maps.fetch_add(1, Ordering::AcqRel);
        let children: Vec<(ChildKey, Probe)> = (0..self.children)
            .map(|child| {
                let probe = Probe {
                    wait: false,
                    failures: 0,
                };
                (ChildKey::new(child.to_string()).unwrap(), probe)
            })
            .collect();
        if self.duplicate {
            let mut repeated = children.clone();
            repeated.push(children[1].clone());
            expect_duplicate(context.emit_children(repeated).await, "1")?;
        }
        let (head, tail) = children.split_at(usize::from(self.split));
        context
            .emit_children(head.to_vec())
            .await
            .map_err(|error| error.to_string())?;
        if host == 1 && self.pause {
            stages.paused.fetch_add(1, Ordering::AcqRel);
            std::future::pending::<()>().await;
        }
        if self.duplicate {
            expect_duplicate(context.emit_children([children[0].clone()]).await, "0")?;
        }
        context
            .emit_children(tail.to_vec())
            .await
            .map_err(|error| error.to_string())?;
        context.seal().await.map_err(|error| error.to_string())
    }

    async fn reduce(
        self,
        context: &ReduceCtx<ChildOutcomeOf<Probe>>,
    ) -> Result<Vec<String>, String> {
        let mut keys = Vec::new();
        while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
            if !matches!(child.outcome.as_ref(), TaskOutcome::Succeeded(_)) {
                return Err("child failed".to_owned());
            }
            keys.push(child.child_key.to_string());
        }
        Ok(keys)
    }
}

fn expect_duplicate(result: Result<(), MapEmitError>, key: &str) -> Result<(), String> {
    match result {
        Err(MapEmitError::DuplicateKey(duplicate)) if duplicate.as_str() == key => Ok(()),
        other => Err(format!("expected duplicate {key}: {other:?}")),
    }
}

pub fn keys(count: u8) -> Vec<String> {
    (0..count).map(|child| child.to_string()).collect()
}

#[tokio::test]
async fn rejected_batches_write_nothing_and_admitted_batches_replay_after_restart() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    first.service.register_map_reduce::<Spread>().unwrap();
    let mut task = Spread::new(6, 3);
    task.pause = true;
    task.duplicate = true;
    let handle = first
        .service
        .submit(
            task,
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(1024),
        )
        .await
        .unwrap();
    until(|| first.stages.paused.load(Ordering::Acquire) == 1).await;
    first.service.shutdown().await.unwrap();
    let second = Host::new(Arc::new(fixture.reconnect().await), 2, single_slot()).await;
    second.service.register_map_reduce::<Spread>().unwrap();
    let handle = second.service.lookup::<Spread>(handle.id()).await.unwrap();
    assert_eq!(
        result(&handle).await.as_ref(),
        &TaskOutcome::Succeeded(keys(6))
    );
    assert_eq!(second.stages.maps.load(Ordering::Acquire), 1);
    assert_eq!(
        first.children.finished.load(Ordering::Acquire)
            + second.children.finished.load(Ordering::Acquire),
        6
    );
    second.service.shutdown().await.unwrap();
}
