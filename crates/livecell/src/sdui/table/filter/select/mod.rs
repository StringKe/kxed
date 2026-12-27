//! 下拉筛选器：单选或多选，支持可搜索下拉与高级分层。选项值一律按字符串比对，回解成什么 JSON 形状由 `TableState::defaults` 决定，多选一律是数组。

mod control;

use super::{FilterTier, PreparedFilter, TableFilter, contains_option};
use crate::sdui::RenderSink;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::table::query::FilterKey;

#[cfg(feature = "fly")]
pub(crate) const ASYNC_FILTER_OPTIONS_KEY: &str = "$async_filter_options";

#[cfg(feature = "fly")]
type FilterOptionsFuture = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = Result<Vec<FilterOption>, crate::fly::ResourceError>>
            + Send,
    >,
>;

#[cfg(feature = "fly")]
type FilterOptionsFn = std::sync::Arc<
    dyn Fn(&crate::sdui::Viewer, &crate::sdui::table::TableQuery) -> FilterOptionsFuture
        + Send
        + Sync,
>;

#[cfg(feature = "fly")]
#[doc(hidden)]
#[derive(Clone)]
pub struct AsyncFilterOptionsLoader {
    load: FilterOptionsFn,
    depends_on_query: bool,
}

#[cfg(feature = "fly")]
impl AsyncFilterOptionsLoader {
    pub(crate) fn viewer_only<F, Fut>(loader: F) -> Self
    where
        F: Fn(&crate::sdui::Viewer) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Vec<FilterOption>, crate::fly::ResourceError>>
            + Send
            + 'static,
    {
        Self {
            load: std::sync::Arc::new(move |viewer, _query| Box::pin(loader(viewer))),
            depends_on_query: false,
        }
    }

    pub(crate) fn with_query<F, Fut>(loader: F) -> Self
    where
        F: Fn(&crate::sdui::Viewer, &crate::sdui::table::TableQuery) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Vec<FilterOption>, crate::fly::ResourceError>>
            + Send
            + 'static,
    {
        Self {
            load: std::sync::Arc::new(move |viewer, query| Box::pin(loader(viewer, query))),
            depends_on_query: true,
        }
    }

    pub(crate) fn depends_on_query(&self) -> bool {
        self.depends_on_query
    }

    pub(crate) fn call(
        &self,
        viewer: &crate::sdui::Viewer,
        query: &crate::sdui::table::TableQuery,
    ) -> FilterOptionsFuture {
        (self.load)(viewer, query)
    }
}

/// 下拉筛选器的一个选项。
#[derive(Clone)]
pub struct FilterOption {
    value: String,
    label: Closure<String>,
}

impl FilterOption {
    pub fn new(value: impl Into<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into_closure(),
        }
    }

    /// 选项文字与取值相同。
    pub fn plain(value: impl Into<String>) -> Self {
        let value = value.into();
        Self {
            label: Closure::value(value.clone()),
            value,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    #[cfg(feature = "fly")]
    pub(crate) fn label_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }
}

pub struct SelectFilter {
    key: String,
    label: Option<Closure<String>>,
    options: Vec<FilterOption>,
    #[cfg(feature = "fly")]
    async_options: Option<AsyncFilterOptionsLoader>,
    multiple: bool,
    searchable: bool,
    hide_empty: Closure<bool>,
    placeholder: Closure<String>,
    tier: FilterTier,
}

impl SelectFilter {
    /// `key` 是筛选键，同时决定 URL 键 `<表>_f_<key>` 与控件路径。
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            options: Vec::new(),
            #[cfg(feature = "fly")]
            async_options: None,
            multiple: false,
            searchable: false,
            hide_empty: Closure::value(false),
            placeholder: crate::sdui::i18n::msg("sdui-all"),
            tier: FilterTier::Basic,
        }
    }

    /// 使用共享类型化筛选键构造下拉筛选器，确保前后端键名一致。
    pub fn for_key(key: FilterKey) -> Self {
        Self::make(key.name())
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = FilterOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// 声明式异步动态筛选选项：Fly `ListPage` 在 `mount` 阶段并发拉取并缓存到本页状态，渲染时自动注入。
    #[cfg(feature = "fly")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
    pub fn options_async<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(&crate::sdui::Viewer) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Vec<FilterOption>, crate::fly::ResourceError>>
            + Send
            + 'static,
    {
        self.async_options = Some(AsyncFilterOptionsLoader::viewer_only(loader));
        self
    }

    /// 级联异步动态筛选选项：接收当前 `Viewer` 与列表 `TableQuery`，并在筛选变化重载列表时自动刷新选项。
    #[cfg(feature = "fly")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
    pub fn options_async_with_query<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(&crate::sdui::Viewer, &crate::sdui::table::TableQuery) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Vec<FilterOption>, crate::fly::ResourceError>>
            + Send
            + 'static,
    {
        self.async_options = Some(AsyncFilterOptionsLoader::with_query(loader));
        self
    }

    /// 允许多选。回传的是选中值的数组，URL 上写成逗号分隔。
    pub fn multiple(mut self) -> Self {
        self.multiple = true;
        self
    }

    /// 启用下拉面板内置搜索框。
    pub fn searchable(mut self) -> Self {
        self.searchable = true;
        self
    }

    /// 空值选项的文字，选中它等于清掉这一维。多选或禁用空项时不出现。
    pub fn placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.placeholder = placeholder.into_closure();
        self
    }

    /// 隐藏单选下拉的空值清空项（适用于配合 `table_defaults` 必选单一档位的筛选器）。
    pub fn without_empty(self) -> Self {
        self.without_empty_if(true)
    }

    /// 按条件隐藏单选下拉的空值清空项。
    pub fn without_empty_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        self.hide_empty = hidden.into_closure();
        self
    }

    pub fn tier(mut self, tier: FilterTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn advanced(self) -> Self {
        self.tier(FilterTier::Advanced)
    }

    pub(crate) fn resolved_options(&self, filter: &PreparedFilter<'_>) -> Vec<(String, String)> {
        let ctx = filter.ctx();
        let mut pairs: Vec<(String, String)> = Vec::with_capacity(self.options.len());
        for option in &self.options {
            let label = option.label.get(ctx);
            if let Some(existing) = pairs.iter_mut().find(|(v, _)| v == &option.value) {
                existing.1 = label;
            } else {
                pairs.push((option.value.clone(), label));
            }
        }
        #[cfg(feature = "fly")]
        let pairs = self.append_async_options(pairs, ctx);
        pairs
    }

    #[cfg(feature = "fly")]
    fn append_async_options(
        &self,
        pairs: Vec<(String, String)>,
        ctx: &ClosureCtx<'_>,
    ) -> Vec<(String, String)> {
        if self.async_options.is_some() {
            return merge_async_filter_options(&self.key, pairs, ctx);
        }
        pairs
    }

    fn labels(&self, filter: &PreparedFilter<'_>) -> Vec<String> {
        let value = filter.value(&self.key);
        self.resolved_options(filter)
            .into_iter()
            .filter(|(option_value, _)| contains_option(value, option_value))
            .map(|(_, label)| label)
            .collect()
    }
}

impl TableFilter for SelectFilter {
    fn keys(&self) -> Vec<String> {
        vec![self.key.clone()]
    }

    fn multi_keys(&self) -> Vec<String> {
        self.multiple
            .then(|| self.key.clone())
            .into_iter()
            .collect()
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => crate::sdui::schema::field::humanize(&self.key),
        }
    }

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        self.render_control(filter, sink);
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let summary = self.summary(filter)?;
        Some(format!("{}: {summary}", self.label(filter.ctx())))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let labels = self.labels(filter);
        (!labels.is_empty()).then(|| labels.join(", "))
    }

    /// 去掉空项后不选就是占位写明的默认范围，标签上照样交代出来。
    fn idle_summary(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.hide_empty.get(ctx).then(|| self.placeholder.get(ctx))
    }

    #[cfg(feature = "fly")]
    fn async_options_loader(&self) -> Option<(String, AsyncFilterOptionsLoader)> {
        self.async_options
            .as_ref()
            .map(|loader| (self.key.clone(), loader.clone()))
    }
}

#[cfg(feature = "fly")]
pub(crate) fn merge_async_filter_options(
    key: &str,
    mut pairs: Vec<(String, String)>,
    ctx: &ClosureCtx<'_>,
) -> Vec<(String, String)> {
    if let Some(serde_json::Value::Object(cache)) = ctx.get(ASYNC_FILTER_OPTIONS_KEY)
        && let Some(serde_json::Value::Array(items)) = cache.get(key)
    {
        for item in items {
            if let (Some(value), Some(label)) = (
                item.get("value").and_then(serde_json::Value::as_str),
                item.get("label").and_then(serde_json::Value::as_str),
            ) {
                if let Some(existing) = pairs.iter_mut().find(|(v, _)| v == value) {
                    existing.1 = label.to_string();
                } else {
                    pairs.push((value.to_string(), label.to_string()));
                }
            }
        }
    }
    pairs
}

#[cfg(test)]
mod tests;
