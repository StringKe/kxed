use kxed::error::Reject;
use kxed::plugin::{Plugin, PluginResult, PluginStop};
use kxed::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static DRAIN_NOTICE_HITS: AtomicUsize = AtomicUsize::new(0);

#[event]
struct DrainNotice;

#[on(DrainNotice)]
async fn count_drain_notice(_event: DrainNotice) {
    DRAIN_NOTICE_HITS.fetch_add(1, Ordering::Release);
}

type EmitOutcome = Arc<Mutex<Option<Result<(), Option<Reject>>>>>;

/// custom plugin 在逆拓扑 drain 顺序中位于 `EventPlugin` 之前，其 `drain` hook 运行于「拒绝外部新流量、排空已接纳工作」的窗口内。
struct EmitDuringDrain(EmitOutcome);

impl Plugin for EmitDuringDrain {
    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        let emitted = AppCtx::new(ctx.app_state()).emit(DrainNotice).await;
        *self.0.lock().unwrap() = Some(emitted.map_err(|error| error.reject()));
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drain_keeps_already_accepted_capabilities_alive() {
    let outcome: EmitOutcome = Arc::new(Mutex::new(None));
    let running = App::new()
        .config(crate::ephemeral::config())
        .plugin(EmitDuringDrain(outcome.clone()))
        .start()
        .await
        .expect("start");

    running
        .app()
        .emit(DrainNotice)
        .await
        .expect("Event emit before drain");
    running.shutdown().await.expect("shutdown");

    let emitted = (*outcome.lock().unwrap()).expect("the drain hook ran once");
    assert_eq!(
        emitted,
        Ok(()),
        "drain 期间 Event::emit 必须仍然成立，否则已接纳的工作在收尾前就失去执行面"
    );
    // drain 前发起的 emit 必然执行；drain 期间发起的 emit 是否在停机预算内跑完受调度影响，本用例锁定 emit 准入契约而非调度时机。
    assert!(DRAIN_NOTICE_HITS.load(Ordering::Acquire) >= 1);
}
