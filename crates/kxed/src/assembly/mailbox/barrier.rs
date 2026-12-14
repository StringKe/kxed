use super::RuntimeViewState;
use crate::plugin::{PluginResult, PluginStop};
use std::time::Duration;

/// barrier 之后 RuntimeView、Task、Resident 还要 drain，全额吃掉预算会让实体 deactivate 与 resident-placement-watch 被 abort。按总窗口的四分之一预留，floor 保住短窗口下的 1s 下界。
const RESIDUAL_DRAIN_FRACTION: f32 = 0.25;
const RESIDUAL_DRAIN_FLOOR: Duration = Duration::from_secs(1);
/// 单次优雅排空最多等待 3 秒；未能在此窗口内完成的长任务转入 shutdown_for 取消并归还持久租约，避免正常重启干等 9 秒。
const TASK_DRAIN_CAP: Duration = Duration::from_secs(3);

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
    let drain = service
        .drain_for(drain_budget(ctx.remaining(), residual, reserve))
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

fn drain_budget(remaining: Duration, residual: Duration, reserve: Duration) -> Duration {
    remaining
        .saturating_sub(residual.max(reserve))
        .min(TASK_DRAIN_CAP)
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
        let after_drain = window - drain_budget(window, residual, reserve);
        let shutdown = shutdown_budget(after_drain, residual, reserve);
        assert!(shutdown >= settings.control_timeout() + settings.storage_poll_interval());
        assert!(shutdown <= after_drain);
    }
}
