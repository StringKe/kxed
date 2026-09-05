use super::cron_identity::derive_schedule_id_parts;
use super::TaskService;
use crate::registry::ErasedRunner;
use crate::runtime::{
    announce_new_schedule, initial_occurrence, CronAdmitReply, CronAdmitRequest, CronRecord,
    NewCronRecord,
};
use crate::{
    CronSchedule, CronScheduleError, TaskOptions, TaskSubmitError, TriggerError,
    MAX_REMOTE_ENCODED_BYTES,
};
use bytes::Bytes;
use std::any::TypeId;
use std::sync::Arc;
use tokio::time::Instant;

/// 本地落地一条 cron 模板需要的全部事实。业务入口从 `T` 推导它，
/// wire 入口从 `CronAdmitRequest` 加本地注册表推导它，之后共用同一条插入路径。
pub(super) struct CronTemplateInput {
    pub kind: u16,
    pub identity: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    pub expression: Arc<str>,
    pub payload: Bytes,
    pub runner: Arc<dyn ErasedRunner>,
    pub options: TaskOptions,
}

impl TaskService {
    /// 返回值的 `bool` 表示这次调用是否真的新建了 record：幂等命中既有 schedule
    /// 时为 `false`，调用方据此决定要不要走扇出与 fail-closed 判定。
    pub(super) async fn insert_cron_template(
        &self,
        input: CronTemplateInput,
    ) -> Result<(Arc<CronRecord>, bool), CronScheduleError> {
        // id 只由 (identity, VERSION, normalized 表达式, payload, options) 派生，
        // 在 acquire_schedule 之前就完全可得，因此去重检查提前到这里：命中 active
        // record 直接幂等返回，不消耗第二个 schedule slot 或 payload lease。
        let id = derive_schedule_id_parts(
            input.identity,
            input.version,
            &input.expression,
            &input.payload,
            &input.options,
        );
        if let Some(existing) = self.inner.runtime.cron.lookup(id) {
            if existing.is_active() {
                return Ok((existing, false));
            }
            // 命中的是已 cancel、仅为 result TTL 保留的 record：腾出 id 槽位，
            // 走下面与「未命中」相同的正常插入路径。
            self.inner.runtime.cron.remove_stale(&existing);
        }
        let compiled = CronSchedule::parse(input.expression.clone())
            .map_err(CronScheduleError::InvalidSchedule)?
            .compiled();
        let (next_system, next_due) = initial_occurrence(&compiled).ok_or(
            CronScheduleError::InvalidSchedule(TriggerError::CronNoFuture),
        )?;
        let deadline = crate::runtime::deadline_after(self.inner.settings.admission_deadline);
        let (slot, payload_lease) = crate::runtime::run_before_deadline(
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
        let (record, fresh) = self.inner.runtime.cron.insert(NewCronRecord {
            id,
            kind: input.kind,
            identity: input.identity,
            version: input.version,
            type_id: input.type_id,
            expression: input.expression,
            schedule: compiled,
            next_system,
            next_due,
            payload: input.payload,
            runner: input.runner,
            options: input.options,
            slot,
            payload_lease,
        });
        self.inner.runtime.notify.notify_one();
        drop(admission);
        Ok((record, fresh))
    }

    /// 新建成功后立刻向全部 scheduling 资格成员扇出一次模板。本进程没有
    /// scheduling 资格时，一个成员都没接纳就说明这条 schedule 在集群里没有
    /// 任何可能的 owner，必须 fail-closed，而不是返回一个永不触发的 handle。
    pub(super) async fn publish_new_schedule(
        &self,
        record: &Arc<CronRecord>,
        fresh: bool,
    ) -> Result<(), CronScheduleError> {
        if !fresh {
            return Ok(());
        }
        let Some(snapshot) = self.inner.runtime.cron.template_snapshot_of(record) else {
            return Ok(());
        };
        let request = CronAdmitRequest::from_snapshot(&snapshot);
        let accepted = announce_new_schedule(
            &self.inner.runtime,
            &request,
            self.inner.settings.control_deadline,
        )
        .await;
        if accepted == 0 && !self.inner.settings.scheduling_enabled {
            self.inner.runtime.cron.cancel(record);
            return Err(CronScheduleError::NoScheduler);
        }
        Ok(())
    }

    /// `KIND_TASK_CRON_ADMIT` 的接收端：按本地注册表 fail-closed 校验声明，
    /// 再按内容派生 id 幂等落库。重复宣告因此不会消耗第二个 schedule slot。
    pub async fn accept_cron_admit(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        let request: CronAdmitRequest = crate::codec::decode_optional_tail(&wire)
            .map_err(|_| TaskSubmitError::Serialization)?;
        let reply = self.admit_cron_template(request).await;
        crate::codec::encode_bounded(&reply, MAX_REMOTE_ENCODED_BYTES)
            .map_err(|_| TaskSubmitError::Serialization)
    }

    async fn admit_cron_template(&self, request: CronAdmitRequest) -> CronAdmitReply {
        let Some(input) = self.cron_template_from_wire(&request) else {
            return CronAdmitReply::Rejected;
        };
        match self.insert_cron_template(input).await {
            Ok((_, true)) => CronAdmitReply::Accepted,
            Ok((_, false)) => CronAdmitReply::AlreadyPresent,
            Err(_) => CronAdmitReply::Rejected,
        }
    }

    /// wire 上只有 kind、identity 与 VERSION；TypeId 与两个上限必须由接收侧
    /// 自己的注册表提供，声明不一致时直接拒绝，不去猜对端的 schema。
    fn cron_template_from_wire(&self, request: &CronAdmitRequest) -> Option<CronTemplateInput> {
        let target =
            self.inner
                .registry
                .cron_target(request.kind, &request.identity, request.version)?;
        if request.payload.len() > target.max_input_bytes
            || request.payload.len() > self.inner.settings.scheduled_bytes
        {
            return None;
        }
        let schedule = CronSchedule::parse(request.expression.as_str()).ok()?;
        if schedule.normalized() != request.expression {
            return None;
        }
        let options = wire_options(request, target.max_result_bytes)?;
        Some(CronTemplateInput {
            kind: request.kind,
            identity: target.identity,
            version: request.version,
            type_id: target.type_id,
            expression: Arc::from(schedule.normalized()),
            payload: request.payload.clone(),
            runner: target.runner,
            options,
        })
    }
}

fn wire_options(request: &CronAdmitRequest, max_result_bytes: usize) -> Option<TaskOptions> {
    let limit = request.max_encoded_result_bytes as usize;
    if limit > max_result_bytes {
        return None;
    }
    let mut options = TaskOptions::new(limit).ok()?;
    if let Some(timeout) = request.timeout {
        options = options.with_timeout(timeout).ok()?;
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
