//! 乐观锁与断线重挂草稿恢复校验：供 `EditPage` 与 `FlyForm` 共用。

use crate::runtime::recovery::Signer;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{Dehydrator, Schema};
use crate::store::rendered::{self, RenderedCollection};
use crate::{ComponentUpdate, EventCtx, MountCtx, RenderCtx, RenderOperation};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// 跟踪当前装载记录的乐观锁版本与重挂恢复签名，并在需要强制重绘输入控件时递增修订号。
#[derive(Default)]
pub struct DraftVersion {
    expected: Value,
    signer: Option<Signer>,
    restored: bool,
    requires_reload: bool,
    form_revision: u64,
}

impl DraftVersion {
    /// 绑定重挂恢复上下文：当配置了版本列且客户端回放了有效草稿时，核验签名是否匹配当前服务端版本。
    pub fn bind(
        &mut self,
        ctx: &mut MountCtx<'_>,
        version_field: Option<&str>,
        schema: &Schema,
        dehydrator: &Dehydrator,
        record: &Value,
        scope: Option<&str>,
    ) {
        let Some(field) = version_field else {
            return;
        };
        let Some((updates, signer)) = ctx
            .recovery_mut()
            .map(|recovery| (recovery.updates_arc(), recovery.take_signer(scope)))
        else {
            return;
        };
        self.signer = signer;
        self.restored = restores_form_values(ctx, schema, dehydrator, record, scope, &updates);
        let valid = self
            .signer
            .as_mut()
            .is_some_and(|signer| signer.verify(field, &self.expected));
        self.requires_reload = self.restored && !valid;
    }

    /// 在渲染期写入恢复校验签章，供下次重挂时核对版本。
    pub fn remember(&self, ctx: &RenderCtx<'_>, version_field: Option<&str>) {
        if self.requires_reload {
            return;
        }
        if let (Some(signer), Some(field)) = (&self.signer, version_field) {
            ctx.remember_recovery_proof(signer.form_scope(), || signer.sign(field, &self.expected));
        }
    }

    pub fn set_expected(&mut self, version: Value) {
        self.expected = version;
    }

    pub fn expected(&self) -> &Value {
        &self.expected
    }

    pub const fn requires_reload(&self) -> bool {
        self.requires_reload
    }

    pub const fn is_restored(&self) -> bool {
        self.restored
    }

    pub fn saved(&mut self) {
        self.restored = false;
        self.requires_reload = false;
    }

    /// 清除绑定状态（例如鉴权失效或切换记录时），保留单调递增的修订号避免重绘键复用。
    pub fn reset(&mut self) {
        self.expected = Value::Null;
        self.signer = None;
        self.restored = false;
        self.requires_reload = false;
    }

    pub fn form_key(&self, prefix: &str) -> String {
        format!("{prefix}-{}", self.form_revision)
    }

    pub fn replace_form(&mut self) {
        self.form_revision = self.form_revision.saturating_add(1);
    }
}

fn restores_form_values(
    ctx: &MountCtx<'_>,
    schema: &Schema,
    dehydrator: &Dehydrator,
    record: &Value,
    scope: Option<&str>,
    updates: &[ComponentUpdate],
) -> bool {
    let updates: Vec<(&str, &str, &Value)> = updates
        .iter()
        .filter_map(|update| {
            let full = update.path.strip_prefix("field:")?;
            let local = strip_scope(full, scope)?;
            (!local.starts_with('$')).then_some((full, local, &update.value))
        })
        .collect();
    if updates.is_empty() {
        return false;
    }
    if updates
        .iter()
        .any(|(_, _, value)| !value.is_u64() && !value.is_i64())
    {
        return true;
    }
    let errors = BTreeMap::new();
    let base_ctx =
        ClosureCtx::for_render(&errors, record, ctx.viewer(), RenderOperation::Mount, false)
            .with_language(ctx.locale(), ctx.catalog());
    let (_, registered) = rendered::collect(|| match scope {
        Some(prefix) => {
            let scoped_ctx = base_ctx.for_scope(prefix);
            schema.render_to_string(&scoped_ctx)
        }
        None => schema.render_to_string(&base_ctx),
    });
    if updates.iter().any(|(full, _, _)| {
        !matches!(
            registered.get(*full),
            Some(RenderedCollection::Cursor { .. })
        )
    }) {
        return true;
    }
    let local_updates: Vec<(&str, &Value)> = updates
        .into_iter()
        .map(|(_, local, value)| (local, value))
        .collect();
    dehydrator.cursor_updates_affect_form(record, ctx.viewer(), &local_updates)
}

/// 识别保存后仍需保留的纯展示游标字段（如向导步骤或页签游标），避免保存后把用户视角弹回首步。
pub(crate) fn preserved_cursors(
    ctx: &EventCtx<'_>,
    scope: Option<&str>,
    dehydrator: &Dehydrator,
    record: &Value,
) -> BTreeSet<String> {
    let cursors: Vec<(&str, &str, &Value)> = ctx
        .field_store()
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(path, value)| {
            let local = strip_scope(path, scope)?;
            (!local.starts_with('$')
                && (value.is_i64() || value.is_u64())
                && ctx.is_rendered_cursor(path))
            .then_some((path.as_str(), local, value))
        })
        .collect();
    let local_cursors: Vec<(&str, &Value)> = cursors
        .iter()
        .map(|(_, local, value)| (*local, *value))
        .collect();
    if cursors.is_empty()
        || dehydrator.cursor_updates_affect_form(record, ctx.viewer(), &local_cursors)
    {
        return BTreeSet::new();
    }
    cursors
        .into_iter()
        .map(|(full, _, _)| full.to_owned())
        .collect()
}

/// 保留其他作用域的未保存字段，避免多表单同页时一个表单保存后把另一个表单的草稿清掉。
pub(crate) fn preserved_other_scopes(ctx: &EventCtx<'_>, scope: Option<&str>) -> BTreeSet<String> {
    let Some(prefix) = scope else {
        return BTreeSet::new();
    };
    ctx.field_store()
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, _)| {
            let belongs = key == prefix
                || key
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('.'));
            (!belongs && !key.starts_with('$')).then(|| key.clone())
        })
        .collect()
}

fn strip_scope<'a>(path: &'a str, scope: Option<&str>) -> Option<&'a str> {
    match scope {
        Some(prefix) => path.strip_prefix(prefix)?.strip_prefix('.'),
        None => Some(path),
    }
}
