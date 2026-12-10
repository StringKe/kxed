use super::EditPage;
use crate::fly::resource::{access::authorize, ResourceContract, ResourceOperation};
use crate::sdui::{FormState, MountReason, ProcedureRunner, Viewer};
use serde_json::Value;

impl<R: ResourceContract> EditPage<R> {
    pub(super) async fn load(
        &mut self,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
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
        let found = self.resource.find(viewer, &id).await;
        let value = match found {
            Ok(record) => self.resource.edit_record_value(&record),
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        if let Some(field) = R::version_field() {
            self.version.set_expected(value[field].clone());
        }
        let prepared = self.resource.mount_form(viewer, reason, value).await;
        match prepared {
            Ok(form) => {
                self.record = form.clone();
                self.form.fill(form);
                self.id = Some(id);
                let schema = self.resource.edit_form();
                if let Err(error) = crate::fly::resource::pages::form::load_async_options(
                    &schema,
                    viewer,
                    &self.language,
                    &mut self.form,
                )
                .await
                {
                    self.record = Value::Null;
                    self.form = FormState::new();
                    self.id = None;
                    self.error = Some(error);
                }
            }
            Err(error) => self.error = Some(error),
        }
        if self.error.is_none() {
            if let Err(error) = self
                .actions
                .refresh(
                    &self.resource,
                    viewer,
                    runner,
                    self.id.iter().map(ToString::to_string),
                    false,
                )
                .await
            {
                self.record = Value::Null;
                self.form = FormState::new();
                self.actions.clear();
                self.revealed_secret = None;
                self.error = Some(error);
            } else if let Some(secret) = self
                .resource
                .secret_reveal()
                .and_then(|store| store.take(viewer))
            {
                self.revealed_secret = Some(secret);
            }
        }
    }
}
