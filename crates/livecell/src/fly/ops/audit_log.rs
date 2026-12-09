use crate::fly::ResourceError;
use crate::sdui::ComponentFuture;
use serde_json::Value;

/// `kxed_audit_log` 表的一行只读摘要。
/// 实体变更行的 `changes` 形状为 `{"before": {..}, "after": {..}, "redacted": [..]}`，敏感列仅在 `redacted` 中列出列名而不落明文；业务审计行与认证事件行为写入时的 payload。
#[derive(Clone, Debug, PartialEq)]
pub struct AuditLogRecord {
    pub id: i64,
    pub kind: String,
    pub entity: String,
    pub subject_id: String,
    pub tenant_id: Option<String>,
    pub action: String,
    pub changes: Value,
    pub actor_type: String,
    pub actor_id: Option<String>,
    /// RFC 3339 UTC 时间字符串，表格与详情按 viewer 时区展示。
    pub created_at: String,
}

/// 审计日志列表筛选条件：按类型（`entity` / `record` / `auth` / `authz_change` / `authz_decision`）、对象、操作者标识精确匹配，
/// 支持 `exclude_kinds` 排除高频判定记录（例如默认隐藏 `authz_decision`，不改数据库全量落库）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditLogFilter {
    pub kind: Option<String>,
    pub exclude_kinds: Vec<String>,
    pub entity: Option<String>,
    pub actor_id: Option<String>,
}

/// 操作审计日志的只读查询面，直接读取框架已有的 `kxed_audit_log` 表，不另建重复审计表。
/// 开启 `livecell-fly-seaorm` 时由 `FlyAccountPlugin::seaorm` 自动将 `Arc<dyn AuditLogSource>` 注入 `AppState`；自定义宿主也可自行提供实现。
pub trait AuditLogSource: Send + Sync + 'static {
    /// 新的在前（按 `id DESC`）。`before` 为 `None` 时从最新一条开始，之后传上一页最后一条的 `id`；至多返回 `limit` 条。
    fn entries(
        &self,
        filter: &AuditLogFilter,
        before: Option<i64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<AuditLogRecord>, ResourceError>>;

    /// 不存在时返回 `None`。
    fn entry(&self, id: i64) -> ComponentFuture<'_, Result<Option<AuditLogRecord>, ResourceError>>;
}
