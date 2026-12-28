use super::RuntimeViewState;
use crate::plugin::{PluginResult, PluginStop};
use std::time::Duration;

/// barrier 之后 RuntimeView、Task、Resident 还要 drain，barrier 用完全部预算会让实体 deactivate 与 resident-placement-watch 被 abort。
/// 按总窗口的四分之一预留，floor 保住短窗口下的 1s 下界。
const RESIDUAL_DRAIN_FRACTION: f32 = 0.25;
const RESIDUAL_DRAIN_FLOOR: Duration = Duration::from_secs(1);

// SPEC 13.3-13.5 要求 Task barrier 先于本机 route admission 关闭，而 MailboxPlugin 在依赖图上必然排在 TaskPlugin 之后、逆拓扑 drain 里必然排在它之前，顺序只能由 Mailbox 在关闭路由前主动驱动一次 barrier 来满足。
pub(super) async fn run_task_barrier(ctx: &PluginStop) -> PluginResult {
    let Ok(view) = ctx.require_state::<RuntimeViewState>() else {
        return Ok(());
    };
    let Some(service) = view
        .runtime
        .plugin_state
        .get::<kxed_runtime::task::TaskService>()
    else {
        return Ok(());
    };
    let residual = residual(ctx);
    let reserve = service.shutdown_reserve(ctx.remaining());
    // 摘流与排空共用同一份时间预算，抵扣自停机摘流起已过去的时间，保留独立的取消与租约归还清理预算。
    let drain_cap = service.remaining_drain_cap(view.runtime.limits.shutdown.task_drain);
    let drain = service
        .drain_for(drain_budget(ctx.remaining(), residual, reserve, drain_cap))
        .await;
    // custom plugin 的 managed service 会在后续 drain 中停止，Task 必须先完成取消与 join。
    let shutdown = service
        .shutdown_for(shutdown_budget(ctx.remaining(), residual, reserve))
        .await;
    let drain = match drain {
        Ok(()) => Ok(()),
        Err(kxed_runtime::task::TaskControlError::Timeout) => {
            tracing::warn!(
                target: "kxed::mailbox",
                "task drain window elapsed; remaining in-flight tasks were cancelled and leases released cleanly"
            );
            Ok(())
        }
        Err(error) => Err(error),
    };
    let shutdown = match shutdown {
        Ok(()) => Ok(()),
        Err(kxed_runtime::task::TaskControlError::Timeout) => {
            tracing::warn!(
                target: "kxed::mailbox",
                "task shutdown window elapsed after abort and lease cleanup; continuing shutdown"
            );
            Ok(())
        }
        Err(error) => Err(error),
    };
    match (drain, shutdown) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(format!("Task drain failed: {error}").into()),
        (Ok(()), Err(error)) => Err(format!("Task cleanup failed: {error}").into()),
        (Err(drain), Err(shutdown)) => {
            Err(format!("Task drain failed: {drain}; cleanup failed: {shutdown}").into())
        }
    }
}

pub(super) fn residual(ctx: &PluginStop) -> Duration {
    ctx.slice(RESIDUAL_DRAIN_FRACTION, RESIDUAL_DRAIN_FLOOR)
}

fn drain_budget(
    remaining: Duration,
    residual: Duration,
    reserve: Duration,
    drain_cap: Duration,
) -> Duration {
    remaining
        .saturating_sub(residual.max(reserve))
        .min(drain_cap)
}

fn shutdown_budget(remaining: Duration, residual: Duration, reserve: Duration) -> Duration {
    remaining
        .saturating_sub(residual / 2)
        .max(reserve.min(remaining))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_runtime::task::TaskService;
    use kxed_runtime::task::TaskSettings;

    #[test]
    fn a_timed_out_drain_still_leaves_shutdown_the_task_reserve() {
        let mut settings = TaskSettings::default();
        settings.control_timeout = Some(Duration::from_secs(3));
        let window = Duration::from_secs(12);
        let residual = window / 4;
        let reserve = TaskService::shutdown_reserve_for(&settings, window);
        let after_drain = window - drain_budget(window, residual, reserve, Duration::from_secs(3));
        let shutdown = shutdown_budget(after_drain, residual, reserve);
        assert!(shutdown >= settings.control_timeout() + settings.storage_poll_interval());
        assert!(shutdown <= after_drain);
    }

    #[test]
    fn custom_task_drain_cap_scales_up_but_preserves_residual_and_reserve() {
        let mut settings = TaskSettings::default();
        settings.control_timeout = Some(Duration::from_secs(3));
        let window = Duration::from_secs(60);
        let residual = window / 4;
        let reserve = TaskService::shutdown_reserve_for(&settings, window);
        assert_eq!(
            drain_budget(window, residual, reserve, Duration::from_secs(20)),
            Duration::from_secs(20)
        );
        // 超过可用余量时仍为后续插件与租约归还保留安全预算。
        let capped = drain_budget(window, residual, reserve, Duration::from_secs(300));
        assert_eq!(capped, window - residual.max(reserve));
        assert_eq!(
            drain_budget(window, residual, reserve, Duration::ZERO),
            Duration::ZERO
        );
    }
}
