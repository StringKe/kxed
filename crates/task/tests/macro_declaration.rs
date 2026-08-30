use kxed_task::{
    task, ChildOutcomeOf, MapContext, MapReduceTask, MapReport, MapTask, NormalTask, ReduceContext,
    TaskContext, TaskFuture, TaskOptions, TaskOutcome, TaskService,
};

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 128,
    max_result = 128
)]
struct Increment(u32);

impl NormalTask for Increment {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok(self.0 + 1) })
    }
}

#[task(
    mode = "map",
    child = Increment,
    error = String,
    max_input = 128,
    max_result = 256,
    kind = 61002
)]
struct EmptyMap;

impl MapTask for EmptyMap {
    type Child = Increment;

    fn map(self, context: MapContext<Self::Child>) -> TaskFuture<'static, Result<(), Self::Error>> {
        Box::pin(async move { context.seal().await.map_err(|error| error.to_string()) })
    }
}

#[task(
    mode = "map_reduce",
    child = Increment,
    output = u32,
    error = String,
    max_input = 128,
    max_result = 256,
    kind = 61003
)]
struct EmptyReduce;

impl MapReduceTask for EmptyReduce {
    type Child = Increment;

    fn map<'a>(
        &'a mut self,
        context: MapContext<Self::Child>,
    ) -> TaskFuture<'a, Result<(), Self::Error>> {
        Box::pin(async move { context.seal().await.map_err(|error| error.to_string()) })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<Self::Child>>,
    ) -> TaskFuture<'a, Result<Self::Output, Self::Error>> {
        Box::pin(async move {
            assert!(context
                .next()
                .await
                .map_err(|error| error.to_string())?
                .is_none());
            Ok(7)
        })
    }
}

#[tokio::test]
async fn macro_declaration_is_installed_and_convenience_submits() {
    let service = TaskService::new(Default::default()).unwrap();
    let handle = Increment(41)
        .submit(&service, TaskOptions::new(128).unwrap())
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(42)
    );
    let map = EmptyMap
        .submit(&service, TaskOptions::new(256).unwrap())
        .await
        .unwrap();
    assert_eq!(
        map.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(MapReport::default())
    );
    let reduce = EmptyReduce
        .submit(&service, TaskOptions::new(256).unwrap())
        .await
        .unwrap();
    assert_eq!(
        reduce.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    assert_eq!(
        kxed_task::validate_registry()
            .unwrap()
            .get(<Increment as kxed_task::TaskSpec>::KIND)
            .map(|declaration| declaration.identity),
        Some(<Increment as kxed_task::TaskSpec>::IDENTITY)
    );
    service.shutdown().await.unwrap();
}
