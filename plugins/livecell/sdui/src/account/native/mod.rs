mod input;

pub use input::AccountInput;

use crate::{
    AssetSource, Assets, Html, HtmlBody, HtmlButton, HtmlDiv, HtmlForm, HtmlH2, HtmlHead, HtmlHtml,
    HtmlInput, HtmlLink, HtmlMeta, HtmlP, HtmlStyle, HtmlTitle, SimplePage, Style, ToHtml,
};

/// 认证使用原生 POST，密码不会写入 Livecell 可恢复字段快照。
pub struct AccountForm {
    action: String,
    label: String,
    inputs: Vec<AccountInput>,
    hidden: Vec<(String, String)>,
    heading: Option<String>,
    note: Option<String>,
    continues: bool,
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
            note: None,
            continues: false,
            primary: false,
        }
    }

    /// 标题下的一行说明，例如租户分组里的当前租户。
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// 与上一张表单同属一组（例如逐个租户的切换按钮）：不画分组分隔线，标题只写在组内第一张表单上。
    pub fn continues(mut self) -> Self {
        self.continues = true;
        self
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
            .class(if self.continues {
                "kxed-account-form kxed-account-form-continued"
            } else {
                "kxed-account-form"
            })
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
        if let Some(note) = self.note {
            form = form.child(
                HtmlP::new()
                    .class("kxed-account-note")
                    .child(Html::text(&note)),
            );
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
                "kxed-button kxed-color-primary"
            } else {
                "kxed-button kxed-color-default"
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
            Assets::livecell().file("buttons.css"),
            Assets::livecell().file("color.css"),
            page.assets().file("account-page.css"),
            Some(include_str!("../../../assets/account-form.css")),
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
