use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{ComponentFuture, SortDirection};
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

/// 按页批量把审计日志的 `(entity, subject_id)` 解析为可读展示名的异步回调。
pub type AuditSubjectBatchResolver = Arc<
    dyn Fn(Vec<(String, String)>) -> ComponentFuture<'static, HashMap<(String, String), String>>
        + Send
        + Sync,
>;

/// 审计日志业务展示登记：声明业务实体类型的展示名（如 `"Employee" -> "员工"`）与按页批量记录标识解析器
/// （如 `("Employee", "Employee::\"5\"") -> "张三"`、`("Group", "Group::\"media_ops\"") -> "媒体运营组"`）。
/// 列表与详情展示解析后的名称，悬停 `tooltip` 始终保留原始机器值。
#[derive(Clone, Default)]
pub struct AuditLogPresenter {
    entity_labels: HashMap<String, String>,
    action_labels: HashMap<String, String>,
    subject_resolver: Option<AuditSubjectBatchResolver>,
}

impl std::fmt::Debug for AuditLogPresenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditLogPresenter")
            .field("entity_labels", &self.entity_labels)
            .field("action_labels", &self.action_labels)
            .field("has_subject_resolver", &self.subject_resolver.is_some())
            .finish()
    }
}

impl AuditLogPresenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记单个实体类型的展示名（优先于内置默认映射）。
    #[must_use]
    pub fn entity_label(mut self, entity: impl Into<String>, label: impl Into<String>) -> Self {
        self.entity_labels.insert(entity.into(), label.into());
        self
    }

    /// 批量登记实体类型的展示名。
    #[must_use]
    pub fn entity_labels<K, V>(mut self, labels: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        for (entity, label) in labels {
            self.entity_labels.insert(entity.into(), label.into());
        }
        self
    }

    /// 登记单个业务审计动作的展示名（优先于内置默认映射，悬停仍保留原始值）。
    #[must_use]
    pub fn action_label(mut self, action: impl Into<String>, label: impl Into<String>) -> Self {
        self.action_labels.insert(action.into(), label.into());
        self
    }

    /// 批量登记业务审计动作的展示名。
    #[must_use]
    pub fn action_labels<K, V>(mut self, labels: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        for (action, label) in labels {
            self.action_labels.insert(action.into(), label.into());
        }
        self
    }

    /// 登记按页批量解析 `(entity, subject_id) -> 展示名` 的异步解析器。
    /// 每次翻页仅调用一次，传入本页去重后的 `(entity, subject_id)` 列表；未命中的条目自动回退原值。
    #[must_use]
    pub fn with_subject_resolver<F, Fut>(mut self, resolver: F) -> Self
    where
        F: Fn(Vec<(String, String)>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = HashMap<(String, String), String>> + Send + 'static,
    {
        self.subject_resolver = Some(Arc::new(move |pairs| Box::pin(resolver(pairs))));
        self
    }

    pub fn entity_display(&self, entity: &str) -> Option<&str> {
        self.entity_labels.get(entity).map(String::as_str)
    }

    pub(super) fn entities_labelled(
        &self,
        matches: impl Fn(&str) -> bool,
    ) -> impl Iterator<Item = &str> {
        self.entity_labels
            .iter()
            .filter(move |(_, label)| matches(label))
            .map(|(entity, _)| entity.as_str())
    }

    pub fn action_display(&self, action: &str) -> Option<&str> {
        self.action_labels.get(action).map(String::as_str)
    }

    pub async fn resolve_subjects(
        &self,
        pairs: Vec<(String, String)>,
    ) -> HashMap<(String, String), String> {
        let Some(resolver) = &self.subject_resolver else {
            return HashMap::new();
        };
        if pairs.is_empty() {
            return HashMap::new();
        }
        resolver(pairs).await
    }
}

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

/// 审计日志列表筛选条件：按类型（`entity` / `record` / `auth` / `authz_change` / `authz_decision` / `denied`）、对象、对象标识、操作者精确匹配，
/// 按 `created_at` 半开区间筛选，支持 `exclude_kinds` 排除高频判定记录（例如默认隐藏 `authz_decision`，不改数据库全量落库）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditLogFilter {
    pub kind: Option<String>,
    pub exclude_kinds: Vec<String>,
    /// 命中其中任一对象；空表示不限。一个展示名可能对应多个原始名，例如内置的「用户」对应 `user` 与 `kxed_users`。
    pub entities: Vec<String>,
    pub subject_id: Option<String>,
    /// 命中其中任一操作者；空表示不限。由 [`AuditActorMatch::candidates`] 从筛选框文字得出。
    pub actors: Vec<AuditActorMatch>,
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

    /// 按指定列与游标读取审计日志；默认委托 [`Self::entries`]，自定义实现无需改动即可兼容。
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
