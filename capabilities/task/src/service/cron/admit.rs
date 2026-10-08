use crate::cron::identity::{derive_labelled_schedule_id, derive_schedule_id_parts};
use crate::cron::protocol::CronInsert;
use crate::cron::CronScheduleId;
use crate::registry::ErasedRunner;
use crate::runtime::{
    announce_new_schedule, initial_occurrence, CronAdmitReply, CronAdmitRequest, CronLabel,
    CronRecord, NewCronRecord,
};
use crate::service::TaskService;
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
pub(in crate::service) struct CronTemplateInput {
    pub kind: u64,
    pub identity: &'static str,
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

/// 发布轮次上限。每一轮都撞上更高代次的取消说明集群正在反复重建同一条
/// schedule，继续加代次只是和对端赛跑，不如把重试交回调用方。
const MAX_PUBLISH_ROUNDS: usize = 3;

impl TaskService {
    /// 落地一条 cron 模板。代次比较与插入在 `CronRuntime::insert` 的同一个锁
    /// 区间内完成，调用方据返回的三种结局决定回什么应答。
    pub(in crate::service) async fn insert_cron_template(
        &self,
        input: CronTemplateInput,
    ) -> Result<CronInsert, CronScheduleError> {
        // id 只由 (identity, VERSION, normalized 表达式, payload, options) 与可选的名字派生，
        // 在 acquire_schedule 之前就完全可得，因此去重检查提前到这里：命中同代
        // 或更低代次的 active record 直接幂等返回，不消耗第二个 slot 或 lease。
        let id = schedule_id_of(&input);
        let existing = self
            .inner
            .runtime
            .cron
            .lookup(id)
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
        let inserted = self.inner.runtime.cron.insert(NewCronRecord {
            id,
            kind: input.kind,
            identity: input.identity,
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

    /// 本机发起的 record 完成一次扇出前都要发布，上次发布被中途丢弃时由同内容重试补发。
    /// 集群可能已在更高代次上持有同一份内容（采纳它），也可能取消过这个代次（跳到取消之后
    /// 重发）；本机没有调度资格且无人接纳时这条 schedule 不可能有 owner，必须 fail-closed。
    pub(in crate::service) async fn publish_new_schedule(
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
                self.inner.settings.control_deadline(),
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

    /// `KIND_TASK_CRON_ADMIT` 的接收端：按本地注册表 fail-closed 校验声明，
    /// 再按内容派生 id 与来帧代次落库。重复宣告因此不会消耗第二个 schedule slot。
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
        // 探针只报告本地知道的代次，绝不落地：resume fence 拿它重新确认自己的
        // 认知，落地的话一个刚恢复的进程会把已取消的 schedule 种回集群。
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
        let schedule = CronSchedule::parse_normalized(request.expression.as_str()).ok()?;
        if schedule.normalized() != request.expression {
            return None;
        }
        let options = wire_options(request, target.max_result_bytes)?;
        if request
            .label
            .as_ref()
            .is_some_and(|label| !crate::cron::name_fits(&label.name))
        {
            return None;
        }
        Some(CronTemplateInput {
            kind: request.kind,
            identity: target.identity,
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
        input.identity,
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
