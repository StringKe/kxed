//! 只 `use kxed::prelude::*`：Task、Resident 与连接上下文都直接调用 `submit`、`emit`、`resident`、`push`，不必先取 `.app()`。

use kxed::prelude::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

static SEEN: AtomicU32 = AtomicU32::new(0);

#[event]
struct Greeted {
    times: u32,
}

#[on(Greeted)]
async fn count(event: Greeted) {
    SEEN.store(event.times, Ordering::SeqCst);
}

#[derive(Serialize, Deserialize)]
struct Greet;

struct Greeter {
    times: u32,
}

#[kxed::resident(namespace = "kxed.tests.direct-greeter", messages = [Greet => u32], error = String, max_call = 64, max_reply = 64, idle = "0s")]
impl Resident for Greeter {
    async fn activate(_ctx: ResidentCtx) -> Result<Self, String> {
        Ok(Greeter { times: 0 })
    }
}

impl Handles<Greet> for Greeter {
    type Reply = u32;

    async fn handle(&mut self, _: Greet, ctx: &ResidentCtx) -> Result<u32, String> {
        self.times += 1;
        ctx.emit(Greeted { times: self.times })
            .map_err(|reject| reject.to_string())?;
        Ok(self.times)
    }
}

#[task(max_input = 64, max_result = 64)]
struct GreetTwice;

impl NormalTask for GreetTwice {
    async fn run(self, ctx: TaskContext) -> Result<(), String> {
        let greeter = ctx
            .resident::<Greeter>(ResidentId::new("greeter").map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
        for _ in 0..2 {
            greeter
                .call(Greet)
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

/// 连接上下文同样直接取能力；这里只证明编译通过，WebSocket 往返由其他用例覆盖。
#[allow(dead_code)]
async fn from_a_connection(ctx: ConnCtx) -> Result<(), String> {
    ctx.submit(GreetTwice, TaskOptions::default())
        .await
        .map_err(|error| error.to_string())?;
    ctx.emit(Greeted { times: 0 })
        .map_err(|reject| reject.to_string())?;
    let _ = ctx.resident::<Greeter>(ResidentId::new("greeter").map_err(|error| error.to_string())?);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn task_and_resident_contexts_reach_capabilities_without_app() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let handle = running
        .app()
        .submit(GreetTwice, TaskOptions::default())
        .await
        .expect("submit");
    let outcome = handle.result().await.expect("result available");
    assert!(
        matches!(*outcome, TaskOutcome::Succeeded(())),
        "{outcome:?}"
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while SEEN.load(Ordering::SeqCst) != 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the resident never emitted"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    running.shutdown().await.unwrap();
}
