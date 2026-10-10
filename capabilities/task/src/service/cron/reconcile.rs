use crate::durable::cron::template::Template;
use crate::service::TaskService;
use crate::storage::{CronList, TaskStoreError};
use crate::{CronControlError, CronReconcileError, CronScheduleId, MAX_CRON_SCHEDULE_PAGE};

impl TaskService {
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
