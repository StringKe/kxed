//! 原生账户表单的输入项。标记与 SDUI 字段外壳同构：`.kxed-field` 包住 label、`.kxed-input-wrap` 与下方错误，勾选项是 `input.kxed-checkbox` 在前、label 在后，样式全部复用字段规则。

use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};

pub struct AccountInput {
    name: String,
    label: String,
    kind: String,
    autocomplete: String,
    inputmode: Option<String>,
    ignore_password_manager: Option<bool>,
    placeholder: Option<String>,
    value: String,
    required: bool,
    autofocus: bool,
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
            kind: "text".to_owned(),
            autocomplete: "off".to_owned(),
            inputmode: None,
            ignore_password_manager: None,
            placeholder: None,
            value: value.into(),
            required: false,
            autofocus: false,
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

    pub fn input_type(mut self, value: impl Into<String>) -> Self {
        self.kind = value.into();
        self
    }

    pub fn placeholder(mut self, value: impl Into<String>) -> Self {
        self.placeholder = Some(value.into());
        self
    }

    pub fn autocomplete(mut self, value: impl Into<String>) -> Self {
        self.autocomplete = value.into();
        self
    }

    pub fn inputmode(mut self, value: impl Into<String>) -> Self {
        self.inputmode = Some(value.into());
        self
    }

    /// 显式声明是否对 1Password 等密码管理器隐藏此输入项（输出 `data-1p-ignore="true"`）。
    /// 未显式调用时，非密码框且 `autocomplete="off"` 的普通输入默认自动忽略。
    pub fn with_ignore_password_manager(mut self, ignore: bool) -> Self {
        self.ignore_password_manager = Some(ignore);
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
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

    /// 显式设置初始值（含密码框，用于本地开发登录页自动预填；未调用时密码框默认不输出 `value` 属性）。
    pub fn prefilled_value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    fn kind(mut self, value: &'static str) -> Self {
        self.kind = value.to_owned();
        self
    }

    pub(super) fn render_to(&self, prefix: &str, lang: &str, sink: &mut RenderSink<'_>) {
        let id = format!("{prefix}-{}", self.name);
        let checkbox = self.kind == "checkbox";
        let mut input = AttrBag::new()
            .class(if checkbox {
                "kxed-checkbox"
            } else {
                "kxed-input"
            })
            .attr("type", &self.kind)
            .attr("name", &self.name)
            .attr("id", &id)
            .attr("autocomplete", &self.autocomplete)
            .attr("maxlength", "4096");
        if let Some(inputmode) = &self.inputmode {
            input = input.attr("inputmode", inputmode);
        }
        let ignore_1p = self
            .ignore_password_manager
            .unwrap_or(!checkbox && self.kind != "password" && self.autocomplete == "off");
        if ignore_1p {
            input = input.attr("data-1p-ignore", "true");
        }
        if let Some(placeholder) = &self.placeholder {
            input = input.attr("placeholder", placeholder);
        }
        if self.required {
            input = input
                .bool_attr("required", true)
                .attr("aria-required", "true");
        }
        if self.autofocus {
            input = input.bool_attr("autofocus", true);
        }
        if checkbox {
            input = input.attr("value", "1");
            if !self.value.is_empty() {
                input = input.bool_attr("checked", true);
            }
        } else if self.kind != "password" || !self.value.is_empty() {
            input = input.attr("value", &self.value);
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

        let mut field_class = "kxed-field".to_owned();
        if self.error.is_some() {
            field_class.push_str(" kxed-field-invalid");
        }
        if checkbox {
            field_class.push_str(" kxed-field-inline kxed-checkbox-field");
        }
        let id_ref = id.as_str();
        let label_ref = self.label.as_str();
        let required = self.required;
        let input_ref = &input;
        let reveal_toggle = (!checkbox && self.kind == "password" && self.revealable).then(|| {
            let (show, hide) = self
                .reveal_labels
                .clone()
                .unwrap_or_else(|| super::hooks::default_reveal_labels(lang));
            AttrBag::new()
                .attr("type", "button")
                .attr("tabindex", "-1")
                .class("kxed-input-suffix kxed-password-toggle")
                .attr("aria-controls", id_ref)
                .attr("aria-pressed", "false")
                .attr("aria-label", &show)
                .attr("title", &show)
                .data("kxed-password-toggle", id_ref)
                .data("kxed-show-label", &show)
                .data("kxed-hide-label", &hide)
        });
        let reveal_toggle_ref = reveal_toggle.as_ref();
        let helper_id_ref = helper_id.as_str();
        let error_id_ref = error_id.as_str();
        let helper_ref = self.helper.as_deref();
        let error_ref = self.error.as_deref();

        view! {
            <div class={&field_class}>
                @if checkbox {
                    <input ..input_ref>
                    <label for={id_ref} class="kxed-label">
                        {label_ref}
                        @if required {
                            <span class="kxed-required" aria-hidden="true">" *"</span>
                        }
                    </label>
                } else {
                    <label for={id_ref} class="kxed-label">
                        {label_ref}
                        @if required {
                            <span class="kxed-required" aria-hidden="true">" *"</span>
                        }
                    </label>
                    <div class="kxed-input-wrap">
                        <input ..input_ref>
                        @if let Some(toggle) = reveal_toggle_ref {
                            <button ..toggle>
                                {Lazy::new(|s| {
                                    crate::sdui::icons::eye_with_class("kxed-icon-eye").render_to(s);
                                    crate::sdui::icons::eye_off_with_class("kxed-icon-eye-off").render_to(s);
                                })}
                            </button>
                        }
                    </div>
                }
                @if let Some(text) = helper_ref {
                    <p id={helper_id_ref} class="kxed-helper">{text}</p>
                }
                @if let Some(message) = error_ref {
                    <p id={error_id_ref} class="kxed-error">{message}</p>
                }
            </div>
        }
        .render_to(sink);
    }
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

    #[test]
    fn onepassword_attributes_and_reveal_button_focus_semantics() {
        let doc = AccountPage::new("Sign in")
            .form(
                AccountForm::new("/login", "Sign in")
                    .input(
                        AccountInput::text("username", "Username", "")
                            .autocomplete("username webauthn"),
                    )
                    .input(AccountInput::current_password("password", "Password"))
                    .input(
                        AccountInput::text("code", "Code", "")
                            .autocomplete("one-time-code")
                            .inputmode("numeric"),
                    )
                    .input(AccountInput::text("nickname", "Nickname", "")),
            )
            .document("csrf");

        assert!(doc.contains("autocomplete=\"username webauthn\""), "{doc}");
        assert!(doc.contains("autocomplete=\"current-password\""), "{doc}");
        assert!(
            doc.contains("autocomplete=\"one-time-code\"") && doc.contains("inputmode=\"numeric\""),
            "{doc}"
        );
        // 非凭据普通文本输入自动附加 data-1p-ignore="true" + autocomplete="off"
        let nick_idx = doc.find("name=\"nickname\"").expect("nickname input");
        let nick_tag = &doc
            [doc[..nick_idx].rfind('<').unwrap()..nick_idx + doc[nick_idx..].find('>').unwrap()];
        assert!(
            nick_tag.contains("autocomplete=\"off\"")
                && nick_tag.contains("data-1p-ignore=\"true\""),
            "{nick_tag}"
        );
        // 用户名与密码框不带 data-1p-ignore
        let user_idx = doc.find("name=\"username\"").expect("username input");
        let user_tag = &doc
            [doc[..user_idx].rfind('<').unwrap()..user_idx + doc[user_idx..].find('>').unwrap()];
        assert!(!user_tag.contains("data-1p-ignore"), "{user_tag}");
        // 密码显隐按钮确保 type="button" 且 tabindex="-1"
        let toggle_idx = doc
            .find("data-kxed-password-toggle=")
            .expect("password toggle");
        let toggle_tag = &doc[doc[..toggle_idx].rfind('<').unwrap()
            ..toggle_idx + doc[toggle_idx..].find('>').unwrap()];
        assert!(
            toggle_tag.contains("type=\"button\"") && toggle_tag.contains("tabindex=\"-1\""),
            "{toggle_tag}"
        );
    }
}
