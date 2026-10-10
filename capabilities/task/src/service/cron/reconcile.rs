use crate::durable::cron::template::Template;
use crate::service::TaskService;
use crate::storage::{CronList, TaskStoreError};
use crate::{CronControlError, CronReconcileError, CronScheduleId, MAX_CRON_SCHEDULE_PAGE};
use std::sync::Arc;

const RECONCILE_ATTEMPTS: u32 = 3;

impl TaskService {
    /// `App::cron` 启动对账：瞬时存储错误按退避重试，仍失败时计入 `kxed_task_cron_reconcile_failure_total` 并写 warn，
    /// 再在后台每隔 `storage_lease_duration` 对账一次，直到成功或 drain；启动只等第一轮。取消幂等，重试不会多取消。
    #[doc(hidden)]
    pub async fn reconcile_app_crons(
        &self,
        declared: Vec<(&'static str, &'static str)>,
        generation: u64,
    ) {
        if !self.reconcile_round(&declared, generation).await {
            return;
        }
        let service = Arc::downgrade(&self.inner);
        let stop = self.inner.runtime.drain_started.clone();
        let interval = self.inner.settings.storage_lease_duration;
        // 登记在 remote_tasks 里，shutdown 关闭存储前中止它并等它结束。
        let _ = self.inner.runtime.remote_tasks.spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => return,
                    () = tokio::time::sleep(interval) => {}
                }
                let Some(inner) = service.upgrade() else {
                    return;
                };
                if !(TaskService { inner })
                    .reconcile_round(&declared, generation)
                    .await
                {
                    return;
                }
            }
        });
    }

    /// 返回是否还要在后台重试：只有瞬时错误在有界重试后仍失败时为真。
    async fn reconcile_round(&self, declared: &[(&str, &str)], generation: u64) -> bool {
        let stop = self.inner.runtime.drain_started.clone();
        let mut backoff = self.inner.settings.storage_retry_backoff();
        let mut attempt = 1;
        loop {
            let failure = match self.retire_undeclared_app_crons(declared, generation).await {
                Ok(retired) => {
                    report_retired(&retired, generation);
                    return false;
                }
                Err(failure) => failure,
            };
            report_retired(&failure.retired, generation);
            let transient = match failure.error {
                CronControlError::Storage(TaskStoreError::CronCommitUnknown(_)) => true,
                CronControlError::Storage(error) => error.is_transient(),
                _ => false,
            };
            if transient && attempt < RECONCILE_ATTEMPTS {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => return false,
                    () = tokio::time::sleep(backoff) => {}
                }
                backoff = backoff.saturating_mul(2);
                attempt += 1;
                continue;
            }
            // drain 或 shutdown 打断的这一轮不算对账失败。
            if stop.is_cancelled() {
                return false;
            }
            self.inner.runtime.metrics.record_cron_reconcile_failure();
            if transient {
                tracing::warn!(
                    error = %failure.error,
                    attempts = attempt,
                    generation,
                    "App::cron reconciliation failed on a transient storage error; the remaining undeclared schedules keep firing until a background retry, run every tasks.storage.lease_duration, succeeds"
                );
            } else {
                tracing::warn!(
                    error = %failure.error,
                    generation,
                    "App::cron reconciliation failed; the remaining undeclared schedules keep firing until the next start"
                );
            }
            return transient;
        }
    }

    /// `App::cron` 的启动对账：取消 `App::cron` 建过、这次启动不再声明、且声明代次不高于 `generation` 的命名计划，返回取消掉的 id。
    /// `declared` 是 `(Task identity, 计划名)`；运行期 `declare_cron` 与 `schedule_cron` 建的计划不带 App 标记，不受影响。
    /// 只在具备 scheduling 资格的持久模式进程上执行。逐页读、逐页取消，不累积整份列表；显式内存模式不对账，见 SPEC 第 7.5 节。
    pub async fn retire_undeclared_app_crons(
        &self,
        declared: &[(&str, &str)],
        generation: u64,
    ) -> Result<Vec<CronScheduleId>, CronReconcileError> {
        let mut retired = Vec::new();
        match self.retire_into(declared, generation, &mut retired).await {
            Ok(()) => Ok(retired),
            Err(error) => Err(CronReconcileError { retired, error }),
        }
    }

    async fn retire_into(
        &self,
        declared: &[(&str, &str)],
        generation: u64,
        retired: &mut Vec<CronScheduleId>,
    ) -> Result<(), CronControlError> {
        let Some(durable) = self.inner.durable.get() else {
            return Ok(());
        };
        if !self.inner.settings.scheduling_enabled {
            return Ok(());
        }
        let deadline = self.inner.settings.control_deadline();
        let unavailable = |_| CronControlError::Storage(TaskStoreError::Unavailable);
        for task_type in self.inner.registry.stored_declarations(None) {
            let mut after = None;
            loop {
                let request = CronList {
                    task_type: task_type.clone(),
                    after,
                    limit: MAX_CRON_SCHEDULE_PAGE,
                };
                let page = tokio::time::timeout(deadline, durable.store.list_cron(request))
                    .await
                    .map_err(unavailable)?
                    .map_err(CronControlError::Storage)?;
                for record in &page {
                    // 解不开的模板按损坏跳过，与扫描者的处理一致，不在启动时把它当成可取消的计划。
                    let Ok(template) = Template::decode(&record.admission.input) else {
                        continue;
                    };
                    let undeclared = template.is_managed()
                        && template.declared_generation() <= generation
                        && template.name().is_some_and(|name| {
                            !declared.iter().any(|(identity, declared_name)| {
                                *identity == task_type.identity && *declared_name == name
                            })
                        });
                    if !undeclared {
                        continue;
                    }
                    let id = record.admission.id;
                    let cancel = durable.store.cancel_cron(
                        id,
                        record.incarnation,
                        self.inner.settings.result_ttl,
                        kxed_core::audit::current_actor(),
                    );
                    let cancelled = tokio::time::timeout(deadline, cancel)
                        .await
                        .map_err(|_| {
                            CronControlError::Storage(TaskStoreError::CronCommitUnknown(id))
                        })?
                        .map_err(CronControlError::Storage)?;
                    if cancelled {
                        self.inner.runtime.metrics.record_cron_reconcile_retired();
                        retired.push(id);
                    }
                }
                if page.len() < MAX_CRON_SCHEDULE_PAGE {
                    break;
                }
                after = page.last().map(|record| record.admission.id);
            }
        }
        Ok(())
    }
}

/// 取消会停掉业务计划，即使是发布删掉计划的预期结果也要醒目。
fn report_retired(retired: &[CronScheduleId], generation: u64) {
    if retired.is_empty() {
        return;
    }
    let ids: Vec<String> = retired.iter().map(ToString::to_string).collect();
    tracing::warn!(
        schedules = %ids.join(","),
        generation,
        "cancelled Cron schedules no longer declared by App::cron in this build; if a newer build still declares them, this process runs with a tasks.cron.generation override at or above that build's generation: remove the override and restart a process of the newer build"
    );
}
