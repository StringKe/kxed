use super::column::AuditLogExtraColumn;
use crate::sdui::ComponentFuture;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

/// 按页批量把审计日志的 `(entity, subject_id)` 解析为可读展示名的异步回调。
pub type AuditSubjectBatchResolver = Arc<
    dyn Fn(Vec<(String, String)>) -> ComponentFuture<'static, HashMap<(String, String), String>>
        + Send
        + Sync,
>;

/// 按页批量把审计日志的 `(actor_type, actor_id)` 解析为可读展示名的异步回调（用于 `stateless_spoke` 等无本地账户管理面模式）。
pub type AuditActorBatchResolver = Arc<
    dyn Fn(Vec<(String, String)>) -> ComponentFuture<'static, HashMap<(String, String), String>>
        + Send
        + Sync,
>;

/// 按 `(entity, action)` 动态解析业务审计动作展示名的同步回调。
pub type AuditActionLabelResolver = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

/// 审计日志业务展示登记：声明实体/动作展示名、变更明细的键名、按页批量操作者与记录标识解析器，以及从 `changes` 载荷抽取的列表扩展列。
/// 列表与详情只展示解析后的名称；原始机器值留在详情页的变更 JSON 与筛选里。
#[derive(Clone, Default)]
pub struct AuditLogPresenter {
    entity_labels: HashMap<String, String>,
    change_key_labels: HashMap<String, String>,
    action_labels: HashMap<String, String>,
    entity_action_labels: HashMap<(String, String), String>,
    action_label_resolver: Option<AuditActionLabelResolver>,
    subject_resolver: Option<AuditSubjectBatchResolver>,
    actor_resolver: Option<AuditActorBatchResolver>,
    extra_columns: Vec<AuditLogExtraColumn>,
}

impl std::fmt::Debug for AuditLogPresenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditLogPresenter")
            .field("entity_labels", &self.entity_labels)
            .field("change_key_labels", &self.change_key_labels)
            .field("action_labels", &self.action_labels)
            .field("entity_action_labels", &self.entity_action_labels)
            .field(
                "has_action_label_resolver",
                &self.action_label_resolver.is_some(),
            )
            .field("has_subject_resolver", &self.subject_resolver.is_some())
            .field("has_actor_resolver", &self.actor_resolver.is_some())
            .field("extra_columns", &self.extra_columns)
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

    /// 批量登记详情页「变更明细」里的键名，例如 `("change_kind", "变更类型")`。
    /// 任意层级同名的键都会改用登记的名称；没登记的键照原样显示。
    #[must_use]
    pub fn change_key_labels<K, V>(mut self, labels: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        for (key, label) in labels {
            self.change_key_labels.insert(key.into(), label.into());
        }
        self
    }

    /// 把变更载荷里登记过的键名换成展示名，供详情页的变更明细使用；值不变。
    pub fn relabel_changes(&self, changes: &serde_json::Value) -> serde_json::Value {
        use serde_json::Value;
        match changes {
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, value)| {
                        let shown = self.change_key_labels.get(key).unwrap_or(key);
                        (shown.clone(), self.relabel_changes(value))
                    })
                    .collect(),
            ),
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| self.relabel_changes(item))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// 登记单个业务审计动作的展示名（优先于内置默认映射）。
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

    /// 按 `(entity, action)` 二元组登记动作展示名（优先于仅按 `action` 登记的通用映射）。
    #[must_use]
    pub fn action_label_for(
        mut self,
        entity: impl Into<String>,
        action: impl Into<String>,
        label: impl Into<String>,
    ) -> Self {
        self.entity_action_labels
            .insert((entity.into(), action.into()), label.into());
        self
    }

    /// 批量按 `(entity, action)` 登记动作展示名。
    #[must_use]
    pub fn action_labels_for<E, A, L>(mut self, labels: impl IntoIterator<Item = (E, A, L)>) -> Self
    where
        E: Into<String>,
        A: Into<String>,
        L: Into<String>,
    {
        for (entity, action, label) in labels {
            self.entity_action_labels
                .insert((entity.into(), action.into()), label.into());
        }
        self
    }

    /// 登记按 `(entity, action)` 动态解析动作展示名的回调；返回 `None` 时回退到通用 `action_label` 与内置文案。
    #[must_use]
    pub fn with_action_label_resolver<F>(mut self, resolver: F) -> Self
    where
        F: Fn(&str, &str) -> Option<String> + Send + Sync + 'static,
    {
        self.action_label_resolver = Some(Arc::new(resolver));
        self
    }

    /// 登记按页批量解析 `(entity, subject_id) -> 展示名` 的异步解析器。
    #[must_use]
    pub fn with_subject_resolver<F, Fut>(mut self, resolver: F) -> Self
    where
        F: Fn(Vec<(String, String)>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = HashMap<(String, String), String>> + Send + 'static,
    {
        self.subject_resolver = Some(Arc::new(move |pairs| Box::pin(resolver(pairs))));
        self
    }

    /// 登记按页批量解析 `(actor_type, actor_id) -> 展示名` 的异步解析器（如 `stateless_spoke` 按员工 ID 批量查姓名）。
    /// 每次翻页仅调用一次，未命中的条目自动回退本地账户表或原始值，悬停仍保留原始值。
    #[must_use]
    pub fn with_actor_resolver<F, Fut>(mut self, resolver: F) -> Self
    where
        F: Fn(Vec<(String, String)>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = HashMap<(String, String), String>> + Send + 'static,
    {
        self.actor_resolver = Some(Arc::new(move |pairs| Box::pin(resolver(pairs))));
        self
    }

    /// 追加一条从 `changes` 载荷抽取并展示在审计日志列表中的扩展列。
    #[must_use]
    pub fn with_extra_column(mut self, column: AuditLogExtraColumn) -> Self {
        self.extra_columns.push(column);
        self
    }

    pub fn extra_columns(&self) -> &[AuditLogExtraColumn] {
        &self.extra_columns
    }

    pub fn entity_display(&self, entity: &str) -> Option<&str> {
        self.entity_labels.get(entity).map(String::as_str)
    }

    pub(crate) fn entities_labelled(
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

    /// 按 `(entity, action)` 解析动作展示名：依次查精确映射、动态解析器、通用 `action_labels`。
    pub fn action_display_for(&self, entity: &str, action: &str) -> Option<String> {
        if let Some(label) = self
            .entity_action_labels
            .get(&(entity.to_owned(), action.to_owned()))
        {
            return Some(label.clone());
        }
        if let Some(resolver) = &self.action_label_resolver {
            if let Some(label) = resolver(entity, action).filter(|text| !text.is_empty()) {
                return Some(label);
            }
        }
        self.action_labels.get(action).cloned()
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

    pub async fn resolve_actors(
        &self,
        pairs: Vec<(String, String)>,
    ) -> HashMap<(String, String), String> {
        let Some(resolver) = &self.actor_resolver else {
            return HashMap::new();
        };
        if pairs.is_empty() {
            return HashMap::new();
        }
        resolver(pairs).await
    }
}
