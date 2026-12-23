//! 慢 poll 日志要能直接定位：受管任务与生命周期 hook 都带上所属 plugin 和自己的名字，两者各记各的。

use kxed_core::plugin::{Plugin, PluginResult, PluginRun};
use kxed_core::testing::{CapturedLogs, PluginHarness, EVENT_LIMIT};
use kxed_core::DEFAULT_SLOW_POLL_THRESHOLD;
use std::time::Duration;

struct Blocking;

fn block() {
    std::thread::sleep(DEFAULT_SLOW_POLL_THRESHOLD * 3 / 2);
}

impl Plugin for Blocking {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        block();
        let stop = ctx.stop_token();
        ctx.spawn("recompute", async move {
            block();
            stop.cancelled().await;
            Ok(())
        })
    }
}

#[tokio::test]
async fn a_slow_poll_names_the_plugin_task_or_hook_that_held_the_thread() {
    let (logs, _subscriber) = CapturedLogs::install();
    let mut running = PluginHarness::new().plugin(Blocking).boot().await.unwrap();
    let handlers = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let slow = logs.containing("slow poll threshold");
            if slow.len() >= 2 {
                return slow;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("both slow polls are logged");
    assert!(handlers.iter().all(|event| event["surface"] == "plugin"));
    assert!(
        handlers[0]["handler"].ends_with("Blocking/start"),
        "{handlers:?}"
    );
    assert!(
        handlers[1]["handler"].ends_with("Blocking/recompute"),
        "{handlers:?}"
    );
    running.shutdown().await.unwrap();
}
