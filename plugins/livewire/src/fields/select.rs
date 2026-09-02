use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlOption, HtmlSelect, ToHtml};

#[derive(Clone)]
pub struct SelectOption {
    pub(super) value: Closure<String>,
    pub(super) label: Closure<String>,
    pub(super) disabled: Closure<bool>,
}

impl SelectOption {
    pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: label.into_closure(),
            disabled: Closure::value(false),
        }
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }
}

pub struct Select {
    pub(super) field: Field,
    value: Option<Closure<String>>,
    values: Vec<Closure<String>>,
    options: Vec<SelectOption>,
    options_resolver: Closure<Vec<SelectOption>>,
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
}

impl Select {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::Select),
            value: None,
            values: Vec::new(),
            options: Vec::new(),
            options_resolver: Closure::value(Vec::new()),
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
        let selected_values = if multiple {
            let mut values: Vec<_> = self
                .values
                .iter()
                .map(|value| value.get(&prepared.ctx()))
                .collect();
            if values.is_empty() {
                if let Some(value) = &self.value {
                    values.push(value.get(&prepared.ctx()));
                }
            }
            values
        } else if let Some(value) = &self.value {
            vec![value.get(&prepared.ctx())]
        } else {
            match prepared.ctx().get(&prepared.name) {
                Some(serde_json::Value::String(value)) => vec![value.clone()],
                Some(serde_json::Value::Array(values)) => values
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect(),
                _ => Vec::new(),
            }
        };
        let prepared = prepared.with_state(selected_values.join(","));
        let ctx = prepared.ctx();
        let searchable = self.searchable.get(&ctx);
        let remote_search = self.remote_search.get(&ctx);
        let search_key = format!("{}:search", prepared.name);
        let search_value = ctx
            .get(&search_key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| self.search_value.get(&ctx));
        let mut configured_options = self.options.clone();
        configured_options.extend(self.options_resolver.get(&ctx));
        if searchable || self.loading.get(&ctx) || self.has_more.get(&ctx) {
            let panel = super::select_panel::render_combobox(
                self,
                &ctx,
                super::select_panel::ComboboxState {
                    name: &prepared.name,
                    control: prepared.control_attributes(),
                    selected_values: &selected_values,
                    configured_options: &configured_options,
                    searchable,
                    remote_search,
                    search_value: &search_value,
                    multiple,
                },
            );
            return prepared.wrap(panel, FieldChrome::Group, None);
        }
        let mut options = Vec::new();
        if let Some(placeholder) = &self.field.placeholder {
            if !multiple {
                options.push(
                    HtmlOption::new()
                        .value("")
                        .child(Html::text(&placeholder.get(&ctx)))
                        .to_html(),
                );
            }
        }
        for option in &configured_options {
            let value = option.value.get(&ctx);
            let label = option.label.get(&ctx);
            let mut element = HtmlOption::new()
                .value(&value)
                .data("livewire-key", format!("option:{}:{value}", prepared.name));
            if selected_values.iter().any(|selected| selected == &value) {
                element = element.selected();
            }
            if option.disabled.get(&ctx) {
                element = element.disabled();
            }
            options.push(element.child(Html::text(&label)).to_html());
        }
        let mut select = HtmlSelect::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .name(&prepared.name);
        if multiple {
            select = select.multiple().data("livewire-value", "array");
        }
        prepared.wrap(select.children(options).to_html(), FieldChrome::Input, None)
    }
}

field_builders!(Select);
