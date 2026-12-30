//! 原生账户表单的输入项。标记与 SDUI 字段外壳同构：`.kxed-field` 包住 label、`.kxed-input-wrap` 与下方错误，勾选项是 `input.kxed-checkbox` 在前、label 在后，样式全部复用字段规则。

use crate::sdui::overlay::{help_mark, tooltip_id};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, view};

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
    reveal_label: Option<String>,
    helper: Option<String>,
    tooltip: Option<String>,
    error: Option<String>,
    min_length: Option<usize>,
    max_length: Option<usize>,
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
            reveal_label: None,
            helper: None,
            tooltip: None,
            error: None,
            min_length: None,
            max_length: None,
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

    value_builders! {
        input_type(value: impl Into<String>) => kind = value.into();
        placeholder(value: impl Into<String>) => placeholder = Some(value.into());
        autocomplete(value: impl Into<String>) => autocomplete = value.into();
        inputmode(value: impl Into<String>) => inputmode = Some(value.into());
        /// 显式声明是否对 1Password 等密码管理器隐藏此输入项（输出 `data-1p-ignore="true"`）。
        /// 未显式调用时，非密码框且 `autocomplete="off"` 的普通输入默认自动忽略。
        with_ignore_password_manager(ignore: bool) => ignore_password_manager = Some(ignore);
        required() => required = true;
        /// 浏览器端的长度校验；只拦正常提交，服务端仍须自行校验。
        min_length(value: usize) => min_length = Some(value);
        /// 缺省上限为 4096。
        max_length(value: usize) => max_length = Some(value);
        autofocus() => autofocus = true;
        /// 密码输入显示可访问的显隐切换按钮。
        revealable() => revealable = true;
    }

    /// 自定义显隐切换按钮的名称；名称固定，开合状态由 `aria-pressed` 表达。
    pub fn reveal_label(mut self, label: impl Into<String>) -> Self {
        self.revealable = true;
        self.reveal_label = Some(label.into());
        self
    }

    value_builders! {
        /// 一直显示的辅助说明，用于输入前就要看到的格式要求，并经 `aria-describedby` 关联给读屏。
        helper(text: impl Into<String>) => helper = Some(text.into());
        /// 解释性说明收进 label 后的问号，悬停或键盘聚焦时显示，并经 `aria-describedby` 关联给读屏。
        tooltip(text: impl Into<String>) => tooltip = Some(text.into());
        /// 校验错误就近显示在输入框下方，并经 aria-describedby 关联给读屏。
        error(message: impl Into<String>) => error = Some(message.into());
        /// 显式设置初始值（含密码框，用于本地开发登录页自动预填；未调用时密码框默认不输出 `value` 属性）。
        prefilled_value(value: impl Into<String>) => value = value.into();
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
            .attr("maxlength", self.max_length.unwrap_or(4096).to_string());
        if let Some(min_length) = self.min_length {
            input = input.attr("minlength", min_length.to_string());
        }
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
        let panel_id = tooltip_id(&id);
        let mut described_by = Vec::new();
        if self.tooltip.is_some() {
            described_by.push(panel_id.as_str());
        }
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
        if checkbox {
            field_class.push_str(" kxed-field-inline kxed-checkbox-field");
        }
        let id_ref = id.as_str();
        let input_ref = &input;
        let reveal_toggle = (!checkbox && self.kind == "password" && self.revealable).then(|| {
            let name = self
                .reveal_label
                .clone()
                .unwrap_or_else(|| super::hooks::default_reveal_label(lang, &self.label));
            let button = crate::sdui::fields::reveal::button(&name)
                .extra_attribute("aria-controls", id_ref)
                .extra_attribute("data-kxed-password-toggle", id_ref);
            crate::sdui::fields::reveal::html(&button)
        });
        let reveal_toggle_ref = reveal_toggle.as_deref();
        let helper_id_ref = helper_id.as_str();
        let error_id_ref = error_id.as_str();
        let helper_ref = self.helper.as_deref();
        let error_ref = self.error.as_deref();

        view! {
            <div class={&field_class}>
                @if checkbox {
                    <input ..input_ref>
                    {Lazy::new(|sink| self.render_title(id_ref, lang, sink))}
                } else {
                    {Lazy::new(|sink| self.render_title(id_ref, lang, sink))}
                    @if let Some(text) = helper_ref {
                        <p id={helper_id_ref} class="kxed-helper">{text}</p>
                    }
                    <div class="kxed-input-wrap">
                        <input ..input_ref>
                        @if let Some(toggle) = reveal_toggle_ref {
                            <span class="kxed-affix">{PreEscaped(toggle)}</span>
                        }
                    </div>
                }
                @if let (true, Some(text)) = (checkbox, helper_ref) {
                    <p id={helper_id_ref} class="kxed-helper">{text}</p>
                }
                @if let Some(message) = error_ref {
                    <p id={error_id_ref} class="kxed-error">{message}</p>
                }
            </div>
        }
        .render_to(sink);
    }

    /// label 与问号说明，标记与 schema 字段的标题同构。
    fn render_title(&self, id: &str, lang: &str, sink: &mut RenderSink<'_>) {
        let required = self.required;
        let text = self.label.as_str();
        let label = Lazy::new(|sink: &mut RenderSink<'_>| {
            view! {
                <label for={id} class="kxed-label">
                    @if required {
                        <span class="kxed-required" aria-hidden="true">"* "</span>
                    }
                    {text}
                </label>
            }
            .render_to(sink);
        });
        let Some(tooltip) = &self.tooltip else {
            label.render_to(sink);
            return;
        };
        let locale = crate::Locale::parse(lang).unwrap_or_default();
        let ctx = ClosureCtx::empty().with_language(&locale, None);
        let mark = Lazy::new(|sink: &mut RenderSink<'_>| {
            help_mark(tooltip.clone(), id.to_owned(), &ctx).render_with_context(&ctx, sink);
        });
        view! { <span class="kxed-field-title">{label}{mark}</span> }.render_to(sink);
    }
}

#[cfg(test)]
mod tests;
