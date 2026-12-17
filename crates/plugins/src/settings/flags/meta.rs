//! 功能开关展示元数据：为开关 key 绑定可读业务名称、用途说明与可选的范围覆写配置，供管理页与列表输出使用。

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 异步范围选项加载器的返回 Future 类型。
pub type ScopeOptionsFuture =
    Pin<Box<dyn Future<Output = Result<Vec<ScopeOption>, String>> + Send + 'static>>;

/// 一条可供管理页选择的范围覆写选项：提交值（`value`，写入 `kxed_features.scope`）与可读展示名（`label`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeOption {
    pub value: String,
    pub label: String,
}

impl ScopeOption {
    /// 构造一条范围选项；`value` 与 `label` 会自动去除首尾空白，`label` 为空时回退到 `value`。
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        let value = value.into().trim().to_owned();
        let label = non_empty(label.into()).unwrap_or_else(|| value.clone());
        Self { value, label }
    }
}

impl<V, L> From<(V, L)> for ScopeOption
where
    V: Into<String>,
    L: Into<String>,
{
    fn from((value, label): (V, L)) -> Self {
        Self::new(value, label)
    }
}

/// 异步范围选项加载器：封装 `Arc` 以保持 `Clone`、`Debug` 与指针级 `PartialEq`/`Eq`。
#[derive(Clone)]
pub struct FeatureScopeLoader(Arc<dyn Fn() -> ScopeOptionsFuture + Send + Sync>);

impl FeatureScopeLoader {
    /// 从无参异步闭包构造加载器，错误类型只需实现 `Display`。
    pub fn new<F, Fut, E>(loader: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<ScopeOption>, E>> + Send + 'static,
        E: fmt::Display,
    {
        Self(Arc::new(move || {
            let fut = loader();
            Box::pin(async move { fut.await.map_err(|err| err.to_string()) })
        }))
    }

    /// 触发一次异步拉取，返回最新的 `(scope_key, label)` 选项列表。
    pub fn load(&self) -> ScopeOptionsFuture {
        (self.0)()
    }
}

impl fmt::Debug for FeatureScopeLoader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FeatureScopeLoader(<fn>)")
    }
}

impl PartialEq for FeatureScopeLoader {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for FeatureScopeLoader {}

/// 功能开关的范围覆写配置：决定管理页是否展示「范围覆写」以及采用何种选择/输入方式。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeatureScopeConfig {
    /// 静态预设选项列表，管理页以可搜索 `Select` 展示可读名称。
    Options(Vec<ScopeOption>),
    /// 异步动态选项加载器，管理页在展开或保存时拉取选项并以可搜索 `Select` 展示。
    Loader(FeatureScopeLoader),
    /// 显式开启手动输入原始范围标识（`TextInput`）。
    CustomInput,
}

/// 功能开关的展示元数据（业务名称、用途说明与可选的范围覆写配置），全部字段均为可选。
/// `scope` 为 `None` 时表示纯全局开关，管理页不渲染「范围覆写」入口。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureMeta {
    pub label: Option<String>,
    pub description: Option<String>,
    pub scope: Option<FeatureScopeConfig>,
    /// 管理页按它分组；未配置的开关归入页面末尾的「其他」组。
    pub category: Option<String>,
    /// 有业务名称时不再显示原始 key；key 改放在名称的悬停提示里。
    pub hide_key: bool,
}

impl FeatureMeta {
    /// 同时设置业务名称与用途说明；空白字符串视为未配置。
    pub fn new(label: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            label: non_empty(label.into()),
            description: non_empty(description.into()),
            ..Self::default()
        }
    }

    /// 仅设置业务名称；空白字符串视为未配置。
    pub fn label(label: impl Into<String>) -> Self {
        Self {
            label: non_empty(label.into()),
            ..Self::default()
        }
    }

    /// 仅设置用途说明；空白字符串视为未配置。
    pub fn description(description: impl Into<String>) -> Self {
        Self {
            description: non_empty(description.into()),
            ..Self::default()
        }
    }

    /// 设置管理页分组名；空白字符串视为未配置。
    #[must_use]
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = non_empty(category.into());
        self
    }

    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = non_empty(label.into());
        self
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = non_empty(description.into());
        self
    }

    /// 有业务名称时隐藏原始 key，面向非技术运营人员的管理页使用。
    #[must_use]
    pub fn with_hidden_key(mut self) -> Self {
        self.hide_key = true;
        self
    }

    /// 显式设置范围覆写配置。
    #[must_use]
    pub fn with_scope_config(mut self, config: FeatureScopeConfig) -> Self {
        self.scope = Some(config);
        self
    }

    /// 配置静态范围覆写选项列表，管理页将以可搜索 `Select` 展示。空白 `value` 项会被自动过滤。
    #[must_use]
    pub fn with_scope_options<I, O>(mut self, options: I) -> Self
    where
        I: IntoIterator<Item = O>,
        O: Into<ScopeOption>,
    {
        let normalized = options
            .into_iter()
            .map(Into::into)
            .filter(|opt| !opt.value.is_empty())
            .collect();
        self.scope = Some(FeatureScopeConfig::Options(normalized));
        self
    }

    /// 配置异步范围覆写选项加载器，管理页将在展开时拉取选项并以可搜索 `Select` 展示。
    #[must_use]
    pub fn with_scope_loader<F, Fut, E>(mut self, loader: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<ScopeOption>, E>> + Send + 'static,
        E: fmt::Display,
    {
        self.scope = Some(FeatureScopeConfig::Loader(FeatureScopeLoader::new(loader)));
        self
    }

    /// 显式开启手动输入范围标识模式（`TextInput`）。
    #[must_use]
    pub fn with_custom_scope_input(mut self) -> Self {
        self.scope = Some(FeatureScopeConfig::CustomInput);
        self
    }
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else if trimmed.len() == value.len() {
        Some(value)
    } else {
        Some(trimmed.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::{FeatureMeta, FeatureScopeConfig, FeatureScopeLoader, ScopeOption};

    #[test]
    fn blank_metadata_values_normalize_to_none() {
        let meta = FeatureMeta::new("   ", "\t\n");
        assert_eq!(meta.label, None);
        assert_eq!(meta.description, None);
        assert_eq!(meta.scope, None);

        let populated = FeatureMeta::label("  账单 2.0  ").with_description(" 启用新版账单引擎 ");
        assert_eq!(populated.label.as_deref(), Some("账单 2.0"));
        assert_eq!(populated.description.as_deref(), Some("启用新版账单引擎"));
        assert_eq!(populated.scope, None);

        assert_eq!(FeatureMeta::default().with_category("  ").category, None);
        assert_eq!(
            FeatureMeta::default()
                .with_category(" 统一登录 ")
                .category
                .as_deref(),
            Some("统一登录")
        );
    }

    #[test]
    fn scope_options_normalize_and_filter_blank_values() {
        let meta = FeatureMeta::default().with_scope_options([
            ScopeOption::new("  tenant:acme  ", "  Acme Corp  "),
            ScopeOption::new("tenant:fallback", "   "),
            ScopeOption::new("   ", "Ignored"),
        ]);
        assert_eq!(
            meta.scope,
            Some(FeatureScopeConfig::Options(vec![
                ScopeOption {
                    value: "tenant:acme".to_owned(),
                    label: "Acme Corp".to_owned(),
                },
                ScopeOption {
                    value: "tenant:fallback".to_owned(),
                    label: "tenant:fallback".to_owned(),
                },
            ]))
        );
    }

    #[tokio::test]
    async fn scope_loader_supports_clone_debug_eq_and_async_loading() {
        let loader = FeatureScopeLoader::new(|| async {
            Ok::<_, &'static str>(vec![ScopeOption::new("site:main", "Main Site")])
        });
        let cloned = loader.clone();
        assert_eq!(loader, cloned);
        assert_eq!(format!("{loader:?}"), "FeatureScopeLoader(<fn>)");

        let loaded = loader.load().await.unwrap();
        assert_eq!(loaded, vec![ScopeOption::new("site:main", "Main Site")]);

        let custom = FeatureMeta::default().with_custom_scope_input();
        assert_eq!(custom.scope, Some(FeatureScopeConfig::CustomInput));
    }
}
