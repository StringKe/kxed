use crate::plugin::api::HookFuture;
use crate::plugin::trace::{hook_failed, hook_finished, hook_started};
use crate::plugin::{PluginError, PluginPhase, PluginResult};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant};

/// 超时后先取消 stop token，再给这段宽限：观察取消的 hook 来得及返回，卡死的 hook 不会拖住整个停机窗口。
const MAX_GRACE: Duration = Duration::from_millis(250);

pub(super) struct HookOutcome {
    pub(super) result: PluginResult,
    pub(super) abandoned: bool,
}

fn grace(budget: Duration) -> Duration {
    MAX_GRACE.min(budget / 10)
}

pub(super) async fn bounded_hook<'a>(
    deadline: Instant,
    plugin: &'static str,
    phase: PluginPhase,
    cancel: impl FnOnce(),
    factory: impl FnOnce() -> HookFuture<'a>,
) -> HookOutcome {
    let timeout = deadline.saturating_duration_since(Instant::now());
    hook_started(plugin, phase);
    let hook = crate::plugin::trace::run_hook(plugin, phase, factory);
    tokio::pin!(hook);
    let guarded = AssertUnwindSafe(async {
        tokio::select! {
            biased;
            result = &mut hook => return Some(result),
            _ = tokio::time::sleep_until(deadline.into()) => {}
        }
        cancel();
        tokio::select! {
            biased;
            result = &mut hook => Some(result),
            _ = tokio::time::sleep(grace(timeout)) => None,
        }
    })
    .catch_unwind()
    .await;
    match guarded {
        Ok(Some(result)) => {
            hook_finished(plugin, phase, &result);
            HookOutcome {
                result: result.map_err(|source| PluginError::lifecycle(plugin, phase, source)),
                abandoned: false,
            }
        }
        Ok(None) => {
            let error = PluginError::LifecycleTimeout {
                plugin,
                phase,
                timeout,
            };
            tracing::warn!(
                plugin,
                phase = %phase,
                "plugin lifecycle hook ignored its stop token past the deadline and was dropped; shutdown reports it through abandoned()"
            );
            hook_failed(plugin, phase, &error);
            HookOutcome {
                result: Err(error),
                abandoned: true,
            }
        }
        Err(_) => HookOutcome {
            result: Err(panicked(plugin, phase)),
            abandoned: false,
        },
    }
}

pub(super) async fn completion_barrier_hook<'a>(
    plugin: &'static str,
    phase: PluginPhase,
    factory: impl FnOnce() -> HookFuture<'a>,
) -> HookOutcome {
    hook_started(plugin, phase);
    let guarded = AssertUnwindSafe(crate::plugin::trace::run_hook(plugin, phase, factory))
        .catch_unwind()
        .await;
    let result = match guarded {
        Ok(result) => {
            hook_finished(plugin, phase, &result);
            result.map_err(|source| PluginError::lifecycle(plugin, phase, source))
        }
        Err(_) => Err(panicked(plugin, phase)),
    };
    HookOutcome {
        result,
        abandoned: false,
    }
}

fn panicked(plugin: &'static str, phase: PluginPhase) -> PluginError {
    let source = PluginError::message("plugin lifecycle hook panicked");
    hook_failed(plugin, phase, &source);
    PluginError::lifecycle(plugin, phase, source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grace_is_a_tenth_of_the_budget_capped_at_250ms() {
        assert_eq!(grace(Duration::from_secs(12)), MAX_GRACE);
        assert_eq!(grace(Duration::from_millis(500)), Duration::from_millis(50));
        assert_eq!(grace(Duration::ZERO), Duration::ZERO);
    }
}
