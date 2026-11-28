use super::EditPage;
use crate::resource::{access::authorize, ResourceContract, ResourceOperation};
use kxed_livecell_sdui::{FormState, MountReason, ProcedureRunner, Viewer};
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
            Ok(record) => R::record_value(&record),
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let prepared = self.resource.mount_form(viewer, reason, value).await;
        match prepared {
            Ok(form) => {
                self.record = form.clone();
                self.form.fill(form);
                self.id = Some(id);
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
                self.error = Some(error);
            }
        }
    }
}
