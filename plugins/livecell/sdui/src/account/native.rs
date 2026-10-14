use crate::{
    AssetSource, Assets, Html, HtmlBody, HtmlButton, HtmlDiv, HtmlForm, HtmlH2, HtmlHead, HtmlHtml,
    HtmlInput, HtmlLabel, HtmlLink, HtmlMeta, HtmlP, HtmlSpan, HtmlStyle, HtmlTitle, SimplePage,
    Style, ToHtml,
};

pub struct AccountInput {
    name: String,
    label: String,
    kind: &'static str,
    autocomplete: &'static str,
    value: String,
    required: bool,
    error: Option<String>,
}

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
            required: true,
            error: None,
        }
    }

    pub fn password(name: impl Into<String>, label: impl Into<String>, new: bool) -> Self {
        Self::text(name, label, "")
            .kind("password")
            .autocomplete(if new {
                "new-password"
            } else {
                "current-password"
            })
    }

    /// 可选勾选项，勾选时随表单提交 `name=1`，不勾选时不提交该字段。
    pub fn checkbox(name: impl Into<String>, label: impl Into<String>, checked: bool) -> Self {
        Self {
            value: if checked { "1" } else { "" }.to_owned(),
            required: false,
            ..Self::text(name, label, "").kind("checkbox")
        }
    }

    pub fn autocomplete(mut self, value: &'static str) -> Self {
        self.autocomplete = value;
        self
    }

    pub fn optional(mut self) -> Self {
        self.required = false;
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

    fn render(self, prefix: &str) -> Html {
        let id = format!("{prefix}-{}", self.name);
        let mut input = HtmlInput::new()
            .attr("type", self.kind)
            .attr("name", &self.name)
            .attr("id", &id)
            .attr("autocomplete", self.autocomplete)
            .attr("maxlength", "4096");
        if self.required {
            input = input.attr("required", "");
        }
        let checkbox = self.kind == "checkbox";
        if checkbox {
            input = input.attr("value", "1");
            if !self.value.is_empty() {
                input = input.attr("checked", "");
            }
        } else if self.kind != "password" {
            input = input.attr("value", self.value);
        }
        let mut error = None;
        if let Some(message) = self.error {
            let error_id = format!("{id}-error");
            input = input
                .attr("aria-invalid", "true")
                .attr("aria-describedby", &error_id);
            error = Some(
                HtmlSpan::new()
                    .attr("id", error_id)
                    .class("kxed-account-field-error")
                    .child(Html::text(&message)),
            );
        }
        let label = HtmlLabel::new().attr("for", id);
        let mut label = if checkbox {
            label
                .class("kxed-account-field kxed-account-check")
                .child(input)
                .child(Html::text(&self.label))
        } else {
            label
                .class("kxed-account-field")
                .child(Html::text(&self.label))
                .child(input)
        };
        if let Some(error) = error {
            label = label.child(error);
        }
        label.to_html()
    }
}

/// 认证使用原生 POST，密码不会写入 Livecell 可恢复字段快照。
pub struct AccountForm {
    action: String,
    label: String,
    inputs: Vec<AccountInput>,
    hidden: Vec<(String, String)>,
    heading: Option<String>,
    primary: bool,
}

impl AccountForm {
    pub fn new(action: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            label: label.into(),
            inputs: Vec::new(),
            hidden: Vec::new(),
            heading: None,
            primary: false,
        }
    }

    pub fn input(mut self, input: AccountInput) -> Self {
        self.inputs.push(input);
        self
    }

    pub fn hidden(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.hidden.push((name.into(), value.into()));
        self
    }

    pub fn heading(mut self, heading: impl Into<String>) -> Self {
        self.heading = Some(heading.into());
        self
    }

    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    fn render(self, csrf: &str, index: usize) -> Html {
        let mut form = HtmlForm::new()
            .attr("method", "post")
            .attr("action", &self.action)
            .class("kxed-account-form")
            .child(
                HtmlInput::new()
                    .attr("type", "hidden")
                    .attr("name", "csrf")
                    .attr("value", csrf),
            );
        if let Some(heading) = self.heading {
            let id = format!("kxed-account-section-{index}");
            form = form
                .attr("aria-labelledby", &id)
                .child(HtmlH2::new().attr("id", id).child(Html::text(&heading)));
        } else {
            form = form.attr("aria-label", &self.label);
        }
        for (name, value) in self.hidden {
            form = form.child(
                HtmlInput::new()
                    .attr("type", "hidden")
                    .attr("name", name)
                    .attr("value", value),
            );
        }
        let prefix = format!("kxed-account-{index}");
        let button = HtmlButton::new()
            .attr("type", "submit")
            .class(if self.primary {
                "kxed-button kxed-button-md kxed-color-primary"
            } else {
                "kxed-button kxed-button-md kxed-color-default kxed-button-outlined"
            })
            .child(Html::text(&self.label));
        form.children(self.inputs.into_iter().map(|input| input.render(&prefix)))
            .child(button)
            .to_html()
    }
}

pub struct AccountPage {
    title: String,
    blocks: Vec<AccountBlock>,
    feedback: Option<(String, bool)>,
    styles: Vec<Style>,
    class: String,
    lang: String,
}

enum AccountBlock {
    Form(AccountForm),
    Content(Html),
}

impl AccountPage {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            blocks: Vec::new(),
            feedback: None,
            styles: Vec::new(),
            class: String::new(),
            lang: "en".to_string(),
        }
    }

    pub fn form(mut self, form: AccountForm) -> Self {
        self.blocks.push(AccountBlock::Form(form));
        self
    }

    pub fn child(mut self, html: Html) -> Self {
        self.blocks.push(AccountBlock::Content(html));
        self
    }

    pub fn error(mut self, message: impl Into<String>) -> Self {
        self.feedback = Some((message.into(), true));
        self
    }

    pub fn notice(mut self, message: impl Into<String>) -> Self {
        self.feedback = Some((message.into(), false));
        self
    }

    pub fn style(mut self, style: Style) -> Self {
        self.styles.push(style);
        self
    }

    pub fn class(mut self, class: impl Into<String>) -> Self {
        self.class = class.into();
        self
    }

    pub fn lang(mut self, lang: impl Into<String>) -> Self {
        self.lang = lang.into();
        self
    }

    pub fn document(self, csrf: &str) -> String {
        let feedback = self.feedback.map(|(message, error)| {
            HtmlP::new()
                .class(if error {
                    "kxed-account-error"
                } else {
                    "kxed-account-notice"
                })
                .attr("role", if error { "alert" } else { "status" })
                .child(Html::text(&message))
                .to_html()
        });
        let page = SimplePage::make()
            .heading(self.title.clone())
            .children(feedback)
            .children(
                self.blocks
                    .into_iter()
                    .enumerate()
                    .map(|(index, block)| match block {
                        AccountBlock::Form(form) => form.render(csrf, index),
                        AccountBlock::Content(html) => html,
                    }),
            )
            .render();
        let mut head = HtmlHead::new()
            .child(HtmlMeta::new().charset("utf-8"))
            .child(
                HtmlMeta::new()
                    .name("viewport")
                    .content("width=device-width,initial-scale=1"),
            )
            .child(HtmlTitle::new().child(Html::text(&self.title)));
        for css in [
            Assets::livecell().file("tokens.css"),
            Assets::livecell().file("livecell.css"),
            Assets::livecell().file("components.css"),
            Assets::livecell().file("color.css"),
            page.assets().file("account.css"),
            Some(include_str!("../../assets/account-form.css")),
        ]
        .into_iter()
        .flatten()
        {
            head = head.child(HtmlStyle::new().child(Html::dangerously_from_raw(css)));
        }
        for style in self.styles {
            head = match style.source {
                AssetSource::Remote(url) => head.child(HtmlLink::new().rel("stylesheet").href(url)),
                source => {
                    head.child(HtmlStyle::new().child(Html::dangerously_from_raw(source.content())))
                }
            };
        }
        let body = HtmlDiv::new()
            .class(format!("kxed-account-page {}", self.class))
            .child(page);
        let html = HtmlHtml::new()
            .attr("lang", self.lang)
            .child(head)
            .child(HtmlBody::new().attr("style", "margin:0").child(body))
            .to_html();
        format!("<!doctype html>{}", html.__rendered())
    }
}
