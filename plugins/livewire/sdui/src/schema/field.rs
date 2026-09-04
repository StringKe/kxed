//! 字段通用外壳：`Field` 承载所有字段共用的 chrome 状态，`FieldChrome` 决定排版形态。

use super::prepared::PreparedField;
use super::{Closure, ClosureCtx, ElementKind, IntoClosure, LiveBinding};
use crate::{Assets, Html, HtmlAttributes};

/// 字段外壳的排版形态，传给 `PreparedField::wrap` 决定 label 与控件的相对位置。
/// `Input` 额外套一层 kxed-input-wrap 以承载 prefix 与 suffix，`Boolean` 把 label 放在控件之后。
#[derive(Clone, Copy)]
pub enum FieldChrome {
    Input,
    Boolean,
    Group,
}

/// 字段的通用 chrome 载体，本身不是字段：它只持有 label、helper、校验、live 绑定与
/// 可见性这类所有字段共用的状态，控件 HTML 由持有它的组件自己渲染。
/// 自定义字段把它作为名为 `field` 的成员，再用 `field_builders!` 生成链式 builder。
#[derive(Clone)]
#[non_exhaustive]
pub struct Field {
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
    /// 外部唯一的构造入口：`kind` 决定控件默认 class，
    /// `ElementKind::input_control` 声明的槽位会先叠加 `ElementKind::INPUT` 基类。
    pub fn new(name: impl IntoClosure<String>, kind: ElementKind) -> Self {
        let base = kind.has_input_base().then_some(ElementKind::INPUT);
        Self {
            name: name.into_closure(),
            state: None,
            label: None,
            hidden_label: Closure::value(false),
            helper_text: None,
            hint: None,
            error: None,
            attributes: base
                .into_iter()
                .chain([kind])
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

    /// 解析出本次渲染用的 `PreparedField`：限定字段名并补上 context 里的校验错误。
    /// 不读取字段值的组件用它，读值的组件用 `bind` 或 `bind_bool`。
    pub fn prepare<'a>(&self, context: &ClosureCtx<'a>) -> PreparedField<'a> {
        PreparedField::new(self.clone(), context)
    }

    /// 解析并取文本值：FieldStore 里已有的值优先，没有才用 `value` 声明的 default。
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

    /// 布尔字段版本的 `bind`，把 store 里的字符串与数字按 checkbox 语义归一成 bool。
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
