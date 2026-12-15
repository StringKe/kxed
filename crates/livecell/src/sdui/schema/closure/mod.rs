mod lookup;
#[cfg(test)]
mod tests;
mod value;
pub(crate) use lookup::lookup;
pub use value::{Closure, IntoClosure};

use super::nested::{Collector, PathSink};
use crate::sdui::store::ItemPaths;
use crate::sdui::{
    Catalog, Locale, MessageArg, PageLanguage, RenderCtx, RenderOperation, Text, Viewer,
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
    page_state: Option<&'a Value>,
    viewer: Option<&'a Viewer>,
    operation: RenderOperation,
    restore: bool,
    collector: Option<&'a Collector>,
    paths: Option<&'a PathSink>,
    locale: Option<&'a Locale>,
    catalog: Option<&'a Catalog>,
    /// 所在的组合字段禁用或只读：条目里的子字段跟着按禁用渲染。
    locked: bool,
    item_paths: Option<&'a ItemPaths<'a>>,
    render_ctx: Option<&'a RenderCtx<'a>>,
    record: Option<&'a Value>,
    record_fallback: bool,
}

impl<'a> ClosureCtx<'a> {
    pub const fn empty() -> Self {
        Self {
            name: "",
            scope: "",
            state: None,
            validation_errors: None,
            schema_state: None,
            page_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
            collector: None,
            paths: None,
            locale: None,
            catalog: None,
            locked: false,
            item_paths: None,
            render_ctx: None,
            record: None,
            record_fallback: false,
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

    /// 以整条记录为求值根派生上下文：表格按行渲染时，列闭包的路径要相对记录本身，而不是 schema state。scope 是 schema state 的路径前缀，换根后不指向记录内部，保留它只会命中记录里的同名子对象。
    pub const fn for_record<'b>(&'b self, record: &'b Value) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.scope = "";
        ctx.schema_state = Some(record);
        ctx
    }

    /// 组合字段禁用或只读时派生给条目的上下文，已锁定的外层不会被内层解开。
    pub(crate) const fn locked_if(mut self, locked: bool) -> Self {
        self.locked = self.locked || locked;
        self
    }

    pub(crate) const fn is_locked(&self) -> bool {
        self.locked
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

    /// 动作所属那条记录的投影，只读：Fly 列表行、详情页与编辑页页头的 Record 动作（含弹窗里的字段）可读，其余为 `None`。
    /// 弹窗字段值仍从 `get` 读自己的作用域，记录只走这里，同名字段不会被记录值顶替。
    pub const fn record(&self) -> Option<&'a Value> {
        self.record
    }

    pub(crate) const fn with_record(mut self, record: &'a Value) -> Self {
        self.record = Some(record);
        self
    }

    pub(crate) const fn with_record_fallback(mut self) -> Self {
        self.record_fallback = true;
        self
    }

    /// 供行内弹窗回填提取当前记录：优先读显式 `record`，其次识别 `for_record` 派生的异源记录根。
    pub(crate) fn row_record(&self) -> Option<&'a Value> {
        self.record.or_else(|| {
            let state = self.schema_state?;
            let distinct = self
                .page_state
                .is_none_or(|page| !std::ptr::eq(state, page));
            distinct.then_some(state)
        })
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

    pub const fn state(&self) -> Option<&'a str> {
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
        if path.is_empty() {
            return self.schema_state;
        }
        let target = self.qualify(path);
        if let Some(value) = self.schema_state.and_then(|root| lookup(root, &target)) {
            return Some(value);
        }
        if self.record_fallback && !self.scope.is_empty() {
            let rel = target
                .strip_prefix(self.scope)
                .and_then(|rest| rest.strip_prefix('.'))?;
            return lookup(self.record?, rel);
        }
        None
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
        ctx
    }

    /// 收集渲染的 HTML 会被丢弃，其中的字段不能算作页面渲染过的路径。
    pub(crate) fn collecting_into<'b>(&'b self, collector: &'b Collector) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.collector = Some(collector);
        ctx.paths = None;
        ctx
    }

    pub(crate) const fn collector(&self) -> Option<&'a Collector> {
        self.collector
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
