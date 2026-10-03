use kxed_task::{
    ChildKey, ChildOutcomeOf, IdempotencyKey, InstanceTrigger, MapContext, MapReduceTask,
    MapReport, MapTask, NormalTask, ReduceContext, RetryPolicy, RetryableFailure, TaskContext,
    TaskFailure, TaskMode, TaskOptions, TaskOutcome, TaskService, TaskSpec,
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
    const KIND: u16 = 44_321;
    const IDENTITY: &'static str = "test.observed-child";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 128;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl NormalTask for Child {
    async fn run(self, context: TaskContext) -> Result<u8, String> {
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
    const KIND: u16 = 44_322;
    const IDENTITY: &'static str = "test.observed-graph";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 128;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapReduceTask for Graph {
    type Child = Child;

    fn map(
        &mut self,
        context: MapContext<Child>,
    ) -> impl Future<Output = Result<(), String>> + Send {
        assert!(
            self.0 != PanicAt::MapConstruction,
            "intentional map construction panic"
        );
        async move {
            assert!(self.0 != PanicAt::MapPoll, "intentional map poll panic");
            context
                .emit(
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
        mut context: ReduceContext<ChildOutcomeOf<Child>>,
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
    const KIND: u16 = 44_323;
    const IDENTITY: &'static str = "test.observed-map";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 128;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for MapOnly {
    type Child = Child;

    #[allow(unreachable_code)]
    fn map(self, _: MapContext<Child>) -> impl Future<Output = Result<(), String>> + Send {
        panic!("intentional map-only construction panic");
        std::future::pending()
    }
}

fn options(key: &str) -> TaskOptions {
    TaskOptions::new(512)
        .unwrap()
        .with_retry(
            RetryPolicy::fixed(3, Duration::from_millis(1))
                .unwrap()
                .with_retryable_failures(&[RetryableFailure::Panic])
                .unwrap(),
        )
        .with_idempotency_key(IdempotencyKey::new(key).unwrap())
}

pub async fn verify(service: &TaskService) {
    service.register_normal::<Child>().unwrap();
    service.register_map::<MapOnly>().unwrap();
    service.register_map_reduce::<Graph>().unwrap();
    let normal = service
        .submit(
            Child { failures: 2 },
            InstanceTrigger::Now,
            options("normal"),
        )
        .await
        .unwrap();
    assert_eq!(
        normal.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1)
    );
    let child = service
        .submit(
            Graph(PanicAt::Child),
            InstanceTrigger::Now,
            options("child"),
        )
        .await
        .unwrap();
    assert_eq!(
        child.result().await.unwrap().as_ref(),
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
        let graph = service
            .submit(
                Graph(stage),
                InstanceTrigger::Now,
                options(&format!("stage-{index}")),
            )
            .await
            .unwrap();
        assert_eq!(
            graph.result().await.unwrap().as_ref(),
            &TaskOutcome::Failed(TaskFailure::Panic)
        );
    }
    let map = service
        .submit(MapOnly, InstanceTrigger::Now, options("map-only"))
        .await
        .unwrap();
    assert_eq!(
        map.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Panic)
    );
    let healthy = service
        .submit(
            Graph(PanicAt::None),
            InstanceTrigger::Now,
            options("healthy"),
        )
        .await
        .unwrap();
    assert_eq!(
        healthy.result().await.unwrap().as_ref(),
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
