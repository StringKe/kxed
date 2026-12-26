//! 新建页的保存：校验、写入，成功后按 `AfterCreate` 跳转。

use super::CreatePage;
use crate::SubmitRejectionKind;
use crate::fly::i18n;
use crate::fly::panel::PanelDefaults;
use crate::fly::parts::form::PendingSaveConfirm;
use crate::fly::resource::feedback::{form_write_error, notify_error};
use crate::fly::resource::pages::{AfterCreate, can_view};
use crate::fly::resource::{ResourceContract, audit, denied};
use crate::sdui::EventCtx;
use serde_json::Value;

impl<R: ResourceContract> CreatePage<R> {
    pub(super) async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        self.pending_confirm = None;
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
            return;
        };
        PanelDefaults::current().normalize_json_text(&mut data);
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
            return;
        };
        self.form_error = None;
        self.commit_create(pending.data, ctx).await;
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
