#[cfg(test)]
mod tests;
mod value;
pub use value::{Closure, IntoClosure};

use super::nested::{Collector, PathSink};
use crate::{Catalog, Locale, MessageArg, PageLanguage, RenderCtx, RenderOperation, Text, Viewer};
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
        }
    }

    pub const fn new(name: &'a str, state: Option<&'a str>) -> Self {
        Self {
            name,
            scope: "",
            state,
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
        }
    }

    pub(crate) const fn with_validation(
        name: &'a str,
        state: Option<&'a str>,
        validation_errors: &'a BTreeMap<String, Vec<String>>,
    ) -> Self {
        Self {
            name,
            scope: "",
            state,
            validation_errors: Some(validation_errors),
            schema_state: None,
            page_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
            collector: None,
            paths: None,
            locale: None,
            catalog: None,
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
            name: "",
            scope: "",
            state: None,
            validation_errors: Some(validation_errors),
            schema_state: Some(schema_state),
            page_state: Some(schema_state),
            viewer: Some(viewer),
            operation,
            restore,
            collector: None,
            paths: None,
            locale: None,
            catalog: None,
        }
    }

    pub(crate) const fn for_field<'b>(
        &'b self,
        name: &'b str,
        state: Option<&'b str>,
    ) -> ClosureCtx<'b> {
        ClosureCtx {
            name,
            scope: self.scope,
            state,
            validation_errors: self.validation_errors,
            schema_state: self.schema_state,
            page_state: self.page_state,
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
            collector: self.collector,
            paths: self.paths,
            locale: self.locale,
            catalog: self.catalog,
        }
    }

    /// 以整条记录为求值根派生上下文：表格按行渲染时，列闭包的路径要相对记录本身，而不是 schema state。
    /// scope 是 schema state 的路径前缀，换根后不再指向记录内部，保留它只会命中记录里的同名子对象。
    pub const fn for_record<'b>(&'b self, record: &'b Value) -> ClosureCtx<'b> {
        ClosureCtx {
            name: self.name,
            scope: "",
            state: self.state,
            validation_errors: self.validation_errors,
            schema_state: Some(record),
            page_state: self.page_state,
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
            collector: self.collector,
            paths: self.paths,
            locale: self.locale,
            catalog: self.catalog,
        }
    }

    /// 带上 render 的语言与目录：本上下文求值的文案按该 page 的 locale 解析。
    pub fn with_page_language(self, ctx: RenderCtx<'a>) -> Self {
        self.with_language(ctx.locale(), ctx.catalog())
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
        crate::i18n::app_text(self, key, args)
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
        crate::i18n::builtin().text_with(self, key, args)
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
        let root = self.schema_state?;
        if path.is_empty() {
            return Some(root);
        }
        if !self.scope.is_empty()
            && path != self.scope
            && !path.starts_with(&format!("{}.", self.scope))
        {
            let qualified = format!("{}.{}", self.scope, path);
            return lookup(root, &qualified);
        }
        lookup(root, path)
    }

    /// `field:` 目标与 `$field.*` 参数里的字段名：条目作用域的下标换成条目身份，渲染到应用之间条目被删或
    /// 移位时仍落在同一条目上。以页面合并视图为根，行记录换根后同样成立；规则见 `store::item_path`。
    pub fn item_path(&self, name: &str) -> String {
        match self.page_state {
            Some(view) => crate::store::item_path(view, name),
            None => name.to_string(),
        }
    }

    pub(crate) const fn for_scope<'b>(&'b self, scope: &'b str) -> ClosureCtx<'b> {
        ClosureCtx {
            name: scope,
            scope,
            state: None,
            validation_errors: self.validation_errors,
            schema_state: self.schema_state,
            page_state: self.page_state,
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
            collector: self.collector,
            paths: self.paths,
            locale: self.locale,
            catalog: self.catalog,
        }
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

fn lookup<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    if let Value::Object(values) = root {
        if let Some(value) = values.get(path) {
            return Some(value);
        }
    }
    path.split('.')
        .try_fold(root, |value, segment| match value {
            Value::Object(values) => values.get(segment),
            Value::Array(values) => segment
                .parse::<usize>()
                .ok()
                .and_then(|index| values.get(index)),
            _ => None,
        })
}
