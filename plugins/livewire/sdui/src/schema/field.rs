use super::prepared::PreparedField;
use super::{Closure, ClosureCtx, ElementKind, IntoClosure, LiveBinding};
use crate::{Assets, Html, HtmlAttributes};

#[derive(Clone, Copy)]
pub(crate) enum FieldChrome {
    Input,
    Boolean,
    Group,
}

#[derive(Clone)]
pub(crate) struct Field {
    pub name: Closure<String>,
    pub state: Option<String>,
    pub label: Option<Closure<String>>,
    pub hidden_label: Closure<bool>,
    pub helper_text: Option<Closure<String>>,
    pub hint: Option<Closure<String>>,
    pub error: Option<Closure<String>>,
    pub attributes: HtmlAttributes,
    pub extra_classes: Vec<Closure<String>>,
    pub extra_attributes: Vec<(Closure<String>, Closure<String>)>,
    pub extra_input_attributes: Vec<(Closure<String>, Closure<String>)>,
    pub required: Closure<bool>,
    pub disabled: Closure<bool>,
    pub readonly: Closure<bool>,
    pub placeholder: Option<Closure<String>>,
    pub prefix: Option<Closure<Html>>,
    pub suffix: Option<Closure<Html>>,
    pub live: Option<LiveBinding>,
    pub debounce: Closure<u64>,
    pub inline: Closure<bool>,
    pub wrapper_data: Closure<String>,
    pub visible: Closure<bool>,
    pub alpine: Vec<(Closure<String>, Closure<String>)>,
    /// 敏感字段不进 store 快照也不带 restore 标记：一次重挂就会把明文写进 DOM，
    /// 再经浏览器脏值回传灌回 field_store。
    pub sensitive: bool,
    pub assets: Assets,
}

impl Field {
    pub fn new(name: impl IntoClosure<String>, kind: ElementKind) -> Self {
        let kinds = match kind {
            ElementKind::TextInput
            | ElementKind::Textarea
            | ElementKind::Select
            | ElementKind::ColorInput => {
                vec![ElementKind::Input, kind]
            }
            _ => vec![kind],
        };
        Self {
            name: name.into_closure(),
            state: None,
            label: None,
            hidden_label: Closure::value(false),
            helper_text: None,
            hint: None,
            error: None,
            attributes: kinds
                .into_iter()
                .fold(HtmlAttributes::new(), |attributes, kind| {
                    attributes.class(kind.default_classes())
                }),
            extra_classes: Vec::new(),
            extra_attributes: Vec::new(),
            extra_input_attributes: Vec::new(),
            required: Closure::value(false),
            disabled: Closure::value(false),
            readonly: Closure::value(false),
            placeholder: None,
            prefix: None,
            suffix: None,
            live: None,
            debounce: Closure::value(150),
            inline: Closure::value(false),
            wrapper_data: Closure::value("{}".to_string()),
            visible: Closure::value(true),
            alpine: Vec::new(),
            sensitive: false,
            assets: Assets::default(),
        }
    }

    pub fn prepare<'a>(&self, context: &ClosureCtx<'a>) -> PreparedField<'a> {
        PreparedField::new(self.clone(), context)
    }

    pub fn bind<'a>(
        &self,
        value: &Closure<String>,
        context: &ClosureCtx<'a>,
    ) -> (PreparedField<'a>, String) {
        let prepared = self.prepare(context);
        let authored = value.get(&prepared.ctx());
        // FieldStore 是 morph 后的真源；authored 只在 store 没有该字段时作为 default。
        let value = bind_text(&prepared, authored);
        (prepared.with_state(value.clone()), value)
    }

    pub fn bind_bool<'a>(
        &self,
        value: &Closure<bool>,
        context: &ClosureCtx<'a>,
    ) -> (PreparedField<'a>, bool) {
        let prepared = self.prepare(context);
        let authored = value.get(&prepared.ctx());
        let value = bind_flag(&prepared, authored);
        (
            prepared.with_state(if value { "true" } else { "false" }),
            value,
        )
    }
}

fn bind_text(prepared: &PreparedField<'_>, authored: String) -> String {
    match prepared.ctx().get(&prepared.name) {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        Some(serde_json::Value::Bool(flag)) => flag.to_string(),
        _ => authored,
    }
}

fn bind_flag(prepared: &PreparedField<'_>, authored: bool) -> bool {
    match prepared.ctx().get(&prepared.name) {
        Some(serde_json::Value::Bool(flag)) => *flag,
        Some(serde_json::Value::String(text)) => text == "true" || text == "1" || text == "on",
        Some(serde_json::Value::Number(number)) => number.as_u64() == Some(1),
        _ => authored,
    }
}
