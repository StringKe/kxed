use crate::seaorm::SqlDialect;
use crate::seaorm::sql::comments::column_comment;

pub(super) const OUTBOX_TABLE_COMMENT: &str =
    "领域事件事务 Outbox：每行是一条待投递或已投递的领域事件，兼作事件历史";
pub(super) const INBOX_TABLE_COMMENT: &str =
    "领域事件消费端 Inbox：每行记录一个消费者已处理或忽略的事件，用于幂等去重";
pub(super) const WATERMARK_TABLE_COMMENT: &str =
    "领域事件消费端版本水位：每行记录消费者组按来源更新时刻裁决后的最高版本";
pub(super) const OUTBOX_EVENT_ID_UQ_COMMENT: &str = "保证事件编号全局唯一，防止重复入队";
pub(super) const INBOX_DEDUP_UQ_COMMENT: &str = "同一消费组对同一来源的同一事件只处理一次";

pub(super) fn outbox_columns(mysql: bool) -> Vec<(&'static str, String, &'static str)> {
    let payload = if mysql { "MEDIUMTEXT" } else { "TEXT" };
    vec![
        ("id", "BIGINT NOT NULL".into(), "雪花主键，事件记录内部身份"),
        (
            "event_id",
            "VARCHAR(128) NOT NULL".into(),
            "事件唯一编号，跨实例幂等与重放用",
        ),
        (
            "source_service",
            "VARCHAR(128) NOT NULL".into(),
            "发布事件的来源服务名",
        ),
        (
            "event_name",
            "VARCHAR(255) NOT NULL".into(),
            "领域事件名称，路由与重放按它匹配",
        ),
        (
            "schema_version",
            "INT NOT NULL DEFAULT 1".into(),
            "事件载荷结构版本号，默认 1",
        ),
        (
            "idempotency_key",
            "VARCHAR(128) NOT NULL".into(),
            "业务幂等键，同一实体下重复写入合并",
        ),
        (
            "partition_key",
            "VARCHAR(128) NOT NULL".into(),
            "分区键，决定消费端并行投递分组",
        ),
        (
            "entity_key",
            "VARCHAR(255) NULL".into(),
            "事件所属实体键，用于消费端乱序水位裁决，NULL 表示不参与裁决",
        ),
        (
            "payload_json",
            format!("{payload} NOT NULL"),
            "事件载荷 JSON，内容符合 schema_version 对应的结构",
        ),
        (
            "occurred_at_ms",
            "BIGINT NOT NULL".into(),
            "事件业务发生时刻，Unix 毫秒 UTC",
        ),
        (
            "source_updated_at_ms",
            "BIGINT NOT NULL".into(),
            "来源实体最近更新时刻，Unix 毫秒 UTC，用于乱序裁决",
        ),
        (
            "status",
            "VARCHAR(32) NOT NULL DEFAULT 'pending'".into(),
            "投递状态，取 pending 待投递 / sent 已投递 / dead_letter 已转死信",
        ),
        (
            "attempts",
            "INT NOT NULL DEFAULT 0".into(),
            "已尝试投递次数",
        ),
        (
            "max_attempts",
            "INT NOT NULL DEFAULT 8".into(),
            "最大投递次数，达到后转入死信",
        ),
        (
            "next_attempt_at_ms",
            "BIGINT NOT NULL DEFAULT 0".into(),
            "下次可投递时刻，Unix 毫秒 UTC，0 表示立即可投递",
        ),
        (
            "lease_owner",
            "VARCHAR(128) NULL".into(),
            "当前租约持有者实例标识，NULL 表示未被领取",
        ),
        (
            "lease_until_ms",
            "BIGINT NOT NULL DEFAULT 0".into(),
            "租约到期时刻，Unix 毫秒 UTC，0 表示无租约",
        ),
        (
            "last_error",
            "VARCHAR(512) NULL".into(),
            "最近一次投递失败原因，NULL 表示尚无失败",
        ),
        (
            "created_at_ms",
            "BIGINT NOT NULL".into(),
            "事件记录创建时刻，Unix 毫秒 UTC",
        ),
        (
            "sent_at_ms",
            "BIGINT NULL".into(),
            "投递成功时刻，Unix 毫秒 UTC，NULL 表示尚未投递成功",
        ),
        (
            "request_id",
            "VARCHAR(128) NULL".into(),
            "触发写入的请求 ID，NULL 表示无请求上下文",
        ),
        (
            "traceparent",
            "VARCHAR(128) NULL".into(),
            "W3C Trace Context 追踪标识，NULL 表示未采集",
        ),
    ]
}

pub(super) fn inbox_columns() -> Vec<(&'static str, String, &'static str)> {
    vec![
        ("id", "BIGINT NOT NULL".into(), "雪花主键，消费记录内部身份"),
        (
            "consumer_group",
            "VARCHAR(128) NOT NULL".into(),
            "消费者组标识",
        ),
        (
            "source_service",
            "VARCHAR(128) NOT NULL".into(),
            "事件来源服务名",
        ),
        (
            "event_id",
            "VARCHAR(128) NOT NULL".into(),
            "已记录的事件唯一编号",
        ),
        ("event_name", "VARCHAR(255) NOT NULL".into(), "事件名称"),
        (
            "status",
            "VARCHAR(32) NOT NULL".into(),
            "消费结果，取 processed 已处理 / duplicate_skipped 重复跳过 / stale_ignored 过期忽略",
        ),
        (
            "processed_at_ms",
            "BIGINT NOT NULL".into(),
            "消费处理时刻，Unix 毫秒 UTC",
        ),
    ]
}

pub(super) fn watermark_columns() -> Vec<(&'static str, String, &'static str)> {
    vec![
        (
            "consumer_group",
            "VARCHAR(128) NOT NULL".into(),
            "消费者组标识",
        ),
        (
            "entity_key",
            "VARCHAR(255) NOT NULL".into(),
            "事件所属实体键",
        ),
        (
            "schema_version",
            "INT NOT NULL".into(),
            "已接受事件的载荷结构版本号",
        ),
        (
            "source_updated_at_ms",
            "BIGINT NOT NULL".into(),
            "已接受事件的最大来源更新时刻，Unix 毫秒 UTC",
        ),
        (
            "updated_at_ms",
            "BIGINT NOT NULL".into(),
            "水位最近更新时刻，Unix 毫秒 UTC",
        ),
    ]
}

pub(super) fn render_columns(
    dialect: SqlDialect,
    columns: &[(&'static str, String, &'static str)],
    primary_key: bool,
) -> String {
    columns
        .iter()
        .map(|(name, definition, comment)| {
            let key = if primary_key && *name == "id" {
                " PRIMARY KEY"
            } else {
                ""
            };
            format!(
                "{name} {definition}{key}{}",
                column_comment(dialect, comment)
            )
        })
        .collect::<Vec<_>>()
        .join(",\n    ")
}
