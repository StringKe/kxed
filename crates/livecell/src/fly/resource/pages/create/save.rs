//! 新建页的保存：校验、写入，成功后按 `AfterCreate` 跳转。

use super::CreatePage;
use crate::fly::i18n;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::feedback::{form_write_error, notify_error};
use crate::fly::resource::pages::AfterCreate;
use crate::fly::resource::{denied, ResourceContract};
use crate::sdui::EventCtx;
use crate::SubmitRejectionKind;

impl<R: ResourceContract> CreatePage<R> {
    pub(super) async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        let validator = self.resource.create_validator();
        let dehydrator = self.resource.create_dehydrator();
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
        let outcome = self.resource.create(ctx.viewer(), &data).await;
        match outcome {
            Ok(id) => {
                let has_feedback = self
                    .resource
                    .feedback()
                    .is_some_and(|store| store.has_pending(ctx.viewer()));
                if !has_feedback {
                    let resource = R::localized_label(&ctx).into();
                    let created = i18n::text(&ctx, "fly-created", &[("resource", resource)]);
                    ctx.notify("success", created);
                }
                let url = match self.after_create {
                    AfterCreate::Index => self.list.clone(),
                    AfterCreate::Edit => self
                        .routes
                        .append_return_to(self.routes.edit(&id.to_string()), &self.list),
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
