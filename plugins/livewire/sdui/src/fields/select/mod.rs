//! Select 字段。原生 `<select>` 与可搜索 combobox 是同一份选项配置的两条渲染路径：
//! 声明了搜索、加载或分页时走面板，其余情况走原生控件。

mod native;
mod option;

pub use option::SelectOption;

use super::choice::choice_style;
use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure, PreparedField,
};
use crate::Html;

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
    pub(super) wrap_option_labels: Closure<bool>,
    pub(super) trusted_option_html: bool,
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
            search_placeholder: Closure::value("Search".to_string()),
            loading: Closure::value(false),
            loading_message: Closure::value("Loading options".to_string()),
            has_more: Closure::value(false),
            load_more_action: None,
            load_more_label: Closure::value("Load more".to_string()),
            wrap_option_labels: Closure::value(true),
            trusted_option_html: false,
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

    /// 每次渲染最多输出多少条选项。超出的部分在服务端截断，
    /// 因此远程搜索的结果集再大也不会整份进 DOM。
    pub fn options_limit(mut self, limit: impl IntoClosure<usize>) -> Self {
        self.options_limit = Some(limit.into_closure());
        self
    }

    /// 选项标签是否换行，默认换行。关掉后超长标签在面板里截断成省略号。
    pub fn wrap_option_labels(self) -> Self {
        self.wrap_option_labels_if(true)
    }

    pub fn wrap_option_labels_if(mut self, wrap: impl IntoClosure<bool>) -> Self {
        self.wrap_option_labels = wrap.into_closure();
        self
    }

    /// 显式放弃选项文案的转义，只在可搜索面板生效。标签与描述会原样进入 DOM，
    /// 调用方要自己保证内容不含用户输入；不调用它时一律经 `Html::text`。
    pub fn trusted_option_html(mut self) -> Self {
        self.trusted_option_html = true;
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

    pub fn remote_search(mut self) -> Self {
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

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let multiple = self.multiple.get(&prepared.ctx());
        let selected_values = self.selected_values(&prepared, multiple);
        let prepared = prepared.with_state(selected_values.join(","));
        let ctx = prepared.ctx();
        let searchable = self.searchable.get(&ctx);
        let options = self.resolved_options(&ctx);
        if searchable || self.loading.get(&ctx) || self.has_more.get(&ctx) {
            let panel = super::select_panel::render_combobox(
                self,
                &ctx,
                super::select_panel::ComboboxState {
                    name: &prepared.name,
                    control: prepared.control_attributes(),
                    selected_values: &selected_values,
                    configured_options: &options,
                    searchable,
                    remote_search: self.remote_search.get(&ctx),
                    search_value: &self.search_text(&prepared.name, &ctx),
                    multiple,
                    wrap_labels: self.wrap_option_labels.get(&ctx),
                    trusted_html: self.trusted_option_html,
                },
            );
            return prepared.wrap(panel, FieldChrome::Group, None);
        }
        let control = native::render(
            &ctx,
            native::NativeState {
                name: &prepared.name,
                control: prepared.control_attributes(),
                placeholder: self.field.placeholder.as_ref().map(|text| text.get(&ctx)),
                selected_values: &selected_values,
                options: &options,
                multiple,
            },
        );
        prepared.wrap(control, FieldChrome::Input, None)
    }

    /// 已选值。多选先读 `values`，单选先读 `value`，两者都没声明时回落到 FieldStore，
    /// 因此字符串与数组两种存法都能选中。
    fn selected_values(&self, prepared: &PreparedField<'_>, multiple: bool) -> Vec<String> {
        let ctx = prepared.ctx();
        if multiple {
            let mut values: Vec<_> = self.values.iter().map(|value| value.get(&ctx)).collect();
            if values.is_empty() {
                if let Some(value) = &self.value {
                    values.push(value.get(&ctx));
                }
            }
            return values;
        }
        if let Some(value) = &self.value {
            return vec![value.get(&ctx)];
        }
        match ctx.get(&prepared.name) {
            Some(serde_json::Value::String(value)) => vec![value.clone()],
            Some(serde_json::Value::Array(values)) => values
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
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
