//! 统一结构化心跳与轻量受管周期心跳循环：绑定 [`PluginStopToken`] 与 [`BackgroundDrain`]，
//! 统一输出带 `service`（默认取 `app.slug`）、`heartbeat`、`status = "info"` 与消息 `"heartbeat"` 的日志。

use super::{BackgroundDrain, PluginStopToken};
use crate::crypto::AppConfig;
use crate::AppCtx;
use std::future::Future;
use std::time::Duration;

/// 周期心跳辅助写出的结构化日志 target。
pub const HEARTBEAT_LOG_TARGET: &str = "kxed::heartbeat";

/// 单轮周期心跳执行结论：决定本轮是否写出结构化心跳日志。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartbeatOutcome {
    /// 本轮健康完成，允许写出结构化 `heartbeat` 日志。
    Healthy,
    /// 本轮发生部分降级或被主动抑制，不写心跳日志以触发外部断档告警。
    Suppress,
}

/// 解析当前应用用于结构化心跳的 `service` 标识：依次取 `app.slug`、`app.name` 派生 slug，均未配置时回退 `"kxed"`。
pub fn resolve_heartbeat_service(ctx: &AppCtx) -> String {
    ctx.config::<AppConfig>()
        .ok()
        .and_then(|config| config.effective_slug())
        .unwrap_or_else(|| "kxed".to_owned())
}

/// 写出一条与监控断档规则对齐的结构化心跳 INFO 日志。
pub fn emit_heartbeat(service: &str, heartbeat: &str) {
    tracing::info!(
        target: HEARTBEAT_LOG_TARGET,
        service = service,
        heartbeat = heartbeat,
        status = "info",
        "heartbeat"
    );
}

/// 按当前应用的 `app.slug` 写出一条结构化心跳 INFO 日志。
pub fn emit_app_heartbeat(ctx: &AppCtx, heartbeat: &str) {
    let service = resolve_heartbeat_service(ctx);
    emit_heartbeat(&service, heartbeat);
}

/// 轻量受管周期心跳循环：自动响应进程停机（[`PluginStopToken`]）与管理端口预排空暂停/恢复（[`BackgroundDrain`]）。
#[derive(Clone, Debug)]
pub struct HeartbeatLoop {
    service: String,
    heartbeat: String,
    interval: Duration,
    initial_delay: Duration,
}

impl HeartbeatLoop {
    /// 以显式服务名、心跳 slug 与轮询间隔构造周期心跳循环。
    pub fn new(
        service: impl Into<String>,
        heartbeat: impl Into<String>,
        interval: Duration,
    ) -> Self {
        Self {
            service: service.into(),
            heartbeat: heartbeat.into(),
            interval: interval.max(Duration::from_millis(1)),
            initial_delay: Duration::ZERO,
        }
    }

    /// 以 `AppCtx` 的 `app.slug`、心跳 slug 与轮询间隔构造周期心跳循环。
    pub fn for_app(ctx: &AppCtx, heartbeat: impl Into<String>, interval: Duration) -> Self {
        Self::new(resolve_heartbeat_service(ctx), heartbeat, interval)
    }

    /// 设置首次执行前的启动延迟（期间仍响应停机信号）。
    #[must_use]
    pub fn with_initial_delay(mut self, delay: Duration) -> Self {
        self.initial_delay = delay;
        self
    }

    /// 返回当前心跳循环使用的 `service` 标识。
    pub fn service(&self) -> &str {
        &self.service
    }

    /// 返回当前心跳循环绑定的心跳 slug。
    pub fn heartbeat(&self) -> &str {
        &self.heartbeat
    }

    /// 运行周期循环直到 `stop` 取消：每轮持有 [`BackgroundBatchGuard`](super::BackgroundBatchGuard)，
    /// 遇 `POST /drain/tasks` 自动暂停等待恢复，仅在 `tick` 返回 [`HeartbeatOutcome::Healthy`] 时输出结构化心跳日志。
    pub async fn run<F, Fut>(self, stop: PluginStopToken, drain: BackgroundDrain, mut tick: F)
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = HeartbeatOutcome>,
    {
        if !self.initial_delay.is_zero() {
            tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                _ = tokio::time::sleep(self.initial_delay) => {}
            }
        }
        loop {
            if stop.is_cancelled() {
                return;
            }
            let Some(guard) = drain.try_enter_batch() else {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => return,
                    _ = drain.wait_resumed() => continue,
                }
            };
            let outcome = tick().await;
            drop(guard);
            if outcome == HeartbeatOutcome::Healthy && !stop.is_cancelled() {
                emit_heartbeat(&self.service, &self.heartbeat);
            }
            tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                _ = tokio::time::sleep(self.interval) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        resolve_heartbeat_service, BackgroundDrain, HeartbeatLoop, HeartbeatOutcome,
        HEARTBEAT_LOG_TARGET,
    };
    use crate::plugin::{AppState, PluginStopSignal};
    use crate::{AppCtx, ConfigLoader};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::mpsc;
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    #[derive(Default)]
    struct FieldCollector(BTreeMap<String, String>);

    impl Visit for FieldCollector {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0.insert(
                field.name().to_owned(),
                format!("{value:?}").trim_matches('"').to_owned(),
            );
        }

        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.insert(field.name().to_owned(), value.to_owned());
        }
    }

    #[derive(Clone, Default)]
    struct HeartbeatCapture {
        events: Arc<Mutex<Vec<BTreeMap<String, String>>>>,
    }

    impl Subscriber for HeartbeatCapture {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.target() == HEARTBEAT_LOG_TARGET
        }

        fn new_span(&self, _span: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _span: &Id, _values: &Record<'_>) {}
        fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

        fn event(&self, event: &Event<'_>) {
            if event.metadata().target() != HEARTBEAT_LOG_TARGET {
                return;
            }
            let mut collector = FieldCollector::default();
            event.record(&mut collector);
            self.events.lock().expect("lock events").push(collector.0);
        }

        fn enter(&self, _span: &Id) {}
        fn exit(&self, _span: &Id) {}
    }

    #[test]
    fn resolve_heartbeat_service_uses_app_slug_or_falls_back_to_kxed() {
        let repo = ConfigLoader::testing()
            .with_override("app.slug", "gw_tg")
            .unwrap()
            .load()
            .unwrap();
        let state = AppState::default();
        state.insert("test", repo).unwrap();
        let ctx = AppCtx::new(state);
        assert_eq!(resolve_heartbeat_service(&ctx), "gw_tg");

        let named_repo = ConfigLoader::testing()
            .with_override("app.name", "GW Billing")
            .unwrap()
            .load()
            .unwrap();
        let named_state = AppState::default();
        named_state.insert("test", named_repo).unwrap();
        let named_ctx = AppCtx::new(named_state);
        assert_eq!(resolve_heartbeat_service(&named_ctx), "gw_billing");

        let empty_ctx = AppCtx::new(AppState::default());
        assert_eq!(resolve_heartbeat_service(&empty_ctx), "kxed");
    }

    #[tokio::test]
    async fn heartbeat_loop_respects_outcome_drain_pause_resume_and_stop() {
        let capture = HeartbeatCapture::default();
        let _guard = tracing::subscriber::set_default(capture.clone());

        let (stop_signal, stop_token) = PluginStopSignal::new();
        let drain = BackgroundDrain::new();
        let (tx, mut rx) = mpsc::unbounded_channel();

        // 启动前先预排空：循环必须暂停而不触发首轮 tick。
        drain.begin_drain();

        let drain_for_loop = drain.clone();
        let mut round = 0usize;
        let handle = tokio::spawn(async move {
            HeartbeatLoop::new("gw-tg", "outbox-dispatch", Duration::from_millis(1))
                .run(stop_token, drain_for_loop.clone(), || {
                    round += 1;
                    let current = round;
                    let in_flight = drain_for_loop.in_flight();
                    let tx = tx.clone();
                    async move {
                        let _ = tx.send((current, in_flight));
                        if current == 2 {
                            HeartbeatOutcome::Suppress
                        } else {
                            HeartbeatOutcome::Healthy
                        }
                    }
                })
                .await;
        });

        tokio::task::yield_now().await;
        assert!(rx.try_recv().is_err(), "paused loop must not tick");

        // 解除预排空：第 1 轮 Healthy（写心跳）、第 2 轮 Suppress（不写）、第 3 轮 Healthy（写心跳）。
        assert!(drain.cancel_drain());
        assert_eq!(rx.recv().await, Some((1, 1)));
        assert_eq!(rx.recv().await, Some((2, 1)));
        assert_eq!(rx.recv().await, Some((3, 1)));
        assert_eq!(rx.recv().await, Some((4, 1)));

        stop_signal.cancel();
        handle.await.expect("loop exits cleanly");
        assert_eq!(drain.in_flight(), 0);

        let events = capture.events.lock().expect("lock events");
        assert!(events.len() == 2 || events.len() == 3, "{events:?}");
        for ev in events.iter() {
            assert_eq!(ev.get("service").map(String::as_str), Some("gw-tg"));
            assert_eq!(
                ev.get("heartbeat").map(String::as_str),
                Some("outbox-dispatch")
            );
            assert_eq!(ev.get("status").map(String::as_str), Some("info"));
            assert_eq!(ev.get("message").map(String::as_str), Some("heartbeat"));
        }
    }

    #[test]
    fn emit_heartbeat_records_service_slug_status_and_message() {
        let capture = HeartbeatCapture::default();
        tracing::subscriber::with_default(capture.clone(), || {
            super::emit_heartbeat("gw-analytics", "ingest-flush");
        });
        let events = capture.events.lock().expect("lock events");
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].get("service").map(String::as_str),
            Some("gw-analytics")
        );
        assert_eq!(
            events[0].get("heartbeat").map(String::as_str),
            Some("ingest-flush")
        );
        assert_eq!(events[0].get("status").map(String::as_str), Some("info"));
        assert_eq!(
            events[0].get("message").map(String::as_str),
            Some("heartbeat")
        );
    }
}
