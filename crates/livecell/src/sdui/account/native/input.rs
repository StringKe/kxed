//! 原生账户表单的输入项。标记与 SDUI 字段外壳同构：`.kxed-field` 包住 label、`.kxed-input-wrap` 与下方错误，勾选项是 `input.kxed-checkbox` 在前、label 在后，样式全部复用字段规则。

use crate::sdui::{Html, HtmlDiv, HtmlInput, HtmlLabel, HtmlP, HtmlSpan, ToHtml};

pub struct AccountInput {
    name: String,
    label: String,
    kind: &'static str,
    autocomplete: &'static str,
    value: String,
    required: bool,
    error: Option<String>,
}

/// 输入项缺省可选，与 schema 字段同向，必填项写 `.required()`。
impl AccountInput {
    pub fn text(
        name: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind: "text",
            autocomplete: "off",
            value: value.into(),
            required: false,
            error: None,
        }
    }

    /// 设置新密码的输入，浏览器据 `autocomplete="new-password"` 提示生成密码。
    pub fn new_password(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self::text(name, label, "")
            .kind("password")
            .autocomplete("new-password")
    }

    /// 校验已有密码的输入，浏览器据 `autocomplete="current-password"` 填入已保存的密码。
    pub fn current_password(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self::text(name, label, "")
            .kind("password")
            .autocomplete("current-password")
    }

    /// 勾选项，勾选时随表单提交 `name=1`，不勾选时不提交该字段。
    pub fn checkbox(name: impl Into<String>, label: impl Into<String>, checked: bool) -> Self {
        Self {
            value: if checked { "1" } else { "" }.to_owned(),
            ..Self::text(name, label, "").kind("checkbox")
        }
    }

    pub fn autocomplete(mut self, value: &'static str) -> Self {
        self.autocomplete = value;
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// 校验错误就近显示在输入框下方，并经 aria-describedby 关联给读屏。
    pub fn error(mut self, message: impl Into<String>) -> Self {
        self.error = Some(message.into());
        self
    }

    fn kind(mut self, value: &'static str) -> Self {
        self.kind = value;
        self
    }

    pub(super) fn render(self, prefix: &str) -> Html {
        let id = format!("{prefix}-{}", self.name);
        let checkbox = self.kind == "checkbox";
        let mut input = HtmlInput::new()
            .class(if checkbox {
                "kxed-checkbox"
            } else {
                "kxed-input"
            })
            .attr("type", self.kind)
            .attr("name", &self.name)
            .attr("id", &id)
            .attr("autocomplete", self.autocomplete)
            .attr("maxlength", "4096");
        if self.required {
            input = input.attr("required", "").attr("aria-required", "true");
        }
        if checkbox {
            input = input.attr("value", "1");
            if !self.value.is_empty() {
                input = input.attr("checked", "");
            }
        } else if self.kind != "password" {
            input = input.attr("value", self.value);
        }
        let error_id = format!("{id}-error");
        if self.error.is_some() {
            input = input
                .attr("aria-invalid", "true")
                .attr("aria-describedby", &error_id);
        }
        let mut label = HtmlLabel::new()
            .attr("for", &id)
            .class("kxed-label")
            .child(Html::text(&self.label));
        if self.required {
            label = label.child(
                HtmlSpan::new()
                    .class("kxed-required")
                    .attr("aria-hidden", "true")
                    .child(Html::text(" *")),
            );
        }
        let mut field = HtmlDiv::new().class("kxed-field");
        if self.error.is_some() {
            field = field.class("kxed-field-invalid");
        }
        field = if checkbox {
            field
                .class("kxed-field-inline kxed-checkbox-field")
                .child(input)
                .child(label)
        } else {
            field
                .child(label)
                .child(HtmlDiv::new().class("kxed-input-wrap").child(input))
        };
        let error = self.error.map(|message| {
            HtmlP::new()
                .attr("id", error_id)
                .class("kxed-error")
                .child(Html::text(&message))
                .to_html()
        });
        field.children(error).to_html()
    }
}
