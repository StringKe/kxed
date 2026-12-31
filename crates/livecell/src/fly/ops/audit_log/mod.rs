//! 操作审计日志只读数据契约、筛选/排序结构与展示登记（[`AuditLogPresenter`]）。

mod change_labels;
mod change_mask;
mod change_view;
mod column;
mod presenter;

pub use change_view::{AuditChangeView, audit_change_view};
pub use column::{AuditExtraColumnExtractor, AuditExtraColumnKind, AuditLogExtraColumn};
pub use presenter::{
    AuditActionLabelResolver, AuditActorBatchResolver, AuditLogPresenter, AuditSubjectBatchResolver,
};

use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{ComponentFuture, SortDirection};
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

/// 审计日志列表筛选条件：按类型（`entity` / `record` / `auth` / `authz_change` / `authz_decision` / `denied`）、动作、对象、对象标识、操作者、请求编号精确匹配，另有搜索框文字 `search`，
/// 按 `created_at` 半开区间筛选，支持 `exclude_kinds` 排除高频判定记录（例如默认隐藏 `authz_decision`，不改数据库全量落库）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditLogFilter {
    pub kind: Option<String>,
    pub exclude_kinds: Vec<String>,
    /// 命中其中任一对象；空表示不限。一个展示名可能对应多个原始名，例如内置的「用户」对应 `user` 与 `kxed_users`。
    pub entities: Vec<String>,
    pub subject_id: Option<String>,
    /// 命中其中任一动作（`action` 原始值）；空表示不限。
    pub actions: Vec<String>,
    /// 工具条搜索框文字：对象名（表名）包含它，或 `subject_id` 与它完全相等；`%`、`_` 按字面匹配。
    /// 记录显示名由 [`AuditLogPresenter`] 在渲染时解析、不在库里，所以不参与搜索。
    pub search: Option<String>,
    /// 命中其中任一操作者；空表示不限。由 [`AuditActorMatch::candidates`] 从筛选框文字得出。
    pub actors: Vec<AuditActorMatch>,
    /// 按 `changes.request_id` 精确筛选；为空表示不限。
    pub request_id: Option<String>,
    /// `created_at` 的 RFC 3339 UTC 下界（含），与 [`AuditLogRecord::created_at`] 同形。
    pub created_from: Option<String>,
    /// `created_at` 的 RFC 3339 UTC 上界（不含）。
    pub created_to: Option<String>,
}

/// 操作者筛选的一个候选：`actor_type` 为 `None` 时只按 `actor_id` 匹配。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditActorMatch {
    pub actor_type: Option<String>,
    pub actor_id: String,
}

impl AuditActorMatch {
    /// 表格把操作者显示成 `类型:id`，而类型可带 `::`、id 也可能含 `:`，单看文字分不清，所以整串当 id 给一个候选，
    /// 再在每个左边是合法 actor 类型的单冒号处切一次，裸 id 与表格上的写法都能命中。
    pub fn candidates(text: &str) -> Vec<Self> {
        let text = text.trim();
        if text.is_empty() {
            return Vec::new();
        }
        let bytes = text.as_bytes();
        let typed = (0..bytes.len()).filter(|&at| {
            bytes[at] == b':'
                && at > 0
                && bytes[at - 1] != b':'
                && bytes.get(at + 1).is_some_and(|&next| next != b':')
                && kxed_core::auth::is_valid_entity_type(&text[..at])
        });
        std::iter::once(Self {
            actor_type: None,
            actor_id: text.to_owned(),
        })
        .chain(typed.map(|at| Self {
            actor_type: Some(text[..at].to_owned()),
            actor_id: text[at + 1..].to_owned(),
        }))
        .collect()
    }
}

/// 审计日志允许排序的列，均对应表上的联合索引或主键索引。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditLogSortColumn {
    CreatedAt,
    Id,
}

/// 审计日志列表排序方式；缺省按 `created_at DESC`（带 `id DESC` tie-breaker）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditLogSort {
    pub column: AuditLogSortColumn,
    pub direction: SortDirection,
}

impl AuditLogSort {
    pub const fn new(column: AuditLogSortColumn, direction: SortDirection) -> Self {
        Self { column, direction }
    }
}

impl Default for AuditLogSort {
    fn default() -> Self {
        Self {
            column: AuditLogSortColumn::CreatedAt,
            direction: SortDirection::Descending,
        }
    }
}

/// 操作审计日志的只读查询面，直接读取框架已有的 `kxed_audit_log` 表，不另建重复审计表。
/// 开启 `livecell-fly-seaorm` 时由 `FlyAccountPlugin::seaorm` 与 `FlyAccountPlugin::stateless_spoke` 自动将 `Arc<dyn AuditLogSource>` 注入 `AppState`；自定义宿主也可自行提供实现。
pub trait AuditLogSource: Send + Sync + 'static {
    /// 新的在前（按 `id DESC`）。`before` 为 `None` 时从最新一条开始，之后传上一页最后一条的 `id`；至多返回 `limit` 条。
    fn entries(
        &self,
        filter: &AuditLogFilter,
        before: Option<i64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<AuditLogRecord>, ResourceError>>;

    /// 按指定列与游标读取审计日志；默认实现忽略排序参数，取游标里的 id 委托 [`Self::entries`]。
    fn entries_sorted<'a>(
        &'a self,
        filter: &'a AuditLogFilter,
        _sort: Option<AuditLogSort>,
        cursor: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<Vec<AuditLogRecord>, ResourceError>> {
        let before = match cursor {
            None => Ok(None),
            Some(raw) => raw
                .rsplit_once('|')
                .map_or(raw, |(_, id)| id)
                .parse::<i64>()
                .map(Some)
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid)),
        };
        Box::pin(async move {
            let before = before?;
            self.entries(filter, before, limit).await
        })
    }

    /// 不存在时返回 `None`。
    fn entry(&self, id: i64) -> ComponentFuture<'_, Result<Option<AuditLogRecord>, ResourceError>>;
}
