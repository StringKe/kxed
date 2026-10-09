use kxed::prelude::*;
use kxed::task::{
    ChildKey, ChildOutcomeOf, MapCtx, MapReduceTask, ReduceCtx, TaskFailure, TaskOutcome,
};

#[derive(Serialize, Deserialize)]
struct Increment {
    value: u32,
    panic: bool,
}

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Increment {
    async fn run(self, _: &TaskCtx) -> Result<u32, String> {
        assert!(!self.panic, "child panicked while running");
        Ok(self.value + 1)
    }
}

#[derive(Serialize, Deserialize)]
struct Sum {
    panic: bool,
}

#[task(max_input = 64, max_result = 64)]
impl MapReduceTask for Sum {
    type Child = Increment;

    async fn map(&mut self, context: &MapCtx<Increment>) -> Result<(), String> {
        for value in 1..=2 {
            context
                .emit_child(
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
    }

    async fn reduce(self, context: &ReduceCtx<ChildOutcomeOf<Increment>>) -> Result<u32, String> {
        let mut sum = 0;
        while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
            match child.outcome.as_ref() {
                TaskOutcome::Succeeded(value) => sum += value,
                TaskOutcome::Failed(TaskFailure::Panic) => return Err("child panicked".into()),
                other => return Err(format!("unexpected child outcome: {other:?}")),
            }
        }
        Ok(sum)
    }
}

#[tokio::test]
async fn a_child_panic_is_a_typed_failure_and_does_not_break_later_work() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .start()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let failed = ctx.submit(Sum { panic: true }).await.unwrap();
    assert_eq!(
        failed.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Reduce("child panicked".into()))
    );
    let healthy = ctx.submit(Sum { panic: false }).await.unwrap();
    assert_eq!(healthy.output().await.unwrap(), 5);
    running.shutdown().await.unwrap();
}
