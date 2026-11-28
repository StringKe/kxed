//! Autocomplete 字段：自由文本输入加服务端建议浮层。
//! 与 `TextInput::datalist` 的区别是浮层由服务端渲染成 listbox，选项样式、加载态与键盘导航都在框架控制内，不依赖浏览器原生补全。

pub(super) mod listbox;
#[cfg(test)]
mod tests;

use super::remote_options;
use crate::sdui::schema::{
    field::{Field, FieldChrome, OptionsTrigger},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure, LiveBinding,
};
use crate::sdui::{Html, HtmlDiv, HtmlInput, ToHtml};
use listbox::{ListOption, CLOSE_ON_PICK, OPEN_SCOPE, POPUP, ROOT};

const AUTOCOMPLETE: ElementKind = ElementKind::input_control("kxed-autocomplete");

#[derive(Clone)]
pub struct AutocompleteOption {
    value: Closure<String>,
    label: Option<Closure<String>>,
    disabled: Closure<bool>,
}

impl AutocompleteOption {
    pub fn new(value: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: None,
            disabled: Closure::value(false),
        }
    }

    /// 浮层里展示的文字。缺省时展示取值本身；选中后写回输入框的始终是取值。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }
}

struct Resolved {
    value: String,
    label: String,
    disabled: bool,
}

pub struct Autocomplete {
    pub(super) field: Field,
    value: Closure<String>,
    suggestions: Vec<AutocompleteOption>,
    options_resolver: Option<Closure<Vec<AutocompleteOption>>>,
    limit: Closure<usize>,
    min_chars: Closure<usize>,
    loading: Closure<bool>,
    loading_message: Closure<String>,
    empty_message: Closure<String>,
    list_label: Closure<String>,
}

impl Autocomplete {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, AUTOCOMPLETE);
        // 建议由服务端按当前文本计算，没有 input 绑定浮层就永远停在 mount 时那一版。
        field.live = Some(LiveBinding::input());
        field.wrapper_data = Closure::value(OPEN_SCOPE.to_string());
        field.assets = std::mem::take(&mut field.assets).styles([listbox::picker_style()]);
        Self {
            field,
            value: Closure::value(String::new()),
            suggestions: Vec::new(),
            options_resolver: None,
            limit: Closure::value(10),
            min_chars: Closure::value(1),
            loading: Closure::value(false),
            loading_message: crate::sdui::i18n::msg("sdui-autocomplete-loading"),
            empty_message: crate::sdui::i18n::msg("sdui-autocomplete-empty"),
            list_label: crate::sdui::i18n::msg("sdui-autocomplete-list"),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 静态建议。服务端按当前文本做大小写无关的子串过滤，再按 `limit` 截断。
    pub fn suggestions(
        mut self,
        suggestions: impl IntoIterator<Item = AutocompleteOption>,
    ) -> Self {
        self.suggestions.extend(suggestions);
        self
    }

    /// 远程建议：闭包从 `ctx.state()` 读当前文本，返回已过滤的结果，服务端不做二次过滤。
    /// 异步取数在组件的 event 里完成，闭包只读取取回的结果。
    pub fn options_with(
        mut self,
        options: impl Fn(&ClosureCtx<'_>) -> Vec<AutocompleteOption> + Send + Sync + 'static,
    ) -> Self {
        self.options_resolver = Some(Closure::new(options));
        self
    }

    /// 建议来自一个 query：输入框文本变化时 `FormState::options` 以 `OptionsInput { search: 文本, page: 1 }` 调用它，取回的 `value` 与 `label` 作为建议，服务端不做二次过滤。
    pub fn remote(mut self, procedure: impl Into<&'static str>) -> Self {
        self.field.bind_options(procedure.into());
        self.field.options_trigger = OptionsTrigger::Text;
        let name = self.field.name.clone();
        self.options_with(move |ctx| {
            remote_options::pairs(&name, ctx)
                .into_iter()
                .map(|(value, label)| AutocompleteOption::new(value).label(label))
                .collect()
        })
    }

    pub fn limit(mut self, limit: impl IntoClosure<usize>) -> Self {
        self.limit = limit.into_closure();
        self
    }

    /// 文本少于这么多字符时不展示建议，默认 1。
    pub fn min_chars(mut self, min_chars: impl IntoClosure<usize>) -> Self {
        self.min_chars = min_chars.into_closure();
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

    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty_message = message.into_closure();
        self
    }

    /// listbox 的可访问名称。
    pub fn list_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.list_label = label.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, text) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let interactive = self.field.is_interactive(&ctx);
        let list_id = listbox::list_id(&prepared.name);
        let mut control = prepared.control_attributes();
        if interactive {
            control = listbox::combobox(control, &list_id)
                .aria("autocomplete", "list")
                .attr("x-on:input", "open = true")
                .attr("x-on:keydown.down", "open = true");
        }
        let input = HtmlInput::new()
            .with_attributes(control)
            .id(&prepared.name)
            .r#type("text")
            .name(&prepared.name)
            .autocomplete("off")
            .value(&text);
        let mut root = HtmlDiv::new().class(ROOT.default_classes()).child(input);
        if interactive {
            let target = ctx.item_path(&prepared.name);
            root = root
                .attr("x-on:click.outside", "open = false")
                .attr("x-on:keydown.escape", "escape($event)")
                .child(self.popup(&ctx, &list_id, &target, &text));
        }
        prepared.wrap(root.to_html(), FieldChrome::Group, None)
    }

    fn popup(&self, ctx: &ClosureCtx<'_>, list_id: &str, target: &str, text: &str) -> Html {
        let enough = text.chars().count() >= self.min_chars.get(ctx);
        let options = if enough {
            self.resolved(ctx, text)
        } else {
            Vec::new()
        };
        let items = options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let params = serde_json::to_string(&[target, option.value.as_str()])
                    .expect("autocomplete option params serialize");
                ListOption {
                    id: listbox::option_id(list_id, index),
                    key: format!("option:{list_id}:{}", option.value),
                    label: &option.label,
                    selected: option.value == text,
                    disabled: option.disabled,
                    action: Some((crate::sdui::FIELD_SELECT, params)),
                    close: true,
                    data: Vec::new(),
                }
                .render()
            })
            .collect();
        let mut popup = listbox::slide_motion(HtmlDiv::new())
            .class(POPUP.default_classes())
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr("x-on:click", CLOSE_ON_PICK)
            .child(listbox::listbox(list_id, &self.list_label.get(ctx), items));
        if self.loading.get(ctx) {
            popup = popup.child(listbox::status(&self.loading_message.get(ctx)));
        } else if enough && options.is_empty() {
            popup = popup.child(listbox::status(&self.empty_message.get(ctx)));
        }
        popup.to_html()
    }

    fn resolved(&self, ctx: &ClosureCtx<'_>, text: &str) -> Vec<Resolved> {
        let resolve = |option: &AutocompleteOption| {
            let value = option.value.get(ctx);
            let label = option
                .label
                .as_ref()
                .map(|label| label.get(ctx))
                .unwrap_or_else(|| value.clone());
            Resolved {
                value,
                label,
                disabled: option.disabled.get(ctx),
            }
        };
        let needle = text.to_lowercase();
        let mut options: Vec<Resolved> = self
            .suggestions
            .iter()
            .map(resolve)
            .filter(|option| option.label.to_lowercase().contains(&needle))
            .collect();
        if let Some(resolver) = &self.options_resolver {
            options.extend(resolver.get(ctx).iter().map(resolve));
        }
        options.truncate(self.limit.get(ctx));
        options
    }
}

field_builders!(Autocomplete);
