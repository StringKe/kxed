//! Mentions 字段：多行文本里输入前缀字符（默认 `@`）时弹出候选，字段值仍是整段纯文本。
//! 光标处的查询词由浏览器插件写进 `{name}:mention`，服务端按它渲染候选，插入文本也由插件完成，因为只有浏览器知道光标位置。

#[cfg(test)]
mod tests;

use super::autocomplete::listbox::{self, ListOption, POPUP, ROOT};
use super::remote_options;
use crate::sdui::schema::{
    field::{Field, FieldChrome, OptionsTrigger},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink};

const MENTIONS: ElementKind = ElementKind::input_control("kxed-mentions");

#[derive(Clone)]
pub struct MentionOption {
    value: Closure<String>,
    label: Option<Closure<String>>,
    prefix: Option<char>,
    disabled: Closure<bool>,
}

impl MentionOption {
    /// `value` 是插入到文本里前缀之后的内容，`label` 只用于候选展示。
    pub fn new(value: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: None,
            prefix: None,
            disabled: Closure::value(false),
        }
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    /// 只在这个前缀下出现，例如 `#` 话题与 `@` 用户共用一个字段。缺省时所有前缀下都参与匹配。
    pub fn prefix(mut self, prefix: char) -> Self {
        self.prefix = Some(prefix);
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

/// 光标处的提及查询：前缀字符加前缀之后已输入的文字。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionQuery {
    pub prefix: char,
    pub text: String,
}

impl MentionQuery {
    /// 从 `{name}:mention` 解析当前查询，`name` 是限定后的字段名。远程候选闭包用它决定取什么数据。
    pub fn read(ctx: &ClosureCtx<'_>, name: &str) -> Option<Self> {
        let raw = listbox::store_text(ctx, &format!("{name}:mention"));
        let mut chars = raw.chars();
        let prefix = chars.next()?;
        Some(Self {
            prefix,
            text: chars.as_str().to_string(),
        })
    }
}

pub struct Mentions {
    pub(super) field: Field,
    value: Closure<String>,
    rows: Closure<u16>,
    prefixes: Vec<char>,
    options: Vec<MentionOption>,
    options_resolver: Option<Closure<Vec<MentionOption>>>,
    limit: Closure<usize>,
    loading: Closure<bool>,
    loading_message: Closure<String>,
    empty_message: Closure<String>,
    list_label: Closure<String>,
}

impl Mentions {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, MENTIONS);
        field.assets = std::mem::take(&mut field.assets).styles([listbox::picker_style()]);
        Self {
            field,
            value: Closure::value(String::new()),
            rows: Closure::value(4),
            prefixes: vec!['@'],
            options: Vec::new(),
            options_resolver: None,
            limit: Closure::value(8),
            loading: Closure::value(false),
            loading_message: crate::sdui::i18n::msg("sdui-loading"),
            empty_message: crate::sdui::i18n::msg("sdui-mentions-empty"),
            list_label: crate::sdui::i18n::msg("sdui-mentions"),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn rows(mut self, rows: impl IntoClosure<u16>) -> Self {
        self.rows = rows.into_closure();
        self
    }

    /// 触发候选的前缀字符，整体替换默认的 `@`。
    pub fn prefixes(mut self, prefixes: impl IntoIterator<Item = char>) -> Self {
        self.prefixes = prefixes.into_iter().collect();
        self
    }

    /// 静态候选。服务端按前缀与查询词做大小写无关的子串过滤。
    pub fn options(mut self, options: impl IntoIterator<Item = MentionOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// 远程候选：闭包经 `MentionQuery::read` 取当前查询，返回已过滤的结果，服务端不做二次过滤。
    pub fn options_with(
        mut self,
        options: impl Fn(&ClosureCtx<'_>) -> Vec<MentionOption> + Send + Sync + 'static,
    ) -> Self {
        self.options_resolver = Some(Closure::new(options));
        self
    }

    /// 候选来自一个 query：提及查询（去掉前缀字符的文本）变化时 `FormState::options` 以 `OptionsInput { search, page: 1 }` 调用它。
    pub fn remote(mut self, procedure: impl Into<&'static str>) -> Self {
        self.field.bind_options(procedure.into());
        self.field.options_trigger = OptionsTrigger::Mention;
        let name = self.field.name.clone();
        self.options_with(move |ctx| {
            remote_options::pairs(&name, ctx)
                .into_iter()
                .map(|(value, label)| MentionOption::new(value).label(label))
                .collect()
        })
    }

    pub fn limit(mut self, limit: impl IntoClosure<usize>) -> Self {
        self.limit = limit.into_closure();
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

    pub fn list_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.list_label = label.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_form_widgets(sink);
        let (prepared, text) = self.field.bind(&self.value, ctx);
        let list_id = listbox::list_id(&prepared.name);
        let (textarea_attrs, root_attrs, query_input_attrs, popup_data) = {
            let ctx = prepared.ctx();
            let interactive = self.field.is_interactive(&ctx);
            let query = MentionQuery::read(&ctx, &prepared.name)
                .filter(|query| interactive && self.prefixes.contains(&query.prefix));
            let mut control = prepared.control_attributes();
            if interactive {
                control = control
                    .role("combobox")
                    .aria("controls", &list_id)
                    .aria("haspopup", "listbox")
                    .aria("autocomplete", "list")
                    .aria("multiline", "true")
                    .aria("expanded", query.is_some().to_string())
                    .data("livecell-combobox", &list_id);
            }
            let textarea_attrs = control
                .id(&prepared.name)
                .name(&prepared.name)
                .attr("rows", self.rows.get(&ctx).to_string());
            let mut root_attrs = AttrBag::new().class(ROOT.default_classes());
            let (query_input_attrs, popup_data) = if interactive {
                let prefixes: String = self.prefixes.iter().collect();
                let query_target = format!("field:{}:mention", ctx.item_path(&prepared.name));
                root_attrs = root_attrs.data("livecell-mentions", prefixes);
                let q_attrs = AttrBag::new()
                    .id(format!("{}-mention", prepared.name))
                    .attr("type", "hidden")
                    .attr("value", query.as_ref().map(query_text).unwrap_or_default())
                    .data("livecell-model", query_target)
                    .data("livecell-events", "input")
                    .data(
                        "livecell-debounce",
                        self.field.debounce.get(&ctx).as_millis().to_string(),
                    )
                    .data("kxed-mention-query", "");
                let options = query
                    .as_ref()
                    .map(|query| self.resolved(&ctx, query))
                    .unwrap_or_default();
                let status = if query.is_none() {
                    None
                } else if self.loading.get(&ctx) {
                    Some(self.loading_message.get(&ctx))
                } else if options.is_empty() {
                    Some(self.empty_message.get(&ctx))
                } else {
                    None
                };
                let popup = MentionPopup {
                    hidden: query.is_none(),
                    list_label: self.list_label.get(&ctx),
                    options,
                    status,
                };
                (Some(q_attrs), Some(popup))
            } else {
                (None, None)
            };
            (textarea_attrs, root_attrs, query_input_attrs, popup_data)
        };
        let list_id_ref = list_id.as_str();
        prepared.wrap(
            view! {
                <div ..root_attrs>
                    <textarea ..textarea_attrs>{text.as_str()}</textarea>
                    @match &query_input_attrs {
                        Some(q_attrs) => { <input ..q_attrs> },
                        None => {},
                    }
                    @match &popup_data {
                        Some(popup) => { {Lazy::new(|s: &mut RenderSink<'_>| render_mention_popup(popup, list_id_ref, s))} },
                        None => {},
                    }
                </div>
            },
            FieldChrome::Group,
            None,
            sink,
        );
    }

    fn resolved(&self, ctx: &ClosureCtx<'_>, query: &MentionQuery) -> Vec<(String, String, bool)> {
        let resolve = |option: &MentionOption| {
            let value = option.value.get(ctx);
            let label = option
                .label
                .as_ref()
                .map(|label| label.get(ctx))
                .unwrap_or_else(|| value.clone());
            (value, label, option.disabled.get(ctx))
        };
        let needle = query.text.to_lowercase();
        let mut options: Vec<_> = self
            .options
            .iter()
            .filter(|option| option.prefix.is_none_or(|prefix| prefix == query.prefix))
            .map(resolve)
            .filter(|(value, label, _)| {
                value.to_lowercase().contains(&needle) || label.to_lowercase().contains(&needle)
            })
            .collect();
        if let Some(resolver) = &self.options_resolver {
            options.extend(resolver.get(ctx).iter().map(resolve));
        }
        options.truncate(self.limit.get(ctx));
        options
    }
}

struct MentionPopup {
    hidden: bool,
    list_label: String,
    options: Vec<(String, String, bool)>,
    status: Option<String>,
}

/// 没有查询时浮层整体 hidden：可见性完全由服务端决定，插件清空查询词后下一次渲染即收起。
fn render_mention_popup(popup: &MentionPopup, list_id: &str, sink: &mut RenderSink<'_>) {
    let class = POPUP.default_classes();
    sink.render(view! {
        <div class=class hidden=popup.hidden>
            {Lazy::new(|s: &mut RenderSink<'_>| {
                listbox::listbox(
                    list_id,
                    &popup.list_label,
                    |s2| {
                        for (index, (value, label, disabled)) in popup.options.iter().enumerate() {
                            // 插入值挂在选项上，由浏览器插件在光标处替换查询词；选项本身不发服务端调用。
                            ListOption {
                                id: listbox::option_id(list_id, index),
                                key: format!("option:{list_id}:{value}"),
                                label,
                                selected: false,
                                disabled: *disabled,
                                action: None,
                                close: false,
                                data: vec![("kxed-mention-value", value.clone())],
                            }
                            .render(s2);
                        }
                    },
                    s,
                );
            })}
            @match &popup.status {
                Some(status) => { {Lazy::new(|s: &mut RenderSink<'_>| listbox::status(status, s))} },
                None => {},
            }
        </div>
    });
}

fn query_text(query: &MentionQuery) -> String {
    format!("{}{}", query.prefix, query.text)
}

field_builders!(Mentions);
