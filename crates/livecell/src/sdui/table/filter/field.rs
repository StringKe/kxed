//! 高级筛选构造器 `FilterBuilder` 与字段契约 `FilterField` / `FilterFieldKind`。

use super::select::FilterOption;
#[cfg(feature = "fly")]
use super::select::{merge_async_filter_options, AsyncFilterOptionsLoader};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::table::query::{FilterOp, TableCapabilities};

const DEFAULT_MAX_CONDITIONS: usize = 8;

/// 高级筛选字段的值类型，决定条件编辑器渲染哪种值控件。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilterFieldKind {
    Text,
    Number,
    Select,
    Date,
    Boolean,
}

/// 一项可供高级筛选条件构建器选择的列定义。
pub struct FilterField {
    pub(crate) key: String,
    pub(crate) kind: FilterFieldKind,
    label: Option<Closure<String>>,
    placeholder: Option<Closure<String>>,
    pub(crate) operators: Vec<FilterOp>,
    options: Vec<FilterOption>,
    #[cfg(feature = "fly")]
    async_options: Option<AsyncFilterOptionsLoader>,
    truthy: Closure<String>,
    falsy: Closure<String>,
}

impl FilterField {
    fn base(key: impl Into<String>, kind: FilterFieldKind, ops: &[FilterOp]) -> Self {
        Self {
            key: key.into(),
            kind,
            label: None,
            placeholder: None,
            operators: ops.to_vec(),
            options: Vec::new(),
            #[cfg(feature = "fly")]
            async_options: None,
            truthy: crate::sdui::i18n::msg("sdui-yes"),
            falsy: crate::sdui::i18n::msg("sdui-no"),
        }
    }

    /// 文本字段默认允许 `Eq / Ne / Prefix`，不含前导模糊 `Contains`，需要时显式调用 `allow_contains()`。
    pub fn text(key: impl Into<String>) -> Self {
        Self::base(
            key,
            FilterFieldKind::Text,
            &[FilterOp::Eq, FilterOp::Ne, FilterOp::Prefix],
        )
    }

    pub fn number(key: impl Into<String>) -> Self {
        Self::base(
            key,
            FilterFieldKind::Number,
            &[
                FilterOp::Eq,
                FilterOp::Ne,
                FilterOp::Gt,
                FilterOp::Gte,
                FilterOp::Lt,
                FilterOp::Lte,
                FilterOp::Between,
            ],
        )
    }

    pub fn select(key: impl Into<String>) -> Self {
        Self::base(
            key,
            FilterFieldKind::Select,
            &[FilterOp::Eq, FilterOp::Ne, FilterOp::In, FilterOp::NotIn],
        )
    }

    pub fn date(key: impl Into<String>) -> Self {
        Self::base(
            key,
            FilterFieldKind::Date,
            &[
                FilterOp::Eq,
                FilterOp::Gte,
                FilterOp::Lte,
                FilterOp::Between,
            ],
        )
    }

    pub fn boolean(key: impl Into<String>) -> Self {
        Self::base(key, FilterFieldKind::Boolean, &[FilterOp::Eq])
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.placeholder = Some(placeholder.into_closure());
        self
    }

    pub fn operators(mut self, ops: impl IntoIterator<Item = FilterOp>) -> Self {
        self.operators.clear();
        for op in ops {
            if !self.operators.contains(&op) {
                self.operators.push(op);
            }
        }
        self
    }

    pub fn allow_null(mut self) -> Self {
        for op in [FilterOp::IsNull, FilterOp::IsNotNull] {
            if !self.operators.contains(&op) {
                self.operators.push(op);
            }
        }
        self
    }

    /// 为文本字段开放包含匹配 `Contains`。
    pub fn allow_contains(mut self) -> Self {
        if !self.operators.contains(&FilterOp::Contains) {
            self.operators.push(FilterOp::Contains);
        }
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = FilterOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// 声明异步动态选项：Fly `ListPage` 在 `mount` 阶段并发拉取并缓存；若同名 `SelectFilter` 已加载缓存，亦可直接共享。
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

    /// 级联异步动态选项：接收当前 `Viewer` 与列表 `TableQuery`，筛选变化时随列表重载自动刷新。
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

    #[cfg(feature = "fly")]
    pub(crate) fn async_options_loader(&self) -> Option<(String, AsyncFilterOptionsLoader)> {
        self.async_options
            .as_ref()
            .map(|loader| (self.key.clone(), loader.clone()))
    }

    pub fn labels(
        mut self,
        truthy: impl IntoClosure<String>,
        falsy: impl IntoClosure<String>,
    ) -> Self {
        self.truthy = truthy.into_closure();
        self.falsy = falsy.into_closure();
        self
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub const fn kind(&self) -> FilterFieldKind {
        self.kind
    }

    pub fn field_label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => crate::sdui::schema::field::humanize(&self.key),
        }
    }

    pub(crate) fn field_placeholder(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.placeholder.as_ref().map(|p| p.get(ctx))
    }

    pub fn allowed_operators(&self) -> &[FilterOp] {
        &self.operators
    }

    pub(crate) fn resolved_options(&self, ctx: &ClosureCtx<'_>) -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> = Vec::with_capacity(self.options.len());
        for option in &self.options {
            let value = option.value().to_string();
            let label = option.label_text_or_value(ctx);
            if let Some(existing) = pairs.iter_mut().find(|(v, _)| v == &value) {
                existing.1 = label;
            } else {
                pairs.push((value, label));
            }
        }
        #[cfg(feature = "fly")]
        let pairs = merge_async_filter_options(&self.key, pairs, ctx);
        pairs
    }

    pub(crate) fn boolean_labels(&self, ctx: &ClosureCtx<'_>) -> (String, String) {
        (self.truthy.get(ctx), self.falsy.get(ctx))
    }
}

/// 高级多条件筛选构造器声明，描述可选字段、操作符与逻辑组合能力。
#[derive(Default)]
pub struct FilterBuilder {
    fields: Vec<FilterField>,
    allow_or: bool,
    max_conditions: Option<usize>,
}

impl FilterBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn make() -> Self {
        Self::new()
    }

    pub fn field(mut self, field: FilterField) -> Self {
        self.fields.push(field);
        self
    }

    pub fn fields(mut self, fields: impl IntoIterator<Item = FilterField>) -> Self {
        self.fields.extend(fields);
        self
    }

    pub fn allow_or(mut self) -> Self {
        self.allow_or = true;
        self
    }

    pub fn without_or(mut self) -> Self {
        self.allow_or = false;
        self
    }

    pub fn with_max_conditions(mut self, max: usize) -> Self {
        self.max_conditions = Some(max);
        self
    }

    pub fn max_conditions(&self) -> usize {
        self.max_conditions.unwrap_or(DEFAULT_MAX_CONDITIONS)
    }

    pub const fn allows_or(&self) -> bool {
        self.allow_or
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn declared_fields(&self) -> &[FilterField] {
        &self.fields
    }

    pub(crate) fn find_field(&self, key: &str) -> Option<&FilterField> {
        self.fields.iter().find(|field| field.key == key)
    }

    /// 导出需要合并进 `TableCapabilities` 的字段/操作符白名单与 OR/条数限制。
    pub fn capabilities(&self) -> TableCapabilities {
        let mut cap = TableCapabilities::new()
            .with_allow_filter_or(self.allow_or)
            .with_max_filter_conditions(self.max_conditions());
        for field in &self.fields {
            cap = cap.advanced_filter(&field.key, field.operators.iter().copied());
        }
        cap
    }
}
