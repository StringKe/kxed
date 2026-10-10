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

/// custom plugin 在逆拓扑 drain 里排在 EventPlugin 之前，所以它的 drain hook 正处在
/// 「不再接纳外部新工作、但已接纳工作必须跑完」的窗口里。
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
    // drain 之前那次 emit 的 handler 一定跑过；drain 期间那次是否来得及执行取决于停机预算，
    // 本用例锁定的是 emit 的准入结果而不是 handler 的调度时机。
    assert!(DRAIN_NOTICE_HITS.load(Ordering::Acquire) >= 1);
}
