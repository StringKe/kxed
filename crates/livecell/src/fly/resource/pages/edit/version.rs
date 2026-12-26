//! 编辑页乐观锁适配器：薄包装 `fly::parts::DraftVersion`，与 `FlyForm` 共享同一套版本校验与游标保留逻辑。

use crate::fly::parts::form::version as shared;
use crate::fly::{FormScope, ResourceContract};
use crate::{EventCtx, MountCtx, RenderCtx};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct DraftVersion(shared::DraftVersion);

impl DraftVersion {
    pub(super) fn bind<R: ResourceContract>(
        &mut self,
        resource: &R,
        ctx: &mut MountCtx<'_>,
        record: &Value,
    ) {
        let schema = resource.form_for(FormScope::Edit);
        let dehydrator = resource.dehydrator_for(FormScope::Edit);
        self.0
            .bind(ctx, R::version_field(), &schema, &dehydrator, record, None);
    }

    pub(super) fn remember(&self, ctx: &RenderCtx<'_>, field: Option<&str>) {
        self.0.remember(ctx, field);
    }

    pub(super) fn set_expected(&mut self, version: Value) {
        self.0.set_expected(version);
    }

    pub(super) fn expected(&self) -> &Value {
        self.0.expected()
    }

    pub(super) fn requires_reload(&self) -> bool {
        self.0.requires_reload()
    }

    pub(super) fn restored(&self) -> bool {
        self.0.is_restored()
    }

    pub(super) fn saved(&mut self) {
        self.0.saved();
    }

    pub(super) fn form_key(&self) -> String {
        self.0.form_key("resource-form")
    }

    pub(super) fn replace_form(&mut self) {
        self.0.replace_form();
    }
}

pub(super) fn preserved_cursors<R: ResourceContract>(
    resource: &R,
    ctx: &EventCtx<'_>,
    record: &Value,
) -> BTreeSet<String> {
    let dehydrator = resource.dehydrator_for(FormScope::Edit);
    shared::preserved_cursors(ctx, None, &dehydrator, record)
}
