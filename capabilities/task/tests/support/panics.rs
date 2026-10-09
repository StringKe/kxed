use kxed_task::{
    ChildKey, ChildOutcomeOf, MapCtx, MapReduceTask, MapReport, MapTask, NormalTask, ReduceCtx,
    RetryPolicy, Submit, TaskCtx, TaskFailure, TaskMode, TaskOutcome, TaskService, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct Child {
    failures: u32,
}

impl TaskSpec for Child {
    type Output = u8;
    type Error = String;
    const KEY: u64 = 44_321;
    const IDENTITY: &'static str = "test.observed-child";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 128;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl NormalTask for Child {
    async fn run(self, context: &TaskCtx) -> Result<u8, String> {
        assert!(
            context.attempt() >= self.failures,
            "intentional child panic"
        );
        Ok(1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum PanicAt {
    None,
    Child,
    MapConstruction,
    MapPoll,
    ReduceConstruction,
    ReducePoll,
}

#[derive(Serialize, Deserialize)]
struct Graph(PanicAt);

impl TaskSpec for Graph {
    type Output = u8;
    type Error = String;
    const KEY: u64 = 44_322;
    const IDENTITY: &'static str = "test.observed-graph";
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 128;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapReduceTask for Graph {
    type Child = Child;

    fn map(&mut self, context: &MapCtx<Child>) -> impl Future<Output = Result<(), String>> + Send {
        assert!(
            self.0 != PanicAt::MapConstruction,
            "intentional map construction panic"
        );
        async move {
            assert!(self.0 != PanicAt::MapPoll, "intentional map poll panic");
            context
                .emit_child(
                    ChildKey::new("one").unwrap(),
                    Child {
                        failures: if self.0 == PanicAt::Child { 2 } else { 0 },
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
            context.seal().await.map_err(|error| error.to_string())
        }
    }

    fn reduce(
        self,
        context: &ReduceCtx<ChildOutcomeOf<Child>>,
    ) -> impl Future<Output = Result<u8, String>> + Send {
        assert!(
            self.0 != PanicAt::ReduceConstruction,
            "intentional reduce construction panic"
        );
        async move {
            assert!(
                self.0 != PanicAt::ReducePoll,
                "intentional reduce poll panic"
            );
            let mut sum = 0;
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                let TaskOutcome::Succeeded(value) = child.outcome.as_ref() else {
                    return Err("child failed".into());
                };
                sum += value;
            }
            Ok(sum)
        }
    }
}

#[derive(Serialize, Deserialize)]
struct MapOnly;

impl TaskSpec for MapOnly {
    type Output = MapReport;
    type Error = String;
    const KEY: u64 = 44_323;
    const IDENTITY: &'static str = "test.observed-map";
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 128;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for MapOnly {
    type Child = Child;

    #[allow(unreachable_code)]
    fn map(self, _: &MapCtx<Child>) -> impl Future<Output = Result<(), String>> + Send {
        panic!("intentional map-only construction panic");
        std::future::pending()
    }
}

/// panic 属于结果未知，只有 idempotent 档才重试；图 root 不重试，child 继承 root 的策略。
fn retried<'a, T: TaskSpec>(submit: Submit<'a, T>, key: &str) -> Submit<'a, T> {
    submit
        .max_result(512)
        .retry(RetryPolicy::fixed(3, Duration::from_millis(1)).idempotent())
        .key(key)
}

pub async fn verify(service: &TaskService) {
    service.register_normal::<Child>().unwrap();
    service.register_map::<MapOnly>().unwrap();
    service.register_map_reduce::<Graph>().unwrap();
    let normal = retried(service.submit(Child { failures: 2 }), "normal")
        .await
        .unwrap();
    assert_eq!(
        normal.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1)
    );
    let child = retried(service.submit(Graph(PanicAt::Child)), "child")
        .await
        .unwrap();
    assert_eq!(
        child.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1)
    );
    for (index, stage) in [
        PanicAt::MapConstruction,
        PanicAt::MapPoll,
        PanicAt::ReduceConstruction,
        PanicAt::ReducePoll,
    ]
    .into_iter()
    .enumerate()
    {
        let graph = retried(service.submit(Graph(stage)), &format!("stage-{index}"))
            .await
            .unwrap();
        assert_eq!(
            graph.outcome().await.unwrap().as_ref(),
            &TaskOutcome::Failed(TaskFailure::Panic)
        );
    }
    let map = retried(service.submit(MapOnly), "map-only").await.unwrap();
    assert_eq!(
        map.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Panic)
    );
    let healthy = retried(service.submit(Graph(PanicAt::None)), "healthy")
        .await
        .unwrap();
    assert_eq!(
        healthy.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1)
    );
    let metrics = service.render_metrics();
    for expected in [
        "kxed_task_panic_total{stage=\"normal\"} 4",
        "kxed_task_panic_total{stage=\"map\"} 3",
        "kxed_task_panic_total{stage=\"reduce\"} 2",
        "kxed_task_attempt_total{outcome=\"panic\"} 4",
        "kxed_task_attempt_total{outcome=\"success\"} 5",
    ] {
        assert!(
            metrics.lines().any(|line| line == expected),
            "missing {expected}: {metrics}"
        );
    }
}
