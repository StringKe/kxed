use crate::task::cron::protocol::CronInsert;
use crate::task::cron::schedule_id::{derive_labelled_schedule_id, derive_schedule_id_parts};
use crate::task::cron::CronScheduleId;
use crate::task::registry::ErasedRunner;
use crate::task::runtime::{
    announce_new_schedule, initial_occurrence, CronAdmitReply, CronAdmitRequest, CronLabel,
    CronRecord, NewCronRecord,
};
use crate::task::service::TaskService;
use crate::task::{
    CronSchedule, CronScheduleError, TaskOptions, TaskSubmitError, TriggerError,
    MAX_REMOTE_ENCODED_BYTES,
};
use bytes::Bytes;
use std::any::TypeId;
use std::sync::Arc;
use tokio::time::Instant;

/// 本地落地一条 cron 模板的输入参数，由业务调用与网络入站帧共用同一插入路径。
pub(in crate::task::service) struct CronTemplateInput {
    pub kind: u64,
    pub task: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    pub expression: Arc<str>,
    pub payload: Bytes,
    pub runner: Arc<dyn ErasedRunner>,
    pub options: TaskOptions,
    /// `None` 表示本机发起，代次由本地高水位推导；`Some` 是来帧带的代次。
    pub incarnation: Option<u64>,
    pub label: Option<CronLabel>,
}

/// 发布轮次上限：连续撞上更高代次取消时交回调用方重试，避免与对端无界竞态。
const MAX_PUBLISH_ROUNDS: usize = 3;

impl TaskService {
    /// 落地一条 cron 模板，代次比较与插入在 `CronRuntime::insert` 的同一把锁内完成。
    pub(in crate::task::service) async fn insert_cron_template(
        &self,
        input: CronTemplateInput,
    ) -> Result<CronInsert, CronScheduleError> {
        // 先按内容派生的 id 查重，命中同代或更低代次的 active record 时直接幂等返回，不额外申请配额。
        let id = schedule_id_of(&input);
        let existing = self
            .inner
            .runtime
            .cron
            .get(id)
            .filter(|record| record.is_active());
        if let Some(existing) = existing {
            if input
                .incarnation
                .is_none_or(|incoming| incoming <= existing.incarnation())
            {
                return Ok(CronInsert::Present(existing));
            }
        }
        let compiled = CronSchedule::parse_normalized(input.expression.clone())
            .map_err(CronScheduleError::InvalidSchedule)?
            .compiled();
        let (next_system, next_due) = initial_occurrence(&compiled).ok_or(
            CronScheduleError::InvalidSchedule(TriggerError::CronNoFuture),
        )?;
        let deadline = crate::task::runtime::deadline_after(self.inner.settings.admission_timeout);
        let (slot, payload_lease) = crate::task::runtime::run_before_deadline(
            Some(deadline),
            self.inner
                .runtime
                .cron
                .acquire_schedule(input.payload.len()),
        )
        .await
        .map_err(|_| CronScheduleError::AdmissionTimeout)?
        .ok_or(CronScheduleError::TooLarge)?;
        let admission = self
            .inner
            .runtime
            .admission
            .read()
            .unwrap_or_else(|error| error.into_inner());
        self.check_cron_admission()?;
        if Instant::now() >= deadline {
            return Err(CronScheduleError::AdmissionTimeout);
        }
        let inserted = self.inner.runtime.cron.insert(NewCronRecord {
            id,
            kind: input.kind,
            task: input.task,
            version: input.version,
            type_id: input.type_id,
            expression: input.expression,
            label: input.label,
            schedule: compiled,
            next_system,
            next_due,
            payload: input.payload,
            runner: input.runner,
            options: input.options,
            slot,
            payload_lease,
            incarnation: input.incarnation,
        });
        self.inner.runtime.notify.notify_one();
        drop(admission);
        Ok(inserted)
    }

    /// 发布本机发起的 schedule：对端持有更高代次则采纳，遇到取消代次则递增重发；本机无调度资格且无对端接纳时返回 `NoScheduler`。
    pub(in crate::task::service) async fn publish_new_schedule(
        &self,
        record: &Arc<CronRecord>,
    ) -> Result<(), CronScheduleError> {
        if record.is_published() {
            return Ok(());
        }
        for _ in 0..MAX_PUBLISH_ROUNDS {
            let Some(snapshot) = self.inner.runtime.cron.template_snapshot_of(record) else {
                record.mark_published();
                return Ok(());
            };
            let incarnation = snapshot.incarnation;
            let request = CronAdmitRequest::from_snapshot(&snapshot);
            let replies = announce_new_schedule(
                &self.inner.runtime,
                &request,
                self.inner.settings.control_timeout(),
            )
            .await;
            let cancelled = CronAdmitReply::max_cancelled(&replies);
            let present = CronAdmitReply::max_present(&replies);
            if let Some(present) =
                present.filter(|found| *found > incarnation && *found >= cancelled.unwrap_or(0))
            {
                record.adopt_incarnation(present);
                record.mark_published();
                return Ok(());
            }
            if let Some(cancelled) = cancelled.filter(|found| *found >= incarnation) {
                // 对端报告的取消代次已到 u64 上限时没有可跳到的新代次，按发布失败收口。
                let Some(next) = cancelled.checked_add(1) else {
                    break;
                };
                record.adopt_incarnation(next);
                continue;
            }
            if present.is_none() && !self.inner.settings.scheduling_enabled {
                let _ = self.inner.runtime.cron.cancel(record);
                return Err(CronScheduleError::NoScheduler);
            }
            record.mark_published();
            return Ok(());
        }
        let _ = self.inner.runtime.cron.cancel(record);
        Err(CronScheduleError::AdmissionTimeout)
    }

    /// `KIND_TASK_CRON_ADMIT` 的接收端：按本地注册表 fail-closed 校验声明，再按内容派生 id 与来帧代次落库。重复宣告因此不会消耗第二个 schedule slot。
    pub async fn accept_cron_admit(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        let request: CronAdmitRequest = crate::task::codec::decode_bounded(&wire)
            .map_err(|_| TaskSubmitError::Serialization)?;
        let reply = self.admit_cron_template(request).await;
        crate::task::codec::encode_bounded(&reply, MAX_REMOTE_ENCODED_BYTES)
            .map_err(|_| TaskSubmitError::Serialization)
    }

    async fn admit_cron_template(&self, request: CronAdmitRequest) -> CronAdmitReply {
        let Some(input) = self.cron_template_from_wire(&request) else {
            return CronAdmitReply::Rejected;
        };
        // 探针只报告本地已知代次而不落地记录，防止刚恢复的进程把已取消的 schedule 重新种回集群。
        if request.probe {
            return self
                .inner
                .runtime
                .cron
                .probe(schedule_id_of(&input), request.incarnation);
        }
        match self.insert_cron_template(input).await {
            Ok(CronInsert::Fresh(record)) => {
                self.retire_older_namesakes(&record);
                CronAdmitReply::Accepted
            }
            Ok(CronInsert::Present(record)) => CronAdmitReply::Present(record.incarnation()),
            Ok(CronInsert::Cancelled(incarnation)) => CronAdmitReply::Cancelled(incarnation),
            Err(_) => CronAdmitReply::Rejected,
        }
    }

    /// 按接收侧本地注册表提供 `TypeId` 与容量上限，声明不匹配时直接拒绝。
    fn cron_template_from_wire(&self, request: &CronAdmitRequest) -> Option<CronTemplateInput> {
        let target =
            self.inner
                .registry
                .cron_target(request.kind, &request.task, request.version)?;
        if request.payload.len() > target.max_input_bytes
            || request.payload.len() > self.inner.settings.scheduled_bytes
        {
            return None;
        }
        let schedule = CronSchedule::parse_normalized(request.expression.as_str()).ok()?;
        if schedule.normalized() != request.expression {
            return None;
        }
        let options = wire_options(request, target.max_result_bytes)?;
        if request
            .label
            .as_ref()
            .is_some_and(|label| !crate::task::cron::name_fits(&label.name))
        {
            return None;
        }
        Some(CronTemplateInput {
            kind: request.kind,
            task: target.name,
            version: request.version,
            type_id: target.type_id,
            expression: Arc::from(schedule.normalized()),
            payload: request.payload.clone(),
            runner: target.runner,
            options,
            incarnation: Some(request.incarnation),
            label: request.label.clone(),
        })
    }
}

fn schedule_id_of(input: &CronTemplateInput) -> CronScheduleId {
    let content = derive_schedule_id_parts(
        input.task,
        input.version,
        &input.expression,
        &input.payload,
        &input.options,
    );
    match &input.label {
        Some(label) => derive_labelled_schedule_id(content, &label.name),
        None => content,
    }
}

fn wire_options(request: &CronAdmitRequest, max_result_bytes: usize) -> Option<TaskOptions> {
    let limit = request.max_encoded_result_bytes as usize;
    if limit > max_result_bytes {
        return None;
    }
    let mut options = TaskOptions::default().with_max_result(limit);
    options.validate().ok()?;
    if let Some(timeout) = request.timeout {
        options = options.with_timeout(timeout);
    }
    options = options.with_retry(request.retry);
    if let Some(key) = request.idempotency_key.clone() {
        options = options.with_idempotency_key(key);
    }
    if let Some(affinity) = request.affinity.clone() {
        options = options.with_affinity(affinity);
    }
    options.validate_cron_wire().ok()?;
    Some(options)
}
