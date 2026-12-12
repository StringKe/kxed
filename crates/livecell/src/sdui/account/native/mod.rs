mod hooks;
mod input;
mod page;
mod workspace;

pub use input::AccountInput;
pub use page::{AccountNavItem, AccountPage};

use crate::hooks::AccountHook;
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};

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
    pub fn main_form(mut self) -> Self {
        self.main_form = true;
        self
    }

    pub(super) fn render_to(
        &self,
        csrf: &str,
        index: usize,
        lang: &str,
        hook_view: Option<hooks::AccountHookView<'_>>,
        sink: &mut RenderSink<'_>,
    ) {
        let active_hooks = self.main_form.then_some(hook_view).flatten();
        hooks::render_slot(active_hooks, AccountHook::FormBefore, sink);

        let mut form = AttrBag::new()
            .attr("method", "post")
            .attr("action", &self.action)
            .data("kxed-submit-guard", "true")
            .class(if self.continues {
                "kxed-account-form kxed-account-form-continued"
            } else {
                "kxed-account-form"
            });
        let section_id = self
            .heading
            .as_ref()
            .map(|_| format!("kxed-account-section-{index}"));
        if let Some(id) = &section_id {
            form = form.attr("aria-labelledby", id);
        } else {
            form = form.attr("aria-label", &self.label);
        }
        sink.buf.push_static("<form");
        form.write_to(sink.buf);
        sink.buf
            .push_static("><input type=\"hidden\" name=\"csrf\" value=\"");
        sink.buf.push_attr_escaped(csrf);
        sink.buf.push_static("\">");

        if let (Some(heading), Some(id)) = (&self.heading, &section_id) {
            sink.buf.push_static("<h2 id=\"");
            sink.buf.push_attr_escaped(id);
            sink.buf.push_static("\">");
            sink.buf.push_escaped(heading);
            sink.buf.push_static("</h2>");
        }
        if let Some(note) = &self.note {
            sink.buf.push_static("<p class=\"kxed-account-note\">");
            sink.buf.push_escaped(note);
            sink.buf.push_static("</p>");
        }
        for (name, value) in &self.hidden {
            sink.buf.push_static("<input type=\"hidden\" name=\"");
            sink.buf.push_attr_escaped(name);
            sink.buf.push_static("\" value=\"");
            sink.buf.push_attr_escaped(value);
            sink.buf.push_static("\">");
        }
        let prefix = format!("kxed-account-{index}");
        for input in &self.inputs {
            input.render_to(&prefix, lang, sink);
        }
        hooks::render_slot(active_hooks, AccountHook::FormActionsBefore, sink);
        sink.buf.push_static("<button type=\"submit\" class=\"");
        sink.buf.push_static(if self.primary {
            "kxed-button kxed-color-primary"
        } else {
            "kxed-button kxed-color-default"
        });
        sink.buf.push_static("\">");
        sink.buf.push_escaped(&self.label);
        sink.buf.push_static("</button>");
        hooks::render_slot(active_hooks, AccountHook::FormActionsAfter, sink);
        sink.buf.push_static("</form>");

        hooks::render_slot(active_hooks, AccountHook::FormAfter, sink);
    }
}

pub(super) struct FormBlockNode {
    pub(super) form: AccountForm,
    pub(super) csrf: String,
    pub(super) index: usize,
    pub(super) lang: String,
    pub(super) base: String,
}

impl SchemaComponent for FormBlockNode {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let hook_view = ctx
            .render_ctx()
            .map(|r| hooks::AccountHookView::new(r, &self.base, &self.csrf));
        self.form
            .render_to(&self.csrf, self.index, &self.lang, hook_view, sink);
    }
}
