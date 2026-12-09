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
