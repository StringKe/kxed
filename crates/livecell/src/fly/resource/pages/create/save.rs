//! 新建页的保存：校验、写入，成功后按 `AfterCreate` 跳转。

use super::CreatePage;
use crate::SubmitRejectionKind;
use crate::fly::i18n;
use crate::fly::panel::PanelDefaults;
use crate::fly::parts::form::{PendingSaveConfirm, expired_confirm_message};
use crate::fly::resource::feedback::{form_write_error, notify_error};
use crate::fly::resource::pages::{AfterCreate, can_view};
use crate::fly::resource::{ResourceContract, audit, denied};
use crate::sdui::EventCtx;
use serde_json::Value;

impl<R: ResourceContract> CreatePage<R> {
    /// 逐块覆写新建页槽位（`header`/`actions`/`summary`/`content`/`sidebar`/`footer`）。
    pub fn slots<F>(mut self, f: F) -> Self
    where
        F: Fn(&crate::fly::resource::PageSlotCtx<'_>) -> crate::fly::resource::PageSlots
            + Send
            + Sync
            + 'static,
    {
        self.actions
            .merge_actions(crate::fly::resource::page_slots::probe_slot_actions(&f));
        self.slots = Some(std::sync::Arc::new(f));
        self
    }

    pub(super) fn render_form<'a>(
        &'a self,
        ctx: crate::sdui::RenderCtx<'a>,
    ) -> impl crate::sdui::RenderSsr + 'a {
        let submit = crate::sdui::Button::make(i18n::label(&ctx, &self.submit_label))
            .action(crate::fly::resource::ACTION_SAVE)
            .color(crate::sdui::Color::Primary);
        let cancel =
            crate::sdui::Link::make(i18n::label(&ctx, &self.cancel_label), self.list.clone())
                .skeleton(self.routes.skeletons().list.clone());
        super::form::render(
            ctx,
            super::form::FormView {
                schema: self
                    .resource
                    .form_for(crate::fly::resource::FormScope::Create),
                key: None,
                submit,
                cancel,
                error: self.form_error.as_deref(),
                pending_confirm: self
                    .pending_confirm
                    .as_ref()
                    .map(PendingSaveConfirm::confirm),
                unsaved: self.form.is_dirty(),
                local_choices: !self.form.has_wildcard_watcher(),
                submit_any_step: false,
            },
        )
    }

    /// 校验并取出提交内容；不通过时字段错误已写回表单，返回 `None`。
    async fn submitted(&self, ctx: &mut EventCtx<'_>) -> Option<Value> {
        let validator = self
            .resource
            .validator_for(crate::fly::resource::FormScope::Create);
        let dehydrator = self
            .resource
            .dehydrator_for(crate::fly::resource::FormScope::Create);
        let Some(mut data) = self.form.submit(&validator, &dehydrator, ctx) else {
            let fields = ctx.error_fields();
            denied::rejected_on(
                &self.resource,
                ctx.viewer(),
                "create",
                SubmitRejectionKind::Validation,
                [],
                fields,
            )
            .await;
            return None;
        };
        PanelDefaults::current().normalize_json_text(&mut data);
        Some(data)
    }

    pub(super) async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        self.pending_confirm = None;
        let Some(data) = self.submitted(ctx).await else {
            return;
        };
        match self.resource.confirm_create(ctx.viewer(), &data).await {
            Ok(Some(confirm)) => {
                self.pending_confirm = Some(PendingSaveConfirm::new(confirm, data));
                return;
            }
            Ok(None) => {}
            Err(error) => {
                if let Some(store) = self.resource.feedback() {
                    store.clear(ctx.viewer());
                }
                self.form_error = form_write_error(ctx, &error);
                denied::report_on(&self.resource, ctx.viewer(), &error, "create", []).await;
                return;
            }
        }
        self.commit_create(data, ctx).await;
    }

    pub(super) async fn confirm_save(&mut self, ctx: &mut EventCtx<'_>) {
        let Some(pending) = self.pending_confirm.take() else {
            self.form_error = Some(expired_confirm_message(ctx));
            return;
        };
        self.form_error = None;
        // 确认开着时规则的结论可能已经变了，例如选项下架、时间过期。
        if self.submitted(ctx).await.is_some() {
            self.commit_create(pending.data, ctx).await;
        }
    }

    async fn commit_create(&mut self, data: Value, ctx: &mut EventCtx<'_>) {
        let outcome = self.resource.create(ctx.viewer(), &data).await;
        match outcome {
            Ok(id) => {
                audit::record_mutation::<R>(ctx.viewer(), "create", [id.to_string()], &data).await;
                let has_feedback = self
                    .resource
                    .feedback()
                    .is_some_and(|store| store.has_pending(ctx.viewer()));
                if !has_feedback {
                    let resource = R::localized_label(&ctx).into();
                    let created = i18n::text(&ctx, "fly-created", &[("resource", resource)]);
                    ctx.notify("success", created);
                }
                let after = self
                    .after_create
                    .unwrap_or_else(|| PanelDefaults::current().current_after_create());
                let raw = id.to_string();
                let url = match after {
                    AfterCreate::Edit => self
                        .routes
                        .append_return_to(self.routes.edit(&raw), &self.list),
                    AfterCreate::View if can_view(&self.resource, ctx.viewer(), &id).await => self
                        .routes
                        .append_return_to(self.routes.view(&raw), &self.list),
                    AfterCreate::Index | AfterCreate::View => self.list.clone(),
                };
                ctx.navigate(url);
            }
            // 记录可能已经落库，留在表单上再点保存会多建一条。
            Err(error) if error.is_unconfirmed() => {
                notify_error(ctx, &error);
                ctx.navigate(self.list.clone());
            }
            Err(error) => {
                if let Some(store) = self.resource.feedback() {
                    store.clear(ctx.viewer());
                }
                self.form_error = form_write_error(ctx, &error);
                denied::report_on(&self.resource, ctx.viewer(), &error, "create", []).await;
            }
        }
    }
}
