use backend::prelude::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

static EVENT_VALUE: AtomicU32 = AtomicU32::new(0);
static TASK_VALUE: AtomicU32 = AtomicU32::new(0);

#[event]
struct Notice {
    value: u32,
}

#[on(Notice)]
async fn observe(event: Notice, ctx: AppCtx) {
    if ctx.state::<TaskService>().is_some() {
        EVENT_VALUE.store(event.value, Ordering::Release);
    }
}

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 6001
)]
struct Work {
    value: u32,
}

impl NormalTask for Work {
    fn run(self, _: TaskContext) -> TaskFuture<'static, std::result::Result<(), String>> {
        Box::pin(async move {
            TASK_VALUE.store(self.value, Ordering::Release);
            Ok(())
        })
    }
}

#[dispatch]
async fn add_one(value: u32) -> Result<u32, AppErr> {
    Ok(value + 1)
}

#[dispatch]
async fn add_with_state(value: u32, ctx: AppCtx) -> Result<u32, AppErr> {
    let present = ctx.state::<TaskService>().is_some();
    Ok(value + u32::from(present))
}

async fn wait_for(value: &AtomicU32, expected: u32) {
    backend::tokio::time::timeout(Duration::from_secs(2), async {
        while value.load(Ordering::Acquire) != expected {
            backend::tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "handler value remained {} instead of {expected}",
            value.load(Ordering::Acquire)
        )
    });
}

#[backend::tokio::main]
async fn main() -> backend::Result<()> {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral()?)
        .events(|events| {
            events.register::<Notice>();
        })
        .start()
        .await?;
    let service = running.state::<TaskService>().expect("TaskService");
    let options = TaskOptions::new(64).expect("task options");

    Notice { value: 7 }.emit().expect("event admission");
    Work { value: 11 }
        .submit(&service, options.clone())
        .await
        .expect("task admission")
        .result()
        .await
        .expect("task result");
    assert_eq!(add_one(41).await?, 42);
    assert_eq!(add_with_state(8).await?, 9);
    wait_for(&EVENT_VALUE, 7).await;
    wait_for(&TASK_VALUE, 11).await;
    Work { value: 12 }
        .submit_after(&service, Duration::from_millis(1), options.clone())
        .await
        .expect("delayed task admission")
        .result()
        .await
        .expect("delayed result");
    wait_for(&TASK_VALUE, 12).await;
    Work { value: 13 }
        .submit_at(
            &service,
            std::time::SystemTime::now() + Duration::from_millis(1),
            options,
        )
        .await
        .expect("scheduled task admission")
        .result()
        .await
        .expect("scheduled result");
    wait_for(&TASK_VALUE, 13).await;

    running.shutdown().await?;
    println!("PASS: renamed kxed facade macros execute all capability bridges");
    Ok(())
}
