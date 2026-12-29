mod local;
mod lookup;
mod position;
mod record;
pub(crate) mod shape;
#[cfg(test)]
mod tests;
mod value;
pub(crate) use lookup::lookup;
pub use value::{Closure, IntoClosure};

use super::nested::{Collector, PathSink};
use super::{Condition, Field};
use crate::sdui::store::ItemPaths;
use crate::sdui::{
    Catalog, Locale, MessageArg, PageLanguage, PositionDefault, RenderCtx, RenderOperation, Text,
    Viewer,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// 闭包求值时看到的字段上下文。`value` 先求值，随后 chrome 能读到 `state`。
#[derive(Clone, Copy)]
pub struct ClosureCtx<'a> {
    name: &'a str,
    scope: &'a str,
    state: Option<&'a str>,
    validation_errors: Option<&'a BTreeMap<String, Vec<String>>>,
    schema_state: Option<&'a Value>,
    raw_schema_state: Option<&'a Value>,
    page_state: Option<&'a Value>,
    viewer: Option<&'a Viewer>,
    operation: RenderOperation,
    restore: bool,
    collector: Option<&'a Collector>,
    include_hidden_containers: bool,
    defaults_merged: bool,
    has_record_root: bool,
    paths: Option<&'a PathSink>,
    shape: Option<shape::ShapeSink<'a>>,
    locale: Option<&'a Locale>,
    catalog: Option<&'a Catalog>,
    /// 所在的组合字段锁住了条目：`Some(true)` 只读，`Some(false)` 禁用。
    lock: Option<bool>,
    /// 外层单字段容器已提供字段级标题：子字段重复的 label 自动视觉隐藏。
    hide_child_labels: bool,
    /// 所在表单没有服务端变化回调，选择类字段可以提名为本地字段。
    local_choices: bool,
    item_paths: Option<&'a ItemPaths<'a>>,
    render_ctx: Option<&'a RenderCtx<'a>>,
    record: Option<&'a Value>,
    record_fallback: bool,
    position: Option<PositionDefault>,
    /// 外层容器传递下来的业务可见条件，收集与求值时合取到子字段的 `visible_when`。
    inherited_condition: Option<&'a Condition>,
}

impl<'a> ClosureCtx<'a> {
    pub const fn empty() -> Self {
        Self {
            name: "",
            scope: "",
            state: None,
            validation_errors: None,
            schema_state: None,
            raw_schema_state: None,
            page_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
            collector: None,
            include_hidden_containers: false,
            defaults_merged: false,
            has_record_root: false,
            paths: None,
            shape: None,
            locale: None,
            catalog: None,
            lock: None,
            hide_child_labels: false,
            local_choices: false,
            item_paths: None,
            render_ctx: None,
            record: None,
            record_fallback: false,
            position: None,
            inherited_condition: None,
        }
    }

    pub const fn new(name: &'a str, state: Option<&'a str>) -> Self {
        Self {
            name,
            state,
            ..Self::empty()
        }
    }

    pub(crate) const fn with_validation(
        name: &'a str,
        state: Option<&'a str>,
        validation_errors: &'a BTreeMap<String, Vec<String>>,
    ) -> Self {
        Self {
            name,
            state,
            validation_errors: Some(validation_errors),
            ..Self::empty()
        }
    }

    pub(crate) const fn for_render(
        validation_errors: &'a BTreeMap<String, Vec<String>>,
        schema_state: &'a Value,
        viewer: &'a Viewer,
        operation: RenderOperation,
        restore: bool,
    ) -> Self {
        Self {
            validation_errors: Some(validation_errors),
            schema_state: Some(schema_state),
            raw_schema_state: Some(schema_state),
            page_state: Some(schema_state),
            viewer: Some(viewer),
            operation,
            restore,
            ..Self::empty()
        }
    }

    pub(crate) const fn for_field<'b>(
        &'b self,
        name: &'b str,
        state: Option<&'b str>,
    ) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.name = name;
        ctx.state = state;
        ctx
    }

    /// 组合字段禁用或只读时派生给条目的上下文，外层的禁用不会被内层的只读解开。
    pub(crate) const fn locked_by(mut self, disabled: bool, readonly: bool) -> Self {
        if disabled {
            self.lock = Some(false);
        } else if readonly && self.lock.is_none() {
            self.lock = Some(true);
        }
        self
    }
    pub(crate) const fn lock(&self) -> Option<bool> {
        self.lock
    }

    /// 外层单字段容器派生给子字段的上下文，自动隐藏子字段重复的 label。
    pub(crate) const fn hiding_child_labels(&self) -> Self {
        let mut ctx = *self;
        ctx.hide_child_labels = true;
        ctx
    }
    pub(crate) const fn hides_child_labels(&self) -> bool {
        self.hide_child_labels
    }

    /// 带上 render 的语言与目录：本上下文求值的文案按该 page 的 locale 解析。
    pub fn with_page_language(self, ctx: RenderCtx<'a>) -> Self {
        self.with_language(ctx.locale(), ctx.catalog())
    }
    pub const fn with_render_ctx(mut self, ctx: &'a RenderCtx<'a>) -> Self {
        self.render_ctx = Some(ctx);
        self
    }
    pub const fn render_ctx(&self) -> Option<&'a RenderCtx<'a>> {
        self.render_ctx
    }
    pub(crate) const fn with_language(
        mut self,
        locale: &'a Locale,
        catalog: Option<&'a Catalog>,
    ) -> Self {
        self.locale = Some(locale);
        self.catalog = catalog;
        self
    }

    /// 本 page 的语言；脱离 runtime 的直接渲染为 `en`。
    pub fn locale(&self) -> &'a Locale {
        static EN: OnceLock<Locale> = OnceLock::new();
        self.locale.unwrap_or_else(|| EN.get_or_init(Locale::en))
    }

    /// 应用目录里的文案，规则同 `RenderCtx::t`。
    pub fn t(&self, key: &str) -> String {
        self.t_with(key, &[])
    }
    pub fn t_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        crate::sdui::i18n::app_text(self, key, args)
    }

    /// `Text::msg` 先认 SDUI 内置 key，其余交给应用目录。
    pub fn text(&self, text: &Text) -> String {
        match text {
            Text::Plain(text) => text.to_string(),
            Text::Message(key) => self.sdui(key),
        }
    }
    pub(crate) fn sdui(&self, key: &str) -> String {
        self.sdui_with(key, &[])
    }
    pub(crate) fn sdui_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        crate::sdui::i18n::builtin().text_with(self, key, args)
    }
    pub const fn name(&self) -> &'a str {
        self.name
    }
    pub const fn scope(&self) -> &'a str {
        self.scope
    }
    pub fn state(&self) -> Option<&'a str> {
        self.track(self.name);
        self.state
    }
    pub const fn viewer(&self) -> Option<&'a Viewer> {
        self.viewer
    }
    pub const fn operation(&self) -> RenderOperation {
        self.operation
    }

    /// 恢复开关是否开启：开启时 schema 控件渲染 restore 标记，浏览器据此回传表单态。
    pub const fn is_recovery_enabled(&self) -> bool {
        self.restore
    }

    pub fn get(&self, path: &str) -> Option<&'a Value> {
        self.track(path);
        self.peek(path)
    }

    /// 框架自己的取值，结果不影响输出或由浏览器同步时用它：不算作对这个字段的依赖。
    pub(crate) fn peek(&self, path: &str) -> Option<&'a Value> {
        self.lookup_in(self.schema_state, path)
    }

    /// `field:` 目标与 `$field.*` 参数里的字段名：条目作用域的下标换成条目身份，渲染到应用之间条目被删或移位时仍落在同一条目上。以页面合并视图为根，行记录换根后同样成立；规则见 `store::item_path`。
    pub fn item_path(&self, name: &str) -> String {
        match (self.item_paths, self.page_state) {
            (Some(paths), _) => paths.item_path(name),
            (None, Some(view)) => crate::sdui::store::item_path(view, name),
            (None, None) => name.to_string(),
        }
    }

    /// 集合 `name`（按位置的限定名）的条目身份索引，在集合登记渲染方式之后、渲染条目之前建一次，条目里每个字段的 `item_path` 因此不必逐个扫整个数组。脱离页面合并视图时为 None。
    pub(crate) fn item_paths_of(&self, name: &str) -> Option<ItemPaths<'a>> {
        let view = self.page_state?;
        Some(ItemPaths::new(view, name, self.item_paths))
    }

    pub(crate) fn for_items<'b>(&'b self, paths: &'b ItemPaths<'b>) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.item_paths = Some(paths);
        ctx
    }
    pub(crate) const fn for_scope<'b>(&'b self, scope: &'b str) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.name = scope;
        ctx.scope = scope;
        ctx.state = None;
        ctx
    }

    /// 行与批量动作仍从页面 store 读取 modal，不能把字段值误当成记录投影。
    pub(crate) fn for_page_scope<'b>(&'b self, scope: &'b str) -> ClosureCtx<'b> {
        let mut ctx = self.for_scope(scope);
        ctx.schema_state = self.page_state;
        ctx.has_record_root = false;
        ctx.defaults_merged = false;
        ctx
    }

    /// 收集渲染的 HTML 会被丢弃，其中的字段不能算作页面渲染过的路径。
    pub(crate) fn collecting_into<'b>(&'b self, collector: &'b Collector) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.collector = Some(collector);
        ctx.paths = None;
        ctx.shape = None;
        ctx
    }

    /// 静态全量收集（如 `Select::options_async` 预加载）：条件隐藏的布局容器也要继续向下收集子字段。
    #[cfg(feature = "fly")]
    pub(crate) fn collecting_all_into<'b>(&'b self, collector: &'b Collector) -> ClosureCtx<'b> {
        let mut ctx = self.collecting_into(collector);
        ctx.include_hidden_containers = true;
        ctx
    }
    pub(crate) const fn collector(&self) -> Option<&'a Collector> {
        self.collector
    }
    pub(crate) const fn includes_hidden_containers(&self) -> bool {
        self.include_hidden_containers
    }
    pub(crate) fn recording_into<'b>(&'b self, paths: &'b PathSink) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.paths = Some(paths);
        ctx
    }
    pub(crate) const fn paths(&self) -> Option<&'a PathSink> {
        self.paths
    }

    pub(crate) fn qualify(&self, name: &str) -> String {
        if self.scope.is_empty()
            || name == self.scope
            || name.starts_with(&format!("{}.", self.scope))
        {
            name.to_string()
        } else {
            format!("{}.{}", self.scope, name)
        }
    }

    /// 这次渲染带着校验错误的全部字段路径。
    pub(crate) fn invalid_fields(&self) -> impl Iterator<Item = &str> {
        self.validation_errors
            .into_iter()
            .flat_map(|errors| errors.keys().map(String::as_str))
    }

    pub fn validation_error(&self, field: &str) -> Option<&str> {
        self.validation_errors?
            .get(field)?
            .first()
            .map(String::as_str)
    }
}

impl PageLanguage for ClosureCtx<'_> {
    fn locale(&self) -> &Locale {
        ClosureCtx::locale(self)
    }

    fn catalog(&self) -> Option<&Catalog> {
        self.catalog
    }
}
