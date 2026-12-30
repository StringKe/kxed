mod hooks;
mod input;
mod page;
mod workspace;

pub use input::AccountInput;
pub use page::{AccountNavItem, AccountPage};

use crate::hooks::{AccountHook, HookPayload, RenderHookCtx};
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::{Alert, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, view};

/// 认证使用原生 POST，密码不会写入 Livecell 可恢复字段快照。
pub struct AccountForm {
    action: String,
    label: String,
    inputs: Vec<AccountInput>,
    hidden: Vec<(String, String)>,
    heading: Option<String>,
    note: Option<String>,
    error: Option<String>,
    continues: bool,
    button_class: &'static str,
    main_form: bool,
}

const BUTTON_DEFAULT: &str = "kxed-button kxed-button-default";

impl AccountForm {
    pub fn new(action: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            label: label.into(),
            inputs: Vec::new(),
            hidden: Vec::new(),
            heading: None,
            note: None,
            error: None,
            continues: false,
            button_class: BUTTON_DEFAULT,
            main_form: false,
        }
    }

    /// 标题下的一行说明，例如租户分组里的当前租户。
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// 不属于任何字段的错误（页面过期、限流、服务不可用），在字段上方显示为 `role="alert"` 的提示；字段自己的错误用 `AccountInput::error`。
    pub fn error(mut self, message: impl Into<String>) -> Self {
        self.error = Some(message.into());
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
        self.button_class = "kxed-button kxed-color-primary";
        self
    }

    /// 提交按钮用警示色，用于越权类操作的确认页（例如以他人身份登录）。
    pub fn warning(mut self) -> Self {
        self.button_class = "kxed-button kxed-color-warning";
        self
    }

    /// 标记为认证/确认页的主表单：仅主表单触发 `AccountHook::FormBefore/After/FormActionsBefore/After`，避免工作区多卡片重复触发。
    pub fn main_form(mut self) -> Self {
        self.main_form = true;
        self
    }

    /// 在 `AccountHook` 槽位里渲染与内置账户卡片同标记的表单卡片（`section.kxed-account-card`），原生 POST 到 `action` 并带 CSRF；CSRF 与语言取自 hook 上下文。
    /// `key` 区分同页的多张卡片，参与 `id`、`data-section` 与字段 id 的生成，须在页面内唯一。
    /// 在 `AccountHook` 以外的槽位调用会 panic。
    pub fn render_card_to(&self, key: &str, hook: &RenderHookCtx<'_>, sink: &mut RenderSink<'_>) {
        let HookPayload::Account { csrf, .. } = *hook.payload() else {
            panic!("AccountForm::render_card_to 只能在 AccountHook 槽位里调用");
        };
        self.card_to(key, csrf, &hook.locale().to_string(), sink);
    }

    /// 与 `render_card_to` 同一张卡片，供拿不到 hook 上下文的异步渲染使用：CSRF 与语言由调用方给出。
    pub fn into_card(
        self,
        key: &str,
        csrf: &str,
        lang: &str,
    ) -> impl RenderSsr + Send + 'static + use<> {
        let (key, csrf, lang) = (key.to_owned(), csrf.to_owned(), lang.to_owned());
        Lazy::new(move |sink: &mut RenderSink<'_>| self.card_to(&key, &csrf, &lang, sink))
    }

    fn card_to(&self, key: &str, csrf: &str, lang: &str, sink: &mut RenderSink<'_>) {
        let id = format!("kxed-account-card-{key}");
        view! {
            <section class="kxed-account-card" id={&id} data-section={key}>
                {Lazy::new(|s| self.render_to(csrf, key, lang, None, s))}
            </section>
        }
        .render_to(sink);
    }

    pub(super) fn render_to(
        &self,
        csrf: &str,
        index: &str,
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
        let prefix = format!("kxed-account-{index}");
        let prefix_ref = prefix.as_str();
        let heading = self.heading.as_deref();
        let section_id_ref = section_id.as_deref();
        let note = self.note.as_deref();
        let btn_class = self.button_class;
        let label_ref = self.label.as_str();
        view! {
            <form ..&form>
                <input type="hidden" name="csrf" value={csrf}>
                @if let (Some(heading), Some(id)) = (heading, section_id_ref) {
                    <h2 id={id}>{heading}</h2>
                }
                @if let Some(note) = note {
                    <p class="kxed-account-note">{note}</p>
                }
                {Lazy::new(|s| {
                    if let Some(error) = &self.error {
                        Alert::error(error.clone()).render_to(s);
                    }
                    for (name, value) in &self.hidden {
                        view! {
                            <input type="hidden" name={name.as_str()} value={value.as_str()}>
                        }
                        .render_to(s);
                    }
                    for input in &self.inputs {
                        input.render_to(prefix_ref, lang, s);
                    }
                    hooks::render_slot(active_hooks, AccountHook::FormActionsBefore, s);
                })}
                <button type="submit" class={btn_class}>{label_ref}</button>
                {Lazy::new(|s| {
                    hooks::render_slot(active_hooks, AccountHook::FormActionsAfter, s);
                })}
            </form>
        }
        .render_to(sink);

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
        self.form.render_to(
            &self.csrf,
            &self.index.to_string(),
            &self.lang,
            hook_view,
            sink,
        );
    }
}
