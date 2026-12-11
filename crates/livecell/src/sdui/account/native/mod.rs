mod hooks;
mod input;
mod page;
mod workspace;

pub use input::AccountInput;
pub use page::{AccountNavItem, AccountPage};

use crate::hooks::AccountHook;
use crate::sdui::{Html, HtmlButton, HtmlForm, HtmlH2, HtmlInput, HtmlP, ToHtml};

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
    main_form: bool,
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
            main_form: false,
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

    /// 标记为认证/确认页的主表单：仅主表单触发 `AccountHook::FormBefore/After/FormActionsBefore/After`，避免工作区多卡片重复触发。
    pub fn as_main_form(mut self) -> Self {
        self.main_form = true;
        self
    }

    fn render(
        self,
        csrf: &str,
        index: usize,
        lang: &str,
        hook_view: Option<hooks::AccountHookView<'_>>,
    ) -> Html {
        let active_hooks = self.main_form.then_some(hook_view).flatten();
        let mut form = HtmlForm::new()
            .attr("method", "post")
            .attr("action", &self.action)
            .data("kxed-submit-guard", "true")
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
        let actions_before = hooks::render_slot(active_hooks, AccountHook::FormActionsBefore);
        let actions_after = hooks::render_slot(active_hooks, AccountHook::FormActionsAfter);
        let button = HtmlButton::new()
            .attr("type", "submit")
            .class(if self.primary {
                "kxed-button kxed-color-primary"
            } else {
                "kxed-button kxed-color-default"
            })
            .child(Html::text(&self.label));
        let rendered = form
            .children(
                self.inputs
                    .into_iter()
                    .map(|input| input.render(&prefix, lang)),
            )
            .children(actions_before)
            .child(button)
            .children(actions_after)
            .to_html();
        hooks::wrap_slot(
            hooks::render_slot(active_hooks, AccountHook::FormBefore),
            rendered,
            hooks::render_slot(active_hooks, AccountHook::FormAfter),
        )
    }
}
