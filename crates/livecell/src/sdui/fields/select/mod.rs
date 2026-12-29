//! Select 字段。单选与多选一律走自定义浮层面板，选项渲染成按钮并由 hidden input 承载表单与 Livecell 提交值。

#[cfg(feature = "fly")]
pub(crate) mod async_options;
mod clearable;
mod option;
mod stale;
mod unique;

#[cfg(feature = "fly")]
pub use async_options::AsyncOptionsInput;
#[cfg(feature = "fly")]
pub(crate) use async_options::AsyncOptionsLoader;
pub use clearable::{CLEAR_ACTION_SENTINEL, ClearableChange};
pub use option::SelectOption;

use super::choice::choice_style;
use crate::sdui::schema::{
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
};
use crate::sdui::{AttrBag, Lazy, RenderSink, render_with_assets};

pub struct Select {
    pub(super) field: Field,
    value: Option<Closure<String>>,
    values: Vec<Closure<String>>,
    values_resolver: Option<Closure<Vec<String>>>,
    options: Vec<SelectOption>,
    options_resolver: Closure<Vec<SelectOption>>,
    options_limit: Option<Closure<usize>>,
    multiple: Closure<bool>,
    searchable: Closure<bool>,
    clearable: Closure<bool>,
    remote_search: Closure<bool>,
    search_value: Closure<String>,
    pub(super) search_target: Option<Closure<String>>,
    pub(super) search_placeholder: Closure<String>,
    pub(super) loading: Closure<bool>,
    pub(super) loading_message: Closure<String>,
    pub(super) empty_options_message: Option<Closure<String>>,
    pub(super) has_more: Closure<bool>,
    pub(super) load_more_action: Option<Closure<String>>,
    pub(super) load_more_label: Closure<String>,
    pub(super) option_label_wrap: Closure<bool>,
    pub(super) option_html: bool,
    pub(super) clear_action_option: Option<Closure<String>>,
    unique_across_items: bool,
    clear_when_not_in_options: bool,
}

impl Select {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::SELECT);
        field.assets = std::mem::take(&mut field.assets).styles([choice_style()]);
        Self {
            field,
            value: None,
            values: Vec::new(),
            values_resolver: None,
            options: Vec::new(),
            options_resolver: Closure::value(Vec::new()),
            options_limit: None,
            multiple: Closure::value(false),
            searchable: Closure::value(false),
            clearable: Closure::value(false),
            remote_search: Closure::value(false),
            search_value: Closure::value(String::new()),
            search_target: None,
            search_placeholder: crate::sdui::i18n::msg("sdui-search"),
            loading: Closure::value(false),
            loading_message: crate::sdui::i18n::msg("sdui-select-loading"),
            empty_options_message: None,
            has_more: Closure::value(false),
            load_more_action: None,
            load_more_label: crate::sdui::i18n::msg("sdui-load-more"),
            option_label_wrap: Closure::value(true),
            option_html: false,
            clear_action_option: None,
            unique_across_items: false,
            clear_when_not_in_options: false,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = Some(value.into_closure());
        self
    }

    pub fn values(mut self, values: impl IntoIterator<Item = impl IntoClosure<String>>) -> Self {
        self.values = values.into_iter().map(IntoClosure::into_closure).collect();
        self
    }

    pub fn values_with(
        mut self,
        values: impl Fn(&ClosureCtx<'_>) -> Vec<String> + Send + Sync + 'static,
    ) -> Self {
        self.values_resolver = Some(Closure::new(values));
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        self.options.extend(options);
        self.sync_option_values();
        self
    }

    pub fn options_with(
        mut self,
        options: impl Fn(&ClosureCtx<'_>) -> Vec<SelectOption> + Send + Sync + 'static,
    ) -> Self {
        self.options_resolver = Closure::new(options);
        self.sync_option_values();
        self
    }

    /// 声明式异步动态选项：Fly 新建页与编辑页在 `mount` 阶段并发拉取所有带 `options_async` 的字段并缓存到本页状态，
    /// 渲染时自动注入，无需业务在 `mount_form` 手写并发查库与 `_meta` JSON 透传。
    #[cfg(feature = "fly")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
    pub fn options_async<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(&crate::sdui::Viewer) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Vec<SelectOption>, crate::fly::ResourceError>>
            + Send
            + 'static,
    {
        self.field.async_options = Some(std::sync::Arc::new(move |input| {
            Box::pin(loader(&input.viewer))
        }));
        self.field.async_options_needs_state = false;
        self.sync_option_values();
        self
    }

    /// 携带当前表单状态与同行作用域的异步动态选项：mount 时按初值加载，配合 `.depends_on([...])` 时在上游字段变化后自动按最新状态重拉。
    #[cfg(feature = "fly")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
    pub fn options_async_with<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(AsyncOptionsInput) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Vec<SelectOption>, crate::fly::ResourceError>>
            + Send
            + 'static,
    {
        self.field.async_options = Some(std::sync::Arc::new(move |input| Box::pin(loader(input))));
        self.field.async_options_needs_state = true;
        self.sync_option_values();
        self
    }

    /// 每次渲染最多输出多少条选项。超出的部分在服务端截断，因此远程搜索的结果集再大也不会整份进 DOM。
    pub fn options_limit(mut self, limit: impl IntoClosure<usize>) -> Self {
        self.options_limit = Some(limit.into_closure());
        self
    }

    /// 超长选项标签在面板里单行截断为省略号；默认换行。
    pub fn without_option_label_wrap(self) -> Self {
        self.without_option_label_wrap_if(true)
    }

    pub fn without_option_label_wrap_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.option_label_wrap = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    /// 选项标签与描述按 HTML 输出。内容先经 `sanitize_html` 白名单清洗，选项来自记录时也不会带入脚本；不调用它时一律转义输出。
    pub fn option_html(mut self) -> Self {
        self.option_html = true;
        self
    }

    pub fn multiple(self) -> Self {
        self.multiple_if(true)
    }

    pub fn multiple_if(mut self, multiple: impl IntoClosure<bool>) -> Self {
        self.multiple = multiple.into_closure();
        self
    }

    pub fn searchable(self) -> Self {
        self.searchable_if(true)
    }

    pub fn searchable_if(mut self, searchable: impl IntoClosure<bool>) -> Self {
        self.searchable = searchable.into_closure();
        self
    }

    /// 有值且可编辑时在触发键右侧显示清除键；不调用时没有清空入口，选项列表里也不会有「未选择」空项。
    pub fn clearable(self) -> Self {
        self.clearable_if(true)
    }

    pub fn clearable_if(mut self, clearable: impl IntoClosure<bool>) -> Self {
        self.clearable = clearable.into_closure();
        self
    }

    /// 在选项列表顶部插入一条标准显式清空哨兵项（值为 `CLEAR_ACTION_SENTINEL`）。
    /// 配合 `ClearableChange::parse` / `ClearableChange::from_field` 区分「留空不改」与「显式清空」，防止批量或局部编辑弹窗里空值误清已有数据。
    pub fn clear_action_option(mut self, label: impl IntoClosure<String>) -> Self {
        self.clear_action_option = Some(label.into_closure());
        self.sync_option_values();
        self
    }

    /// 选项为空时在下拉面板中展示的引导提示（如「请先选择上级分组」）；未设置时展示默认空态。
    pub fn empty_options_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty_options_message = Some(message.into_closure());
        self
    }

    /// 选项来自一个 query：input 是 `OptionsInput { search, page, values }`（声明了 `depends_on` 时附带 `context`），输出 `Collection`，每项带 `value` 与 `label`。
    /// 搜索与「加载更多」到达时由 `FormState::options` / `handle_schema_event` 调用它，结果写进 `<name>:options`。
    pub fn remote(mut self, procedure: impl Into<&'static str>) -> Self {
        self.field.bind_options(procedure.into());
        self.searchable = Closure::value(true);
        self.remote_search = Closure::value(true);
        self.sync_option_values();
        self
    }

    /// 闭包式异步远程搜索：直接读取 `RemoteOptionsQuery` 中的搜索词、分页、已选值与当前表单/同行状态，无需单独注册 procedure。
    pub fn remote_options<F, Fut, E>(mut self, loader: F) -> Self
    where
        F: Fn(super::remote_options::RemoteOptionsQuery) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<super::remote_options::RemoteOptionsPage, E>>
            + Send
            + 'static,
        E: Into<crate::sdui::FieldHookError>,
    {
        self.field.remote_options_loader = Some(std::sync::Arc::new(move |query| {
            let fut = loader(query);
            Box::pin(async move { fut.await.map_err(Into::into) })
        }));
        self.searchable = Closure::value(true);
        self.remote_search = Closure::value(true);
        self.sync_option_values();
        self
    }

    closure_builders! {
        search_value(value: String);
        search_target(target: String) => Some;
        search_placeholder(placeholder: String);
        loading(loading: bool);
        loading_message(message: String);
        has_more(has_more: bool);
        load_more_action(action: String) => Some;
        load_more_label(label: String);
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, selected_values) = self.field.bind_choice_values(
            ctx,
            |ctx| self.multiple.get(ctx),
            |ctx| self.declared_values(ctx),
        );
        if crate::sdui::schema::nested::collecting(ctx) {
            return;
        }
        let (panel_html, panel_assets) = render_with_assets(|s| {
            let ctx = prepared.ctx();
            let multiple = self.multiple.get(&ctx);
            let searchable = self.searchable.get(&ctx);
            let mut options = self.resolved_options(&prepared.name, &ctx);
            let remote = self.field.options_procedure.is_some()
                || self.field.remote_options_loader.is_some();
            if remote {
                options.extend(super::remote_options::loaded(&prepared.name, &ctx));
            }
            let has_more = self.has_more.get(&ctx)
                || (remote && super::remote_options::has_more(&prepared.name, &ctx));
            if self.unique_across_items {
                unique::disable_taken(&mut options, &prepared.name, &ctx, &selected_values);
            }
            if multiple && !options.is_empty() {
                prepared.register_options(options.iter().map(|option| option.value.get(&ctx)));
            }
            let disabled = self.field.is_disabled(&ctx);
            let readonly = self.field.readonly.get(&ctx);
            let placeholder = self.field.placeholder.as_ref().map_or_else(
                || ctx.sdui("sdui-select-placeholder"),
                |text| text.get(&ctx),
            );
            super::select_panel::render_combobox(
                self,
                &ctx,
                super::select_panel::ComboboxState {
                    name: &prepared.name,
                    control: prepared.choice_control_attributes(ChoiceControlKind::Select),
                    list_name: prepared.labelled(AttrBag::new()),
                    search_label: prepared.search_label(),
                    placeholder,
                    selected_values: &selected_values,
                    configured_options: &options,
                    searchable,
                    clearable: self.clearable.get(&ctx),
                    remote_search: self.remote_search.get(&ctx),
                    has_more,
                    search_value: &self.search_text(&prepared.name, &ctx),
                    multiple,
                    wrap_labels: self.option_label_wrap.get(&ctx),
                    option_html: self.option_html,
                    disabled,
                    readonly,
                    interactive: !disabled && !readonly,
                },
                s,
            );
        });
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                s.buf.push_raw(&panel_html);
                s.merge_assets(&panel_assets);
            }),
            FieldChrome::Group,
            None,
            sink,
        );
    }

    /// 合并视图没有取值时的 default：多选优先读 `values_with` / `values`，缺省退回 `value`；单选读 `value`。
    fn declared_values(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        let single = || -> Vec<String> { self.value.iter().map(|value| value.get(ctx)).collect() };
        if !self.multiple.get(ctx) {
            return single();
        }
        if let Some(resolver) = &self.values_resolver {
            return resolver.get(ctx);
        }
        let values: Vec<_> = self.values.iter().map(|value| value.get(ctx)).collect();
        if values.is_empty() { single() } else { values }
    }

    fn search_text(&self, name: &str, ctx: &ClosureCtx<'_>) -> String {
        ctx.get(&format!("{name}:search"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| self.search_value.get(ctx))
    }

    fn resolved_options(&self, name: &str, ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
        let mut options = self.option_source().collect(name, ctx);
        if let Some(limit) = &self.options_limit {
            options.truncate(limit.get(ctx));
        }
        options
    }
}

field_builders!(Select);

#[cfg(test)]
mod tests;
