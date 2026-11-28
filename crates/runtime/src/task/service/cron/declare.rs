use super::admit::CronTemplateInput;
use super::local_record;
use crate::task::cron::protocol::CronCancelStart;
use crate::task::metrics::CronOccurrenceOutcome;
use crate::task::registry::ErasedRunner;
use crate::task::runtime::{CronLabel, CronRecord};
use crate::task::service::TaskService;
use crate::task::{CronHandle, CronSchedule, CronScheduleError, TaskOptions, TaskSpec};
use bytes::Bytes;
use std::any::TypeId;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

impl TaskService {
    /// 声明一个命名计划时不读运行期状态就能判定的错误：名字长度与 `T` 声明的上限。
    /// `App::cron` 登记时调用它，预检与 `start` 因此给出同一结论；`declare_cron` 入口也先过这一关。
    pub fn check_cron_declaration<T: TaskSpec>(name: &str) -> Result<(), CronScheduleError> {
        if !crate::task::cron::name_fits(name) {
            return Err(CronScheduleError::InvalidName);
        }
        TaskOptions::default().validate_cron_for::<T>()?;
        Ok(())
    }

    /// 声明按名称对账的 Cron 计划：表达式或载荷变化时替换既有同名计划（持久化模式原地原子替换，显式内存模式先发布新计划再取消前序同名计划）。
    pub async fn declare_cron<T: TaskSpec>(
        &self,
        name: &str,
        schedule: CronSchedule,
        task: T,
    ) -> Result<CronHandle<T>, CronScheduleError> {
        self.declare::<T>(name, task, schedule, None).await
    }

    /// `App::cron` 的入口：计划带「由 App 声明」的标记与声明者的代次，[`TaskService::retire_undeclared_app_crons`] 只取消这一类。
    /// 持久模式下同名记录已由更高代次声明时不改写，原样返回它的 handle。
    pub async fn declare_app_cron<T: TaskSpec>(
        &self,
        name: &str,
        schedule: CronSchedule,
        task: T,
        generation: u64,
    ) -> Result<CronHandle<T>, CronScheduleError> {
        if self.inner.durable.get().is_some() && schedule.catches_up_more_than_once_a_minute() {
            tracing::warn!(
                task = T::NAME,
                name,
                expression = schedule.as_str(),
                "this App::cron schedule uses CronMisfire::CatchUp and fires more than once a minute on average, so it replays every missed occurrence after downtime; drop .with_misfire(CronMisfire::CatchUp) unless each occurrence must run"
            );
        }
        self.declare::<T>(name, task, schedule, Some(generation))
            .await
    }

    async fn declare<T: TaskSpec>(
        &self,
        name: &str,
        task: T,
        schedule: CronSchedule,
        managed: Option<u64>,
    ) -> Result<CronHandle<T>, CronScheduleError> {
        Self::check_cron_declaration::<T>(name)?;
        let (options, runner, payload) = self.prepare_cron(&task)?;
        if let Some(durable) = self.inner.durable.get() {
            return self
                .declare_stored::<T>(durable, name, payload, schedule, options, managed)
                .await;
        }
        super::reject_memory_policy(&schedule)?;
        self.declare_labelled::<T>(name, runner, payload, schedule, options)
            .await
    }

    /// 新计划的声明时间戳严格高于本地同名现存计划，确保各节点按 `(declared, id)` 比较得出一致的保留结论。
    async fn declare_labelled<T: TaskSpec>(
        &self,
        name: &str,
        runner: Arc<dyn ErasedRunner>,
        payload: Bytes,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> Result<CronHandle<T>, CronScheduleError> {
        let declared = self
            .namesakes(T::NAME, T::VERSION, name)
            .iter()
            .filter_map(|record| record.label.as_ref())
            .map(|label| label.declared_unix_ms.saturating_add(1))
            .fold(now_unix_ms(), u64::max);
        let inserted = self
            .insert_cron_template(CronTemplateInput {
                kind: T::KEY,
                task: T::NAME,
                version: T::VERSION,
                type_id: TypeId::of::<T>(),
                expression: Arc::from(schedule.normalized()),
                payload,
                runner,
                options,
                incarnation: None,
                label: Some(CronLabel {
                    name: name.to_owned(),
                    declared_unix_ms: declared,
                }),
            })
            .await?;
        let record = local_record(inserted)?;
        self.publish_new_schedule(&record).await?;
        for prior in self.namesakes(T::NAME, T::VERSION, name) {
            if !Arc::ptr_eq(&prior, &record) {
                // 扇出未收齐时前序同名记录已在本机停用，待确认墓碑由后台轮次补发。
                let _ = self.make_cron_handle::<T>(prior).cancel().await;
            }
        }
        Ok(self.make_cron_handle(record))
    }

    fn namesakes(&self, task: &str, version: u32, name: &str) -> Vec<Arc<CronRecord>> {
        self.inner
            .runtime
            .cron
            .active_of(task, version)
            .into_iter()
            .filter(|record| {
                record
                    .label
                    .as_ref()
                    .is_some_and(|label| label.name == name)
            })
            .collect()
    }

    /// 接收新的命名计划后仅保留 `(declared, id)` 最大的记录，其余同名记录在本地停用并写入 `Pending` 墓碑交由后台扇出取消。
    pub(in crate::task::service) fn retire_older_namesakes(&self, record: &Arc<CronRecord>) {
        let Some(label) = &record.label else {
            return;
        };
        let namesakes = self.namesakes(record.task, record.version, &label.name);
        let newest = namesakes.iter().max_by_key(|candidate| {
            let declared = candidate.label.as_ref().map(|label| label.declared_unix_ms);
            (declared, candidate.id)
        });
        let Some(newest) = newest.cloned() else {
            return;
        };
        let shared = &self.inner.runtime;
        for older in namesakes
            .iter()
            .filter(|older| !Arc::ptr_eq(older, &newest))
        {
            let start = shared.cron.begin_cancel(older, &shared.metrics);
            if let CronCancelStart::Pending {
                killed_live: true, ..
            } = start
            {
                shared
                    .metrics
                    .record_occurrence(CronOccurrenceOutcome::Cancelled);
            }
        }
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}
