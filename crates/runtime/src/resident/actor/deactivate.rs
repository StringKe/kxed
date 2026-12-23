use crate::resident::metrics::{OwnerLog, ResidentMetrics};
use crate::resident::{DeactivateReason, Resident, ResidentCtx};
use kxed_core::catch_handler_panic;
use std::time::Duration;
use tokio::time::timeout;

pub(super) async fn run_deactivate<R: Resident>(
    resident: &mut R,
    reason: DeactivateReason,
    ctx: &ResidentCtx,
    deadline: Duration,
    metrics: &ResidentMetrics,
) {
    let deactivated = {
        let _timer = metrics.start_deactivate();
        timeout(
            deadline,
            catch_handler_panic(("resident", R::NAME), async {
                resident.deactivate(reason, ctx).await
            }),
        )
        .await
    };
    let name = R::NAME;
    match deactivated {
        Ok(Ok(())) => {}
        // `deactivate` 发生 panic 时内存状态可能尚未落盘，由宿主侧记录错误日志与指标。
        Ok(Err(panic)) => {
            metrics.record_deactivate_panic();
            if let Some(suppressed) = metrics.admit_owner_log(name, OwnerLog::DeactivatePanic) {
                tracing::error!(
                    resident = name,
                    location = panic.location.as_deref(),
                    suppressed,
                    "resident deactivate panicked; entity state may not have been persisted"
                );
            }
        }
        Err(_elapsed) => {
            metrics.record_deactivate_force();
            if let Some(suppressed) = metrics.admit_owner_log(name, OwnerLog::DeactivateForced) {
                tracing::warn!(
                    resident = name,
                    ?reason,
                    suppressed,
                    "resident deactivate exceeded deactivate_timeout and was cancelled; entity state may not have been persisted"
                );
            }
        }
    }
    metrics.record_deactivate(reason);
}
