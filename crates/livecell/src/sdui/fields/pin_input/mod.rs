//! PinInput 字段：length 个单字符输入框加一个承载整值的隐藏载体。
//! 跳格、退格与粘贴分发由 browser runtime 的 pin-mask 插件完成；inputmode 与 pattern 只是提示，长度与字符集由服务端规则判定。

pub(in crate::sdui::fields) mod carrier;
#[cfg(test)]
mod tests;

use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, MessageArg, RenderSink, RenderSsr, view};
use serde_json::Value;
use std::sync::Arc;

const CELL: ElementKind = ElementKind::input_control("kxed-pin-cell");
const GROUP: ElementKind = ElementKind::new("kxed-pin-input");
const LENGTH_RULE: &str = "pin_length";
const CHARSET_RULE: &str = "pin_charset";

type CellLabel = Arc<dyn Fn(usize, usize) -> String + Send + Sync>;

/// 每一格接受的字符集。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinInputType {
    Number,
    Alphanumeric,
}

impl PinInputType {
    fn accepts(self, character: char) -> bool {
        match self {
            Self::Number => character.is_ascii_digit(),
            Self::Alphanumeric => character.is_ascii_alphanumeric(),
        }
    }

    fn token(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Alphanumeric => "alphanumeric",
        }
    }

    fn inputmode(self) -> &'static str {
        match self {
            Self::Number => "numeric",
            Self::Alphanumeric => "text",
        }
    }

    fn pattern(self) -> &'static str {
        match self {
            Self::Number => "[0-9]",
            Self::Alphanumeric => "[A-Za-z0-9]",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::Number => "sdui-rule-digits",
            Self::Alphanumeric => "sdui-rule-alpha-num",
        }
    }
}

pub struct PinInput {
    pub(super) field: Field,
    value: Closure<String>,
    length: usize,
    input_type: PinInputType,
    masked: bool,
    one_time_code: Closure<bool>,
    cell_label: Option<CellLabel>,
}

impl PinInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, CELL);
        field.assets = std::mem::take(&mut field.assets).styles([carrier::style()]);
        let mut pin = Self {
            field,
            value: Closure::value(String::new()),
            length: 4,
            input_type: PinInputType::Alphanumeric,
            masked: false,
            one_time_code: Closure::value(true),
            cell_label: None,
        };
        pin.sync_rules();
        pin
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 格数，至少 1。服务端规则按同一个值判定提交长度。
    pub fn length(mut self, length: usize) -> Self {
        self.length = length.max(1);
        self.sync_rules();
        self
    }

    pub fn input_type(mut self, input_type: PinInputType) -> Self {
        self.input_type = input_type;
        self.sync_rules();
        self
    }

    pub fn numeric(self) -> Self {
        self.input_type(PinInputType::Number)
    }

    pub fn alphanumeric(self) -> Self {
        self.input_type(PinInputType::Alphanumeric)
    }

    /// 每格渲染成 password 并按敏感字段处理，与 `TextInput::password` 一致；要保留恢复行为时再调用 `.restorable()`。
    pub fn mask(mut self) -> Self {
        self.masked = true;
        self.field.sensitive = true;
        self
    }

    /// 首格不带 `autocomplete="one-time-code"`。默认带，系统短信验证码自动填充落在首格后由插件分发。
    pub fn without_one_time_code(self) -> Self {
        self.without_one_time_code_if(true)
    }

    pub fn without_one_time_code_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.one_time_code = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    /// 每格的 aria-label，参数是从 1 起的格序号与格数；不设时取目录里带 `$index` 与 `$length` 的 `sdui-pin-cell`。
    pub fn cell_label(
        mut self,
        label: impl Fn(usize, usize) -> String + Send + Sync + 'static,
    ) -> Self {
        self.cell_label = Some(Arc::new(label));
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let characters: Vec<char> = value.chars().collect();
        let visible = carrier::visible_attributes(&prepared);
        let visible_no_autofocus = carrier::without_attrs(&visible, &["autofocus"]);
        let one_time_code = self.one_time_code.get(&ctx);
        let cell_attrs: Vec<AttrBag> = (0..self.length)
            .map(|index| {
                let (id, autocomplete, attributes) = if index == 0 {
                    let autocomplete = if one_time_code {
                        "one-time-code"
                    } else {
                        "off"
                    };
                    (prepared.name.clone(), autocomplete, visible.clone())
                } else {
                    let id = format!("{}-{index}", prepared.name);
                    (id, "off", visible_no_autofocus.clone())
                };
                let label = match &self.cell_label {
                    Some(label) => label(index + 1, self.length),
                    None => ctx.sdui_with(
                        "sdui-pin-cell",
                        &[
                            ("index", MessageArg::Number((index + 1) as f64)),
                            ("length", MessageArg::Number(self.length as f64)),
                        ],
                    ),
                };
                // 空格默认画 ○，作者给了 placeholder 就沿用；聚焦格由 CSS 隐藏占位符。
                let attributes = if attributes.entries().iter().any(|(k, _)| k == "placeholder") {
                    attributes
                } else {
                    attributes.attr("placeholder", "○")
                };
                attributes
                    .id(id)
                    .attr("type", if self.masked { "password" } else { "text" })
                    .attr(
                        "value",
                        characters
                            .get(index)
                            .map(|c| c.to_string())
                            .unwrap_or_default(),
                    )
                    .attr("inputmode", self.input_type.inputmode())
                    .attr("pattern", self.input_type.pattern())
                    .attr("autocomplete", autocomplete)
                    .aria("label", label)
                    .data("kxed-pin-index", index.to_string())
            })
            .collect();
        let mut group = AttrBag::new()
            .class(GROUP.default_classes())
            .role("group")
            .data("livecell-pin", self.input_type.token())
            .data("kxed-pin-length", self.length.to_string());
        let label = self.field.label.as_ref().map(|label| label.get(&ctx));
        if let Some(label) = label.filter(|label| !label.is_empty()) {
            group = group.aria("label", label);
        }
        let carrier_prepared = &prepared;
        let control = view! {
            <div ..group>
                @for (index, attrs) in cell_attrs.iter().enumerate() key=index {
                    <input ..attrs>
                }
                {Lazy::new(|s| carrier::carrier(carrier_prepared, &value, s))}
            </div>
        };
        prepared.wrap_control(FieldChrome::Group, |s| control.render_to(s), sink);
    }

    /// 规则按当前 length 与 type 重建，因此 builder 调用顺序不影响服务端判定。
    fn sync_rules(&mut self) {
        self.field
            .rules
            .retain(|rule| !matches!(rule.key(), LENGTH_RULE | CHARSET_RULE));
        let length = self.length;
        self.field
            .rules
            .push(Rule::custom_with_key(LENGTH_RULE, move |value, ctx| {
                let text = scalar_text(value).unwrap_or_default();
                if is_blank(value) || (!text.is_empty() && text.chars().count() == length) {
                    return Ok(());
                }
                Err(ctx.sdui_with(
                    "sdui-rule-size-length",
                    &[("size", MessageArg::Number(length as f64))],
                ))
            }));
        let input_type = self.input_type;
        self.field
            .rules
            .push(Rule::custom_with_key(CHARSET_RULE, move |value, ctx| {
                let accepted = scalar_text(value)
                    .is_some_and(|text| text.chars().all(|c| input_type.accepts(c)));
                if is_blank(value) || accepted {
                    return Ok(());
                }
                Err(ctx.sdui(input_type.message()))
            }));
    }
}

/// 只有缺席、Null 与空串算未填；纯空白不是空值，否则可选字段提交一串空格也能过字符集判定。
pub(in crate::sdui::fields) fn is_blank(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Null)) || value.and_then(Value::as_str) == Some("")
}

/// 字段值只能是字符串或数字；数组与对象经文本化后可能恰好拼出合法值，因此直接判为不合法。
pub(in crate::sdui::fields) fn scalar_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

field_builders!(PinInput);
