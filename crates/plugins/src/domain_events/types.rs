use serde::{Deserialize, Serialize};

/// Outbox 记录状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboxStatus {
    Pending,
    Sent,
    DeadLetter,
}

impl OutboxStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Sent => "sent",
            Self::DeadLetter => "dead_letter",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "sent" => Some(Self::Sent),
            "dead_letter" => Some(Self::DeadLetter),
            _ => None,
        }
    }
}

/// 写入 Outbox 时的可选元数据覆盖项。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutboxMeta {
    pub event_id: Option<String>,
    pub schema_version: Option<u32>,
    pub idempotency_key: Option<String>,
    pub partition_key: Option<String>,
    pub entity_key: Option<String>,
    pub occurred_at_ms: Option<i64>,
    pub source_updated_at_ms: Option<i64>,
    pub max_attempts: Option<u32>,
    pub request_id: Option<String>,
    pub traceparent: Option<String>,
}

/// 待插入的 Outbox 新记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewOutboxRecord {
    pub event_id: String,
    pub source_service: String,
    pub event_name: String,
    pub schema_version: u32,
    pub idempotency_key: String,
    pub partition_key: String,
    pub entity_key: Option<String>,
    pub payload_json: String,
    pub occurred_at_ms: i64,
    pub source_updated_at_ms: i64,
    pub max_attempts: u32,
    pub created_at_ms: i64,
    pub request_id: Option<String>,
    pub traceparent: Option<String>,
}

/// `kxed_domain_outbox` 中的持久化事件记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxRecord {
    #[serde(with = "kxed_utils::id::serde_string")]
    pub id: i64,
    pub event_id: String,
    pub source_service: String,
    pub event_name: String,
    pub schema_version: u32,
    pub idempotency_key: String,
    pub partition_key: String,
    pub entity_key: Option<String>,
    pub payload_json: String,
    pub occurred_at_ms: i64,
    pub source_updated_at_ms: i64,
    pub status: OutboxStatus,
    pub attempts: u32,
    pub max_attempts: u32,
    pub next_attempt_at_ms: i64,
    pub lease_owner: Option<String>,
    pub lease_until_ms: i64,
    pub last_error: Option<String>,
    pub created_at_ms: i64,
    pub sent_at_ms: Option<i64>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub traceparent: Option<String>,
}

impl OutboxRecord {
    /// 返回事件的有效顺序键：`partition_key`（非空）→ `entity_key`（非空）→ `event_id`。
    pub fn ordering_key(&self) -> &str {
        crate::domain_events::store::effective_ordering_key(
            &self.partition_key,
            self.entity_key.as_deref(),
            &self.event_id,
        )
    }

    /// 转换为跨服务传输信封。
    pub fn to_envelope(&self) -> DomainEventEnvelope {
        DomainEventEnvelope {
            event_id: self.event_id.clone(),
            source_service: self.source_service.clone(),
            event_name: self.event_name.clone(),
            schema_version: self.schema_version,
            idempotency_key: self.idempotency_key.clone(),
            partition_key: self.partition_key.clone(),
            entity_key: self.entity_key.clone(),
            payload_json: self.payload_json.clone(),
            occurred_at_ms: self.occurred_at_ms,
            source_updated_at_ms: self.source_updated_at_ms,
            target_consumer_group: None,
            replay: false,
            force_override: false,
            request_id: self.request_id.clone(),
            traceparent: self.traceparent.clone(),
        }
    }
}

/// 跨服务传输与消费端分发使用的统一事件信封。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainEventEnvelope {
    pub event_id: String,
    pub source_service: String,
    pub event_name: String,
    pub schema_version: u32,
    pub idempotency_key: String,
    pub partition_key: String,
    pub entity_key: Option<String>,
    pub payload_json: String,
    pub occurred_at_ms: i64,
    pub source_updated_at_ms: i64,
    #[serde(default)]
    pub target_consumer_group: Option<String>,
    #[serde(default)]
    pub replay: bool,
    #[serde(default)]
    pub force_override: bool,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub traceparent: Option<String>,
}

/// 消费端提取的实体版本裁决键，用于乱序旧包忽略与新包/显式撤销覆盖。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedKey {
    pub entity_key: String,
    pub schema_version: u32,
    pub source_updated_at_ms: i64,
    pub force_override: bool,
}

/// 领域事件消费组处理模式：显式区分逐条处理与按实体取最新状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionMode {
    /// 逐条处理（默认）：仅按 `event_id` 幂等去重，不按 `entity_key` 水位丢弃重试或乱序事件。
    #[default]
    EveryEvent,
    /// 按实体取最新状态：按实体键与 `(schema_version, source_updated_at_ms)` 水位裁决，丢弃严格旧于当前水位的事件。
    LatestPerEntity,
}

impl SubscriptionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EveryEvent => "every_event",
            Self::LatestPerEntity => "latest_per_entity",
        }
    }
}

/// 消费端处理结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxOutcome {
    Processed,
    DuplicateSkipped,
    StaleIgnored,
}

impl InboxOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Processed => "processed",
            Self::DuplicateSkipped => "duplicate_skipped",
            Self::StaleIgnored => "stale_ignored",
        }
    }
}

/// 消费端跳过或丢弃事件的具体原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxSkipReason {
    /// 同一 `(consumer_group, source_service, event_id)` 已在 Inbox 中落账。
    DuplicateEventId,
    /// 处于 `LatestPerEntity` 模式，且事件版本严格旧于当前实体水位。
    StaleEntityWatermark,
}

impl InboxSkipReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DuplicateEventId => "duplicate_event_id",
            Self::StaleEntityWatermark => "stale_entity_watermark",
        }
    }
}

/// 回执中携带的实体水位快照。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatermarkSnapshot {
    pub entity_key: String,
    pub schema_version: u32,
    pub source_updated_at_ms: i64,
}

/// 单次消费组入站分发的完整回执，保留处理模式、丢弃原因与实体水位。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxReceipt {
    pub consumer_group: String,
    pub mode: SubscriptionMode,
    pub outcome: InboxOutcome,
    pub skip_reason: Option<InboxSkipReason>,
    pub entity_key: Option<String>,
    pub watermark: Option<WatermarkSnapshot>,
}

/// 消费端入站分发累计统计快照。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxStatsSnapshot {
    pub processed: u64,
    pub duplicate_skipped: u64,
    pub stale_ignored: u64,
}

#[derive(Default)]
pub(crate) struct InboxStats {
    processed: std::sync::atomic::AtomicU64,
    duplicate_skipped: std::sync::atomic::AtomicU64,
    stale_ignored: std::sync::atomic::AtomicU64,
}

impl InboxStats {
    pub(crate) fn snapshot(&self) -> InboxStatsSnapshot {
        use std::sync::atomic::Ordering;
        InboxStatsSnapshot {
            processed: self.processed.load(Ordering::Relaxed),
            duplicate_skipped: self.duplicate_skipped.load(Ordering::Relaxed),
            stale_ignored: self.stale_ignored.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn record(&self, receipt: &InboxReceipt) {
        use std::sync::atomic::Ordering;
        match receipt.outcome {
            InboxOutcome::Processed => self.processed.fetch_add(1, Ordering::Relaxed),
            InboxOutcome::DuplicateSkipped => {
                self.duplicate_skipped.fetch_add(1, Ordering::Relaxed)
            }
            InboxOutcome::StaleIgnored => self.stale_ignored.fetch_add(1, Ordering::Relaxed),
        };
        let reason = receipt.skip_reason.map_or("none", InboxSkipReason::as_str);
        metrics::counter!(
            "kxed_domain_events_inbox_total",
            "consumer_group" => receipt.consumer_group.clone(),
            "mode" => receipt.mode.as_str(),
            "outcome" => receipt.outcome.as_str(),
            "reason" => reason,
        )
        .increment(1);
        if receipt.outcome == InboxOutcome::StaleIgnored {
            let wm = receipt.watermark.as_ref();
            tracing::info!(
                consumer_group = %receipt.consumer_group,
                mode = receipt.mode.as_str(),
                reason = reason,
                entity_key = receipt.entity_key.as_deref().unwrap_or(""),
                watermark_version = wm.map(|w| w.schema_version),
                watermark_updated_at_ms = wm.map(|w| w.source_updated_at_ms),
                "domain event ignored by entity watermark"
            );
        }
    }
}

/// 实体乱序版本水位记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatermarkRecord {
    pub consumer_group: String,
    pub entity_key: String,
    pub schema_version: u32,
    pub source_updated_at_ms: i64,
    pub updated_at_ms: i64,
}

/// 历史事件重放请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayRequest {
    pub event_name: String,
    pub consumer_group: String,
    #[serde(default)]
    pub from_occurred_at_ms: Option<i64>,
    #[serde(default)]
    pub to_occurred_at_ms: Option<i64>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// 历史事件重放结果摘要。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayReport {
    pub matched: u64,
    pub delivered: u64,
    pub failed: u64,
    pub errors: Vec<String>,
}

/// 单轮 Outbox Relay 推进统计。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayTickReport {
    pub claimed: u64,
    pub sent: u64,
    pub retried: u64,
    pub dead_lettered: u64,
}

/// 单个事件到目标 Mesh 服务与消费组的路由条目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainEventRoute {
    pub consumer_group: String,
    pub target_peer: String,
}
