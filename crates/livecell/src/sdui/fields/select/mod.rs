//! Select 字段。原生 `<select>` 与可搜索 combobox 是同一份选项配置的两条渲染路径：声明了搜索、加载或分页时走面板，其余情况走原生控件。

mod native;
mod option;

pub use option::SelectOption;

use super::choice::choice_style;
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlAttributes};

pub struct Select {
    pub(super) field: Field,
    value: Option<Closure<String>>,
    values: Vec<Closure<String>>,
    options: Vec<SelectOption>,
    options_resolver: Closure<Vec<SelectOption>>,
    options_limit: Option<Closure<usize>>,
    multiple: Closure<bool>,
    searchable: Closure<bool>,
    remote_search: Closure<bool>,
    search_value: Closure<String>,
    pub(super) search_target: Option<Closure<String>>,
    pub(super) search_placeholder: Closure<String>,
    pub(super) loading: Closure<bool>,
    pub(super) loading_message: Closure<String>,
    pub(super) has_more: Closure<bool>,
    pub(super) load_more_action: Option<Closure<String>>,
    pub(super) load_more_label: Closure<String>,
    pub(super) option_label_wrap: Closure<bool>,
    pub(super) option_html: bool,
}

impl Select {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::SELECT);
        field.assets = std::mem::take(&mut field.assets).styles([choice_style()]);
        Self {
            field,
            value: None,
            values: Vec::new(),
            options: Vec::new(),
            options_resolver: Closure::value(Vec::new()),
            options_limit: None,
            multiple: Closure::value(false),
            searchable: Closure::value(false),
            remote_search: Closure::value(false),
            search_value: Closure::value(String::new()),
            search_target: None,
            search_placeholder: crate::sdui::i18n::msg("sdui-search"),
            loading: Closure::value(false),
            loading_message: crate::sdui::i18n::msg("sdui-select-loading"),
            has_more: Closure::value(false),
            load_more_action: None,
            load_more_label: crate::sdui::i18n::msg("sdui-load-more"),
            option_label_wrap: Closure::value(true),
            option_html: false,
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

    pub fn options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        self.options.extend(options);
        self
    }

    pub fn options_with(
        mut self,
        options: impl Fn(&ClosureCtx<'_>) -> Vec<SelectOption> + Send + Sync + 'static,
    ) -> Self {
        self.options_resolver = Closure::new(options);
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

    /// 选项标签与描述按 HTML 输出，只在可搜索面板生效。内容先经 `sanitize_html` 白名单清洗，选项来自记录时也不会带入脚本；不调用它时一律经 `Html::text`。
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

    /// 选项来自一个 query：input 是 `OptionsInput { search, page, values }`，输出 `Collection`，每项带 `value` 与 `label`。
    /// 搜索与「加载更多」到达时由 `FormState::options` 调用它，结果写进 `<name>:options`。
    pub fn remote(mut self, procedure: impl Into<&'static str>) -> Self {
        self.field.bind_options(procedure.into());
        self.searchable = Closure::value(true);
        self.remote_search = Closure::value(true);
        self
    }

    pub fn search_value(mut self, value: impl IntoClosure<String>) -> Self {
        self.search_value = value.into_closure();
        self
    }

    pub fn search_target(mut self, target: impl IntoClosure<String>) -> Self {
        self.search_target = Some(target.into_closure());
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.search_placeholder = placeholder.into_closure();
        self
    }

    pub fn loading(mut self, loading: impl IntoClosure<bool>) -> Self {
        self.loading = loading.into_closure();
        self
    }

    pub fn loading_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.loading_message = message.into_closure();
        self
    }

    pub fn has_more(mut self, has_more: impl IntoClosure<bool>) -> Self {
        self.has_more = has_more.into_closure();
        self
    }

    pub fn load_more_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.load_more_action = Some(action.into_closure());
        self
    }

    pub fn load_more_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.load_more_label = label.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, selected_values) =
            self.field.bind_values(ctx, |ctx| self.declared_values(ctx));
        let ctx = prepared.ctx();
        let multiple = self.multiple.get(&ctx);
        let searchable = self.searchable.get(&ctx);
        let mut options = self.resolved_options(&ctx);
        let remote = self.field.options_procedure.is_some();
        if remote {
            options.extend(super::remote_options::loaded(&prepared.name, &ctx));
        }
        let has_more = self.has_more.get(&ctx)
            || (remote && super::remote_options::has_more(&prepared.name, &ctx));
        if searchable || self.loading.get(&ctx) || has_more {
            let panel = super::select_panel::render_combobox(
                self,
                &ctx,
                super::select_panel::ComboboxState {
                    name: &prepared.name,
                    control: prepared.control_attributes(),
                    list_name: prepared.labelled(HtmlAttributes::new()),
                    search_label: prepared.search_label(),
                    selected_values: &selected_values,
                    configured_options: &options,
                    searchable,
                    remote_search: self.remote_search.get(&ctx),
                    has_more,
                    search_value: &self.search_text(&prepared.name, &ctx),
                    multiple,
                    wrap_labels: self.option_label_wrap.get(&ctx),
                    option_html: self.option_html,
                    interactive: self.field.is_interactive(&ctx),
                },
            );
            return prepared.wrap(panel, FieldChrome::Group, None);
        }
        if multiple {
            prepared.register_options(options.iter().map(|option| option.value.get(&ctx)));
        }
        let control = native::render(
            &ctx,
            native::NativeState {
                name: &prepared.name,
                control: prepared.choice_control_attributes(ChoiceControlKind::Select),
                placeholder: self.field.placeholder.as_ref().map_or_else(
                    || ctx.sdui("sdui-select-placeholder"),
                    |text| text.get(&ctx),
                ),
                selected_values: &selected_values,
                options: &options,
                multiple,
                required: self.field.is_required(&ctx),
            },
        );
        prepared.wrap(control, FieldChrome::Input, None)
    }

    /// 合并视图没有取值时的 default：多选读 `values`，缺省时退回 `value`；单选读 `value`。
    fn declared_values(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        let single = || -> Vec<String> { self.value.iter().map(|value| value.get(ctx)).collect() };
        if !self.multiple.get(ctx) {
            return single();
        }
        let values: Vec<_> = self.values.iter().map(|value| value.get(ctx)).collect();
        if values.is_empty() {
            single()
        } else {
            values
        }
    }

    fn search_text(&self, name: &str, ctx: &ClosureCtx<'_>) -> String {
        ctx.get(&format!("{name}:search"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| self.search_value.get(ctx))
    }

    fn resolved_options(&self, ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
        let mut options = self.options.clone();
        options.extend(self.options_resolver.get(ctx));
        if let Some(limit) = &self.options_limit {
            options.truncate(limit.get(ctx));
        }
        options
    }
}

field_builders!(Select);
