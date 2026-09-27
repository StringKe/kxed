use kxed::prelude::*;
use kxed::{RuntimeConfig, TaskFailure};

#[task(mode = "normal", output = u32, error = String, max_input = 64, max_result = 64, kind = 41_500)]
struct Increment {
    value: u32,
    panic: bool,
}

impl NormalTask for Increment {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u32, String>> {
        assert!(!self.panic, "child panicked before returning its future");
        Box::pin(async move { Ok(self.value + 1) })
    }
}

#[task(mode = "map_reduce", child = Increment, output = u32, error = String, max_input = 64, max_result = 64, kind = 41_501)]
struct Sum {
    panic: bool,
}

impl MapReduceTask for Sum {
    type Child = Increment;

    fn map<'a>(&'a mut self, context: MapContext<Increment>) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            for value in 1..=2 {
                context
                    .emit(
                        ChildKey::new(value.to_string()).unwrap(),
                        Increment {
                            value,
                            panic: self.panic,
                        },
                    )
                    .await
                    .map_err(|error| error.to_string())?;
            }
            context.seal().await.map_err(|error| error.to_string())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<Increment>>,
    ) -> TaskFuture<'a, Result<u32, String>> {
        Box::pin(async move {
            let mut sum = 0;
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                match child.outcome.as_ref() {
                    TaskOutcome::Succeeded(value) => sum += value,
                    TaskOutcome::Failed(TaskFailure::Panic) => {
                        return Err("child construction panicked".into())
                    }
                    other => return Err(format!("unexpected child outcome: {other:?}")),
                }
            }
            Ok(sum)
        })
    }
}

#[tokio::test]
async fn mapper_construction_panic_is_a_typed_failure_and_does_not_break_later_work() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let service = running.state::<TaskService>().unwrap();
    let options = TaskOptions::new(64).unwrap();
    let failed = Sum { panic: true }
        .submit(&service, options.clone())
        .await
        .unwrap();
    assert_eq!(
        failed.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Reduce("child construction panicked".into()))
    );
    let healthy = Sum { panic: false }
        .submit(&service, options)
        .await
        .unwrap();
    assert_eq!(
        healthy.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(5)
    );
    running.shutdown().await.unwrap();
}
