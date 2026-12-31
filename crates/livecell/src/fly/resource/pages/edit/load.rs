use super::EditPage;
use crate::fly::i18n;
use crate::fly::parts::form::expired_confirm_message;
use crate::fly::resource::feedback::form_write_error;
use crate::fly::resource::{
    ACTION_DISMISS_FEEDBACK, ResourceAccess, ResourceContract, ResourceError, ResourceOperation,
    access::authorize, denied,
};
use crate::live::SubmitRejectionKind;
use crate::sdui::{EventCtx, FormState, MountReason, Procedures, Viewer};
use serde_json::Value;

impl<R: ResourceContract> EditPage<R> {
    pub(super) async fn confirm_save(&mut self, ctx: &mut EventCtx<'_>) {
        let Some(pending) = self.pending_confirm.take() else {
            self.form_error = Some(expired_confirm_message(ctx));
            return;
        };
        let Some(id) = self.id.clone() else {
            return;
        };
        if self.refresh_pending {
            self.form_error = Some(i18n::text(&ctx, "fly-saved-reload-failed", &[]));
            return;
        }
        self.form_error = None;
        if self.version.requires_reload() {
            self.form_error = form_write_error(ctx, &ResourceError::version_conflict());
            denied::rejected_on(
                &self.resource,
                ctx.viewer(),
                "update",
                SubmitRejectionKind::VersionConflict,
                [id.to_string()],
                [],
            )
            .await;
            return;
        }
        // 确认开着时规则的结论可能已经变了，例如选项下架、时间过期。
        if self.submitted(&id, ctx).await.is_some() {
            self.commit_update(&id, pending.data, R::version_field(), ctx)
                .await;
        }
    }

    pub(super) fn fail_auth(&mut self, error: ResourceError) {
        self.access = ResourceAccess::none();
        self.record = Value::Null;
        self.form = FormState::new();
        self.pending_confirm = None;
        self.actions.clear();
        self.revealed_secret = None;
        self.feedback.clear();
        self.error = Some(error);
    }

    pub(super) async fn load(
        &mut self,
        viewer: &Viewer,
        procedures: Option<Procedures<'_>>,
        id: R::Id,
        reason: MountReason,
    ) {
        self.access =
            match authorize(&self.resource, viewer, Some(&id), ResourceOperation::Update).await {
                Ok(access) => access,
                Err(error) => {
                    self.error = Some(error);
                    return;
                }
            };
        let resource = &self.resource;
        let schema = resource.form_for(crate::fly::resource::FormScope::Edit);
        let id_str = id.to_string();
        let form_viewer = viewer.with_fresh_result();
        let load_form = async {
            let record = resource.find(viewer, &id).await?;
            let value = resource.edit_record_value(&record);
            let expected = R::version_field().map(|field| value[field].clone());
            let prepared = resource.mount_form(&form_viewer, reason, value).await?;
            let stateful =
                crate::sdui::fields::select::async_options::load_stateful_schema_options(
                    &schema,
                    viewer,
                    &self.language,
                    &prepared,
                    procedures,
                )
                .await?;
            Ok::<_, ResourceError>((prepared, expected, stateful))
        };
        let load_options =
            crate::sdui::fields::select::async_options::load_stateless_schema_options(
                &schema,
                None,
                viewer,
                &self.language,
            );
        let runner = procedures.map(|procedures| procedures.runner());
        let refresh_actions = self
            .actions
            .refresh(resource, viewer, runner, [id_str], false);
        let (form_res, options_res, actions_res) =
            tokio::join!(load_form, load_options, refresh_actions);
        let (prepared, expected, stateful_options) = match form_res {
            Ok(triple) => triple,
            Err(error) => {
                if let Some(store) = self.resource.feedback() {
                    store.clear(&form_viewer);
                    store.clear(viewer);
                }
                self.actions.clear();
                self.error = Some(error);
                return;
            }
        };
        let mut options = match options_res {
            Ok(options) => options,
            Err(error) => {
                if let Some(store) = self.resource.feedback() {
                    store.clear(&form_viewer);
                    store.clear(viewer);
                }
                self.actions.clear();
                self.error = Some(error);
                return;
            }
        };
        options.extend(stateful_options);
        if let Err(error) = actions_res {
            if let Some(store) = self.resource.feedback() {
                store.clear(&form_viewer);
                store.clear(viewer);
            }
            self.actions.clear();
            self.error = Some(error);
            return;
        }
        if let Some(expected) = expected {
            self.version.set_expected(expected);
        }
        self.actions
            .set_record_values([(id.to_string(), prepared.clone())]);
        self.record = prepared.clone();
        self.form.fill(prepared);
        self.form.set_async_options(options);
        self.id = Some(id);
        if let Some(secret) = self
            .resource
            .secret_reveal()
            .and_then(|store| store.take(viewer))
        {
            self.revealed_secret = Some(secret);
        }
        let store = self.resource.feedback();
        self.feedback
            .replace_taken(store, viewer, ACTION_DISMISS_FEEDBACK);
        self.feedback
            .push_taken(store, &form_viewer, ACTION_DISMISS_FEEDBACK);
    }
}
