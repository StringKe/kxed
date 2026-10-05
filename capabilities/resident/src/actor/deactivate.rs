use crate::metrics::{OwnerLog, ResidentMetrics};
use crate::{DeactivateReason, Resident};
use kxed_core::catch_handler_panic;
use std::time::Duration;
use tokio::time::timeout;

pub(super) async fn run_deactivate<R: Resident>(
    resident: &mut R,
    reason: DeactivateReason,
    deadline: Duration,
    metrics: &ResidentMetrics,
) {
    let deactivated = {
        let _timer = metrics.start_deactivate();
        timeout(
            deadline,
            catch_handler_panic("resident", async { resident.deactivate(reason).await }),
        )
        .await
    };
    let namespace = R::NAMESPACE;
    match deactivated {
        Ok(Ok(())) => {}
        // panic 的收尾等于没落盘：接管方随后从存储读到的是上一次成功写入的旧
        // 状态。这是生命周期里唯一没有调用方能观察到的失败，必须自己出声。
        Ok(Err(panic)) => {
            metrics.record_deactivate_panic();
            if let Some(suppressed) = metrics.admit_owner_log(namespace, OwnerLog::DeactivatePanic)
            {
                tracing::error!(
                    namespace,
                    location = panic.location.as_deref(),
                    suppressed,
                    "resident deactivate panicked; entity state may not have been persisted"
                );
            }
        }
        Err(_elapsed) => {
            metrics.record_deactivate_forced();
            if let Some(suppressed) = metrics.admit_owner_log(namespace, OwnerLog::DeactivateForced)
            {
                tracing::warn!(
                    namespace,
                    ?reason,
                    suppressed,
                    "resident deactivate exceeded deactivate_timeout and was cancelled; entity state may not have been persisted"
                );
            }
        }
    }
    metrics.record_deactivate(reason);
}
