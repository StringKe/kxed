//! 远程选项：声明取数来源，并把取回的结果并进选项。

use super::super::remote_options::{self, RemoteOptionsPage, RemoteOptionsQuery};
use super::stale::dedupe;
use super::{Select, SelectOption};
use crate::sdui::schema::{Closure, ClosureCtx};

/// 列表筛选自己管取数与缓存，渲染时把当前这一页的状态交给 `Select`。
#[derive(Clone, Default)]
pub(crate) struct RemotePage {
    pub(crate) has_more: bool,
    /// 已选但不在当前选项里的条目，只用来显示名称。
    pub(crate) unlisted: Vec<SelectOption>,
}

impl Select {
    /// 选项来自一个 query：input 是 `OptionsInput { search, page, values }`（声明了 `depends_on` 时附带 `context`），输出 `Collection`，每项带 `value` 与 `label`。
    /// Fly 表单打开时带着已选值取第一页，搜索与「加载更多」到达时由 `FormState::options` / `handle_schema_event` 调用它，结果写进 `<name>:options`。
    /// `search` 为空时应把 `values` 里仍有效的项一并返回，已选值不在第一页也能显示名称。
    pub fn remote(mut self, procedure: impl Into<&'static str>) -> Self {
        self.field.bind_options(procedure.into());
        self.remote_search()
    }

    /// 闭包式异步远程搜索：直接读取 `RemoteOptionsQuery` 中的搜索词、分页、已选值与当前表单/同行状态，无需单独注册 procedure。
    /// Fly 表单打开时以空搜索词取第一页；此时应把 `query.selected` 里仍有效的项一并返回，已选值不在第一页也能显示名称。
    pub fn remote_options<F, Fut, E>(mut self, loader: F) -> Self
    where
        F: Fn(RemoteOptionsQuery) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<RemoteOptionsPage, E>> + Send + 'static,
        E: Into<crate::sdui::FieldHookError>,
    {
        self.field.remote_options_loader = Some(remote_options::loader(loader));
        self.remote_search()
    }

    #[cfg(feature = "fly")]
    pub(crate) fn remote_page(mut self, page: RemotePage) -> Self {
        self.remote_page = Some(page);
        self.remote_search()
    }

    fn remote_search(mut self) -> Self {
        self.searchable = Closure::value(true);
        self.remote_search = Closure::value(true);
        self.sync_option_values();
        self
    }

    /// 把远程结果并进 `options`，返回还有没有下一页与不在选项里的已选项。
    pub(super) fn merge_remote(
        &self,
        name: &str,
        selected: &[String],
        options: Vec<SelectOption>,
        ctx: &ClosureCtx<'_>,
    ) -> (Vec<SelectOption>, RemotePage) {
        if let Some(page) = &self.remote_page {
            return (options, page.clone());
        }
        if self.field.options_procedure.is_none() && self.field.remote_options_loader.is_none() {
            return (options, RemotePage::default());
        }
        let options = dedupe(
            options.into_iter().chain(remote_options::loaded(name, ctx)),
            ctx,
        );
        let page = RemotePage {
            has_more: remote_options::has_more(name, ctx),
            unlisted: remote_options::unlisted(name, selected, &options, ctx),
        };
        (options, page)
    }
}
