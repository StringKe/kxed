//! 原生账户表单的输入项。标记与 SDUI 字段外壳同构：`.kxed-field` 包住 label、`.kxed-input-wrap` 与下方错误，勾选项是 `input.kxed-checkbox` 在前、label 在后，样式全部复用字段规则。

use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlLabel, HtmlP, HtmlSpan, ToHtml};

pub struct AccountInput {
    name: String,
    label: String,
    kind: &'static str,
    autocomplete: &'static str,
    value: String,
    required: bool,
    revealable: bool,
    reveal_labels: Option<(String, String)>,
    helper: Option<String>,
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
            revealable: false,
            reveal_labels: None,
            helper: None,
            error: None,
        }
    }

    /// 设置新密码的输入，浏览器据 `autocomplete="new-password"` 提示生成密码，默认带可访问显隐切换。
    pub fn new_password(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self::text(name, label, "")
            .kind("password")
            .autocomplete("new-password")
            .revealable()
    }

    /// 校验已有密码的输入，浏览器据 `autocomplete="current-password"` 填入已保存的密码，默认带可访问显隐切换。
    pub fn current_password(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self::text(name, label, "")
            .kind("password")
            .autocomplete("current-password")
            .revealable()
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

    /// 密码输入显示可访问的显隐切换按钮。
    pub fn revealable(mut self) -> Self {
        self.revealable = true;
        self
    }

    /// 自定义显隐切换按钮的「显示 / 隐藏」文案。
    pub fn reveal_labels(mut self, show: impl Into<String>, hide: impl Into<String>) -> Self {
        self.revealable = true;
        self.reveal_labels = Some((show.into(), hide.into()));
        self
    }

    /// 输入框下方的辅助说明，并经 `aria-describedby` 关联给读屏。
    pub fn helper(mut self, text: impl Into<String>) -> Self {
        self.helper = Some(text.into());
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

    pub(super) fn render(self, prefix: &str, lang: &str) -> Html {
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
        let helper_id = format!("{id}-helper");
        let error_id = format!("{id}-error");
        let mut described_by = Vec::new();
        if self.helper.is_some() {
            described_by.push(helper_id.as_str());
        }
        if self.error.is_some() {
            input = input.attr("aria-invalid", "true");
            described_by.push(error_id.as_str());
        }
        if !described_by.is_empty() {
            input = input.attr("aria-describedby", described_by.join(" "));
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
            let mut wrap = HtmlDiv::new().class("kxed-input-wrap").child(input);
            if self.kind == "password" && self.revealable {
                let (show, hide) = self
                    .reveal_labels
                    .unwrap_or_else(|| default_reveal_labels(lang));
                wrap = wrap.child(
                    HtmlButton::new()
                        .r#type("button")
                        .class("kxed-input-suffix kxed-password-toggle")
                        .attr("aria-controls", &id)
                        .attr("aria-pressed", "false")
                        .attr("aria-label", &show)
                        .attr("title", &show)
                        .data("kxed-password-toggle", &id)
                        .data("kxed-show-label", &show)
                        .data("kxed-hide-label", &hide)
                        .child(Html::dangerously_from_raw(EYE_ICON_SVG))
                        .child(Html::dangerously_from_raw(EYE_OFF_ICON_SVG)),
                );
            }
            field.child(label).child(wrap)
        };
        let helper = self.helper.map(|text| {
            HtmlP::new()
                .attr("id", helper_id)
                .class("kxed-helper")
                .child(Html::text(&text))
                .to_html()
        });
        let error = self.error.map(|message| {
            HtmlP::new()
                .attr("id", error_id)
                .class("kxed-error")
                .child(Html::text(&message))
                .to_html()
        });
        field.children(helper).children(error).to_html()
    }
}

const EYE_ICON_SVG: &str = r#"<svg class="kxed-icon-eye" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>"#;
const EYE_OFF_ICON_SVG: &str = r#"<svg class="kxed-icon-eye-off" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9.88 9.88a3 3 0 1 0 4.24 4.24"/><path d="M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68"/><path d="M6.61 6.61A13.526 13.526 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61"/><line x1="2" x2="22" y1="2" y2="22"/></svg>"#;

fn default_reveal_labels(lang: &str) -> (String, String) {
    let locale = crate::Locale::parse(lang).unwrap_or_default();
    let page = crate::sdui::i18n::Language::from(locale);
    let builtin = crate::sdui::i18n::builtin();
    (
        builtin.text(&page, "sdui-password-show"),
        builtin.text(&page, "sdui-password-hide"),
    )
}

#[cfg(test)]
mod tests {
    use super::AccountInput;
    use crate::sdui::{AccountForm, AccountPage};

    #[test]
    fn password_reveal_labels_follow_page_locale_and_allow_override() {
        let zh_doc = AccountPage::new("登录")
            .lang("zh-CN")
            .form(
                AccountForm::new("/login", "登录")
                    .input(AccountInput::current_password("password", "密码")),
            )
            .document("csrf");
        assert!(zh_doc.contains("data-kxed-show-label=\"显示\""), "{zh_doc}");
        assert!(zh_doc.contains("data-kxed-hide-label=\"隐藏\""), "{zh_doc}");
        assert!(zh_doc.contains("aria-label=\"显示\""), "{zh_doc}");

        let custom_doc = AccountPage::new("登录")
            .lang("zh-CN")
            .form(AccountForm::new("/login", "登录").input(
                AccountInput::current_password("password", "密码").reveal_labels("明文", "密文"),
            ))
            .document("csrf");
        assert!(
            custom_doc.contains("data-kxed-show-label=\"明文\""),
            "{custom_doc}"
        );
        assert!(
            custom_doc.contains("data-kxed-hide-label=\"密文\""),
            "{custom_doc}"
        );
    }
}
