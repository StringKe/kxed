use super::column::AuditLogExtraColumn;
use crate::fly::panel::ViewerTimezone;
use crate::sdui::temporal::normalize_temporal_value;
use crate::sdui::{ComponentFuture, TimestampUnit};
use std::collections::{BTreeSet, HashMap};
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

/// 变更明细里按键名格式化值的回调；返回 `None` 时值照原样显示。
type ChangeValueFormatter = Arc<dyn Fn(&serde_json::Value) -> Option<String> + Send + Sync>;

/// 渲染时才读展示时区，所以同一个登记在不同查看者面前各按各的时区显示。
fn format_instant(value: &serde_json::Value) -> Option<String> {
    let iso = normalize_temporal_value(Some(value), "", TimestampUnit::Auto);
    ViewerTimezone::current().format_iso(&iso).ok()
}

/// 审计日志业务展示登记：声明实体/动作展示名、变更明细的键名与值格式、按页批量操作者与记录标识解析器，以及从 `changes` 载荷抽取的列表扩展列。
/// 列表与详情只展示解析后的名称；原始机器值留在详情页的变更 JSON 与筛选里。
#[derive(Clone, Default)]
pub struct AuditLogPresenter {
    entity_labels: HashMap<String, String>,
    change_key_labels: HashMap<String, String>,
    change_value_formats: HashMap<String, ChangeValueFormatter>,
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
            .field(
                "change_value_format_keys",
                &self.change_value_formats.keys().collect::<BTreeSet<_>>(),
            )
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
    /// 任意层级同名的键都会改用登记的名称。同一对象里展示名冲突的键保留原名，直到所有键各不相同。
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

    /// 登记详情页「变更明细」里某个键的值格式化回调，按原始键名匹配（不是展示名），任意层级同名的键都生效。
    /// 回调返回 `None` 时值照原样显示；同一个键再次登记会覆盖旧回调。
    /// 例如 `.change_value_format("enabled", |v| Some(if v.as_bool()? { "是" } else { "否" }.to_owned()))`。
    #[must_use]
    pub fn change_value_format<F>(mut self, key: impl Into<String>, format: F) -> Self
    where
        F: Fn(&serde_json::Value) -> Option<String> + Send + Sync + 'static,
    {
        self.change_value_formats
            .insert(key.into(), Arc::new(format));
        self
    }

    /// 声明变更明细里这些键的值是时刻，按查看者的展示时区渲染成 `YYYY-MM-DD HH:mm:ss`，与列表的时间列同一口径。
    /// 接受 RFC 3339 字符串与 Unix 秒、毫秒整数（绝对值不小于 `1e11` 按毫秒）；解析不了的值照原样显示。
    /// 例如 `.change_instant_keys(["sso_revoked_before"])`。
    #[must_use]
    pub fn change_instant_keys<K: Into<String>>(
        mut self,
        keys: impl IntoIterator<Item = K>,
    ) -> Self {
        for key in keys {
            self = self.change_value_format(key, format_instant);
        }
        self
    }

    /// 把变更载荷里登记过的键名换成展示名、登记过格式的值换成格式化文本，供详情页的变更明细使用。
    pub fn relabel_changes(&self, changes: &serde_json::Value) -> serde_json::Value {
        use serde_json::Value;
        if self.change_key_labels.is_empty() && self.change_value_formats.is_empty() {
            return changes.clone();
        }
        match changes {
            Value::Object(map) => {
                let mut owners = HashMap::with_capacity(map.len());
                for key in map.keys() {
                    let name = self.change_key_labels.get(key).unwrap_or(key);
                    owners
                        .entry(name)
                        .and_modify(|owner| *owner = None)
                        .or_insert(Some(key));
                }
                for key in map.keys() {
                    let name = self.change_key_labels.get(key).unwrap_or(key);
                    if owners[name].is_none() {
                        let mut reserved = key;
                        while let Some(other) = owners.get_mut(reserved).and_then(Option::take) {
                            reserved = other;
                        }
                    }
                }
                Value::Object(
                    map.iter()
                        .map(|(key, value)| {
                            let name = self.change_key_labels.get(key).unwrap_or(key);
                            let shown = if owners[name].is_some() { name } else { key };
                            let formatted = self
                                .change_value_formats
                                .get(key)
                                .and_then(|format| format(value))
                                .map(Value::String);
                            (
                                shown.clone(),
                                formatted.unwrap_or_else(|| self.relabel_changes(value)),
                            )
                        })
                        .collect(),
                )
            }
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
