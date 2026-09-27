use crate::support;

use kxed_task::{
    ChildKey, InstanceTrigger, MapContext, MapReport, MapTask, TaskFuture, TaskMode, TaskOptions,
    TaskOutcome, TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use support::graph::GraphChild;

/// 每一步是一次 `emit_all` 与期望的错误文本；实际结果不符时 mapper 失败。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct BatchPlan {
    steps: Vec<(Vec<String>, Option<String>)>,
}

impl TaskSpec for BatchPlan {
    type Output = MapReport;
    type Error = String;
    const KIND: u16 = 44_006;
    const IDENTITY: &'static str = "test.batch-plan";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for BatchPlan {
    type Child = GraphChild;

    fn map(self, context: MapContext<GraphChild>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            for (keys, expected) in self.steps {
                let children = keys
                    .iter()
                    .map(|key| (ChildKey::new(key.as_str()).unwrap(), GraphChild::ok(1)));
                let observed = context
                    .emit_all(children)
                    .await
                    .err()
                    .map(|error| error.to_string());
                if observed != expected {
                    return Err(format!("{keys:?}: expected {expected:?}, got {observed:?}"));
                }
            }
            context.seal().await.map_err(|error| error.to_string())
        })
    }
}

fn step(keys: &[&str], expected: Option<&str>) -> (Vec<String>, Option<String>) {
    (
        keys.iter().map(|key| (*key).to_owned()).collect(),
        expected.map(str::to_owned),
    )
}

async fn run(settings: TaskSettings, steps: Vec<(Vec<String>, Option<String>)>) -> MapReport {
    let service = TaskService::new(settings).unwrap();
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<BatchPlan>().unwrap();
    let handle = service
        .submit(
            BatchPlan { steps },
            InstanceTrigger::Now,
            TaskOptions::new(512).unwrap(),
        )
        .await
        .unwrap();
    let outcome = handle.result().await.unwrap();
    service.shutdown().await.unwrap();
    match outcome.as_ref() {
        TaskOutcome::Succeeded(report) => *report,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn duplicate_keys_reject_the_whole_batch_before_admission() {
    let report = run(
        TaskSettings::default(),
        vec![
            step(&["a", "b", "a"], Some("duplicate Map child key: a")),
            step(&["a", "b"], None),
            step(&["c", "b"], Some("duplicate Map child key: b")),
            step(&[], None),
            step(&["c"], None),
        ],
    )
    .await;
    assert_eq!(report, MapReport::checked(3, 0, 0, 0, 0, 0, 3).unwrap());
}

#[tokio::test]
async fn per_root_capacity_rejects_an_oversized_batch_before_admission() {
    let mut settings = TaskSettings::default();
    settings.graph_per_root_children = 3;
    settings.graph_per_root_in_flight = 1;
    settings.graph_reorder_window = 1;
    let capacity = Some("Map child exceeds graph capacity");
    let report = run(
        settings,
        vec![
            step(&["a", "b", "c", "d"], capacity),
            step(&["a", "b", "c"], None),
            step(&["d"], capacity),
        ],
    )
    .await;
    assert_eq!(report, MapReport::checked(3, 0, 0, 0, 0, 0, 3).unwrap());
}
