//! [`AuditLogPresenter`] 的变更明细部分：键名展示名、值格式化回调，以及按登记改写变更载荷。

use super::presenter::AuditLogPresenter;
use crate::fly::panel::ViewerTimezone;
use crate::sdui::TimestampUnit;
use crate::sdui::temporal::normalize_temporal_value;
use std::collections::HashMap;
use std::sync::Arc;

/// 变更明细里按键名格式化值的回调；返回 `None` 时值照原样显示。
pub(super) type ChangeValueFormatter =
    Arc<dyn Fn(&serde_json::Value) -> Option<String> + Send + Sync>;

/// 按 `(entity, 字段路径, 值)` 格式化的回调。
pub(super) type ChangeValueResolver =
    Arc<dyn Fn(&str, &str, &serde_json::Value) -> Option<String> + Send + Sync>;

/// 渲染时才读展示时区，所以同一个登记在不同查看者面前各按各的时区显示。
fn format_instant(value: &serde_json::Value) -> Option<String> {
    let iso = normalize_temporal_value(Some(value), "", TimestampUnit::Auto);
    ViewerTimezone::current().format_iso(&iso).ok()
}

impl AuditLogPresenter {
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

    /// 只给某个实体的某个字段登记展示名，优先于 [`Self::change_key_labels`]。`field` 是 `banner.link_url` 这样的路径或单个键名。
    #[must_use]
    pub fn change_key_label_for(
        mut self,
        entity: impl Into<String>,
        field: impl Into<String>,
        label: impl Into<String>,
    ) -> Self {
        self.entity_change_key_labels
            .insert((entity.into(), field.into()), label.into());
        self
    }

    /// 按 `(entity, 字段路径, 值)` 格式化变更值，优先于 [`Self::change_value_format`]；返回 `None` 时落回按键名登记的回调。
    #[must_use]
    pub fn change_value_format_with<F>(mut self, format: F) -> Self
    where
        F: Fn(&str, &str, &serde_json::Value) -> Option<String> + Send + Sync + 'static,
    {
        self.change_value_resolver = Some(Arc::new(format));
        self
    }

    pub(super) fn key_label(&self, entity: &str, path: &str, key: &str) -> Option<&String> {
        let scoped = |field: &str| {
            self.entity_change_key_labels
                .get(&(entity.to_owned(), field.to_owned()))
        };
        scoped(path)
            .or_else(|| scoped(key))
            .or_else(|| self.change_key_labels.get(path))
            .or_else(|| self.change_key_labels.get(key))
    }

    /// 只查按完整路径登记的名称，不回退到单个键名。
    pub(super) fn path_label(&self, entity: &str, path: &str) -> Option<&String> {
        self.entity_change_key_labels
            .get(&(entity.to_owned(), path.to_owned()))
            .or_else(|| self.change_key_labels.get(path))
    }

    pub(super) fn format_change(
        &self,
        entity: &str,
        path: &str,
        key: &str,
        value: &serde_json::Value,
    ) -> Option<String> {
        self.change_value_resolver
            .as_ref()
            .and_then(|format| format(entity, path, value))
            .or_else(|| {
                self.change_value_formats
                    .get(path)
                    .or_else(|| self.change_value_formats.get(key))
                    .and_then(|format| format(value))
            })
    }

    /// 把变更载荷里登记过的键名换成展示名、登记过格式的值换成格式化文本。
    pub fn relabel_changes(&self, changes: &serde_json::Value) -> serde_json::Value {
        self.walk("", "", changes, true)
    }

    /// `path` 是 `value` 所在的字段路径；载荷顶层的 `before`、`after` 对象不计入路径。`labels` 为假时保留原键名，只套值格式。
    pub(super) fn walk(
        &self,
        entity: &str,
        path: &str,
        value: &serde_json::Value,
        labels: bool,
    ) -> serde_json::Value {
        use serde_json::Value;
        match value {
            Value::Object(map) => {
                let paths: Vec<String> = map
                    .keys()
                    .map(|key| {
                        if path.is_empty() {
                            key.clone()
                        } else {
                            format!("{path}.{key}")
                        }
                    })
                    .collect();
                let names: Vec<&String> = map
                    .keys()
                    .zip(&paths)
                    .map(|(key, full)| {
                        labels
                            .then(|| self.key_label(entity, full, key))
                            .flatten()
                            .unwrap_or(key)
                    })
                    .collect();
                let mut owners = HashMap::with_capacity(map.len());
                for (key, name) in map.keys().zip(&names) {
                    owners
                        .entry(*name)
                        .and_modify(|owner| *owner = None)
                        .or_insert(Some(key));
                }
                for (key, name) in map.keys().zip(&names) {
                    if owners[*name].is_none() {
                        let mut reserved = key;
                        while let Some(other) = owners.get_mut(reserved).and_then(Option::take) {
                            reserved = other;
                        }
                    }
                }
                Value::Object(
                    map.iter()
                        .zip(names.iter().zip(&paths))
                        .map(|((key, value), (name, full))| {
                            let shown = if owners[*name].is_some() { *name } else { key };
                            let wrapper = path.is_empty()
                                && matches!(key.as_str(), "before" | "after")
                                && value.is_object();
                            let value = if wrapper {
                                self.walk(entity, "", value, labels)
                            } else {
                                self.format_change(entity, full, key, value)
                                    .map(Value::String)
                                    .unwrap_or_else(|| self.walk(entity, full, value, labels))
                            };
                            (shown.clone(), value)
                        })
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| self.walk(entity, path, item, labels))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}
