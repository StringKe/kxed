use task_runtime::{
    task, NormalTask, TaskContext, TaskDeclaration, TaskFuture, TaskOptions, TaskOutcome, TaskSpec,
};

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

/// 显式 identity 让持久记录在移动 module 后仍能被认领。
#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 128,
    max_result = 128,
    identity = "renamed.stable"
)]
struct StableTask;

impl NormalTask for StableTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok(()) })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    assert_eq!(<StableTask as TaskSpec>::IDENTITY, "renamed.stable");
    assert!(task_runtime::__inventory::iter::<TaskDeclaration>
        .into_iter()
        .any(|declaration| declaration.identity == "renamed.stable"
            && declaration.kind == task_runtime::__task_kind_of("renamed.stable")));
    assert!(task_runtime::__inventory::iter::<task_runtime::__WireShape>
        .into_iter()
        .any(|shape| shape.surface == task_runtime::__WireSurface::Task
            && shape.identity == "renamed.stable"
            && shape.shape == StableTask::__KXED_TASK_SHAPE));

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
