use task_runtime::{task, NormalTask, TaskContext, TaskFuture, TaskOptions, TaskOutcome};

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 128,
    max_result = 128,
    kind = 62001
)]
struct RenamedTask(u32);

impl NormalTask for RenamedTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok(self.0 + 1) })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let service = task_runtime::TaskService::new(Default::default()).unwrap();
    let handle = RenamedTask(41)
        .submit(&service, TaskOptions::new(128).unwrap())
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(42)
    );
    service.shutdown().await.unwrap();
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
