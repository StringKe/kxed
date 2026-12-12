use crate::fly::ResourceContract;
use crate::runtime::recovery::Signer;
use crate::sdui::schema::ClosureCtx;
use crate::store::rendered::{self, RenderedCollection};
use crate::{ComponentUpdate, EventCtx, MountCtx, RenderCtx, RenderOperation};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct DraftVersion {
    expected: Value,
    signer: Option<Signer>,
    restored: bool,
    requires_reload: bool,
    form_revision: u64,
}

impl DraftVersion {
    pub(super) fn bind<R: ResourceContract>(&mut self, ctx: &mut MountCtx<'_>, record: &Value) {
        let Some(field) = R::version_field() else {
            return;
        };
        let Some(recovery) = ctx.take_recovery() else {
            return;
        };
        self.signer = recovery.signer;
        self.restored = restores_form_values::<R>(ctx, record, &recovery.updates);
        let valid = self
            .signer
            .as_mut()
            .is_some_and(|signer| signer.verify(field, &self.expected));
        self.requires_reload = self.restored && !valid;
    }

    pub(super) fn remember(&self, ctx: &RenderCtx<'_>, field: Option<&str>) {
        if self.requires_reload {
            return;
        }
        if let (Some(signer), Some(field)) = (&self.signer, field) {
            ctx.remember_recovery_proof(|| signer.sign(field, &self.expected));
        }
    }

    pub(super) fn set_expected(&mut self, version: Value) {
        self.expected = version;
    }

    pub(super) fn expected(&self) -> &Value {
        &self.expected
    }

    pub(super) fn requires_reload(&self) -> bool {
        self.requires_reload
    }

    pub(super) fn restored(&self) -> bool {
        self.restored
    }

    pub(super) fn saved(&mut self) {
        self.restored = false;
    }

    pub(super) fn form_key(&self) -> String {
        format!("resource-form-{}", self.form_revision)
    }

    pub(super) fn replace_form(&mut self) {
        self.form_revision = self.form_revision.saturating_add(1);
    }
}

fn restores_form_values<R: ResourceContract>(
    ctx: &MountCtx<'_>,
    record: &Value,
    updates: &[ComponentUpdate],
) -> bool {
    // 与 FormState::current 一致：顶层框架命名空间不能进入编辑页的提交面。
    let updates: Vec<_> = updates
        .iter()
        .filter_map(|update| {
            let path = update.path.strip_prefix("field:")?;
            (!path.starts_with('$')).then_some((path, &update.value))
        })
        .collect();
    if updates.is_empty() {
        return false;
    }
    if updates
        .iter()
        .any(|(_, value)| !value.is_u64() && !value.is_i64())
    {
        return true;
    }
    let errors = BTreeMap::new();
    let schema_ctx =
        ClosureCtx::for_render(&errors, record, ctx.viewer(), RenderOperation::Mount, false)
            .with_language(ctx.locale(), ctx.catalog());
    let (_, registered) = rendered::collect(|| R::form().render_to_string(&schema_ctx));
    if updates.iter().any(|(path, _)| {
        !matches!(
            registered.get(*path),
            Some(RenderedCollection::Cursor { .. })
        )
    }) {
        return true;
    }
    R::dehydrator().cursor_updates_affect_form(record, ctx.viewer(), &updates)
}

pub(super) fn preserved_cursors<R: ResourceContract>(
    ctx: &EventCtx<'_>,
    record: &Value,
) -> BTreeSet<String> {
    let cursors: Vec<_> = ctx
        .field_store()
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(path, value)| {
            (!path.starts_with('$')
                && (value.is_i64() || value.is_u64())
                && ctx.is_rendered_cursor(path))
            .then_some((path.as_str(), value))
        })
        .collect();
    if cursors.is_empty()
        || R::dehydrator().cursor_updates_affect_form(record, ctx.viewer(), &cursors)
    {
        return BTreeSet::new();
    }
    cursors
        .into_iter()
        .map(|(path, _)| path.to_owned())
        .collect()
}
