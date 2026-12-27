//! 工作台运行时编排引擎：负责托管部件的挂载、事件路由、声明式拓扑刷新与作用域代际保护。

use super::{FormEntry, PageTrigger, PageWorkbench, RefreshTarget};
use crate::fly::ResourceError;
use crate::fly::pages::PageContract;
use crate::fly::parts::FlyFormOutcome;
use crate::sdui::schema::derived::FieldSet;
use crate::sdui::schema::nested::{Collector, NestedField};
use crate::sdui::schema::{ClosureCtx, IntoSchema, Schema};
use crate::sdui::table::TableEvent;
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, MountCtx, RenderOperation, SchemaEventOutcome,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::PoisonError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum FormMatchRank {
    UnscopedFallback = 1,
    UnscopedWatched = 2,
    ScopedFallback = 3,
    UnscopedDeclared = 4,
    ScopedDeclared = 5,
}

impl<P: PageContract> PageWorkbench<P> {
    /// 挂载全部已注册部件：先同步所有 `PageTabs` 构造初始 `PageScope`，再调 `page.sync_state`，最后挂载表单与表格。
    pub(crate) async fn mount_parts(
        &mut self,
        page: &mut P,
        ctx: &mut MountCtx<'_>,
    ) -> Result<(), ResourceError> {
        for entry in &mut self.tabs {
            entry.tabs.sync_mount(ctx);
            if let Some(slug) = entry.tabs.active_slug() {
                self.scope.set(entry.key, slug.to_owned());
            }
        }
        page.sync_state(&self.scope, ctx.viewer()).await?;
        for entry in &mut self.forms {
            let schema = (entry.schema)(page, &self.scope);
            let initial = (entry.load)(page, &self.scope);
            entry.form.load(ctx, &schema, initial).await?;
        }
        for entry in &mut self.tables {
            let source = (entry.source)(page, &self.scope);
            entry.table.set_source(source);
            entry.table.mount(ctx).await?;
        }
        Ok(())
    }

    /// 将页面事件按确定顺序路由到已注册部件（`PageTabs` -> `FlyForm` -> `FlyTable`）；
    /// 返回 `Ok(true)` 表示事件已被工作台认领并完成声明式刷新。
    pub(crate) async fn dispatch_event(
        &mut self,
        page: &mut P,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Result<bool, ResourceError> {
        // 1. 维度 Tab 切换：更新 PageScope、递增代际、清理表单瞬态并触发 ScopeChanged。
        for entry in &mut self.tabs {
            if let Some(slug) = entry.tabs.handle_event(event, ctx) {
                let key = entry.key;
                self.scope.set(key, slug);
                self.scope.bump_epoch();
                for f in &mut self.forms {
                    f.form.set_form_error(None);
                }
                self.run_refresh(page, &[PageTrigger::ScopeChanged(key)], true, ctx)
                    .await?;
                return Ok(true);
            }
        }

        // 2. 嵌入式表格事件（精确匹配 `$table.<name>.*` 与表内动作，先于无 scope 表单防止吞掉表格字段事件）。
        for entry in &mut self.tables {
            if entry.table.handle_event(event, ctx).await != TableEvent::Ignored {
                return Ok(true);
            }
        }

        // 3. 表单字段变更 / 远程选项搜索：先按作用域与已声明字段确定归属表单，再只走一次现有联动入口。
        if matches!(event.operation, ComponentOperation::Update { .. }) {
            let Some((idx, schema)) = self.resolve_update_form(page, event, ctx) else {
                return Ok(false);
            };
            match self.forms[idx]
                .form
                .handle_schema_event(&schema, event, ctx)
                .await?
            {
                SchemaEventOutcome::Ignored => return Ok(false),
                SchemaEventOutcome::Handled => return Ok(true),
                SchemaEventOutcome::Changed(change) => {
                    if change.is_changed() {
                        let trigger = PageTrigger::FieldChanged {
                            form: self.forms[idx].key,
                            field: change.field().to_owned(),
                        };
                        self.run_refresh(page, &[trigger], false, ctx).await?;
                    }
                    return Ok(true);
                }
            }
        }

        // 4. 表单提交 / 受保护重载。
        for idx in 0..self.forms.len() {
            if self.forms[idx].form.is_submit_event(event) {
                let entry = &mut self.forms[idx];
                let key = entry.key;
                let epoch = self.scope.epoch();
                let scope_snap = self.scope.clone();
                let schema = (entry.schema)(page, &scope_snap);
                let submit_fn = &entry.submit;
                let outcome = entry
                    .form
                    .submit_with(&schema, ctx, |data| submit_fn(page, &scope_snap, data))
                    .await;
                if outcome == FlyFormOutcome::Saved && self.scope.epoch() == epoch {
                    self.run_refresh(page, &[PageTrigger::FormSaved(key)], false, ctx)
                        .await?;
                }
                return Ok(true);
            }
            if self.forms[idx].form.is_reload_event(event) {
                let key = self.forms[idx].key;
                page.sync_state(&self.scope, ctx.viewer()).await?;
                let fresh = (self.forms[idx].load)(page, &self.scope);
                if self.forms[idx].form.finish_reload(ctx, Ok(fresh)) {
                    self.run_refresh(page, &[PageTrigger::FormReloaded(key)], false, ctx)
                        .await?;
                }
                return Ok(true);
            }
        }

        Ok(false)
    }

    fn resolve_update_form(
        &self,
        page: &P,
        event: &ComponentEvent,
        ctx: &EventCtx<'_>,
    ) -> Option<(usize, Schema)> {
        let raw_path = event.target.strip_prefix("field:")?;
        let mut best: Option<(FormMatchRank, usize, Schema)> = None;
        for (idx, entry) in self.forms.iter().enumerate() {
            let Some(local_path) = strip_form_scope(raw_path, entry.form.scope()) else {
                continue;
            };
            if is_display_path(local_path) {
                continue;
            }
            let schema = (entry.schema)(page, &self.scope);
            let Some(rank) = classify_form_update(entry, &schema, local_path, ctx) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|(best_rank, _, _)| rank > *best_rank)
            {
                best = Some((rank, idx, schema));
            }
        }
        best.map(|(_, idx, schema)| (idx, schema))
    }

    /// 按 `RefreshPlan` 拓扑序（`State -> Form -> Table`）去重刷新受影响区块；
    /// `reset_table_pages` 在切换范围时为 `true`，确保表格页码回到第 1 页不串数据。
    pub(crate) async fn run_refresh(
        &mut self,
        page: &mut P,
        triggers: &[PageTrigger],
        reset_table_pages: bool,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        let targets = self.plan.targets_for(triggers);
        if targets.is_empty() {
            return Ok(());
        }
        let refresh_all = targets.contains(&RefreshTarget::All);
        if refresh_all || targets.contains(&RefreshTarget::State) {
            page.sync_state(&self.scope, ctx.viewer()).await?;
        }
        for entry in &mut self.forms {
            if refresh_all || targets.contains(&RefreshTarget::Form(entry.key)) {
                let schema = (entry.schema)(page, &self.scope);
                let initial = (entry.load)(page, &self.scope);
                entry.form.reload(ctx, &schema, initial).await?;
            }
        }
        for entry in &mut self.tables {
            if refresh_all || targets.contains(&RefreshTarget::Table(entry.key)) {
                let source = (entry.source)(page, &self.scope);
                if reset_table_pages {
                    entry.table.state_mut().reset_page();
                    entry.table.reload_source_keeping_url(source, ctx).await?;
                } else {
                    entry.table.reload_with_source(source, ctx).await?;
                }
            }
        }
        Ok(())
    }
}

fn strip_form_scope<'a>(raw_path: &'a str, scope: Option<&str>) -> Option<&'a str> {
    match scope {
        Some(scope) => match raw_path.strip_prefix(scope) {
            Some(rest) if rest.starts_with('.') => Some(&rest[1..]),
            _ => None,
        },
        None => Some(raw_path),
    }
}

fn is_display_path(path: &str) -> bool {
    path.split('.').any(|segment| segment.starts_with('$'))
}

fn split_control_suffix(path: &str) -> (&str, &str) {
    let (name, control) = path.rsplit_once(':').unwrap_or((path, ""));
    match control {
        "search" | "page" | "mention" => (name, control),
        _ => (path, ""),
    }
}

fn classify_form_update<P>(
    entry: &FormEntry<P>,
    schema: &Schema,
    local_path: &str,
    ctx: &EventCtx<'_>,
) -> Option<FormMatchRank> {
    let scoped = entry.form.scope().is_some();
    let (field_name, control) = split_control_suffix(local_path);
    if !control.is_empty() {
        let state = entry.form.form_state().current(ctx.fields());
        let entries = collect_schema_fields(schema, &state, ctx);
        let matched = match_field_entry(&entries, field_name)?;
        let has_remote = matched.field.options_procedure.is_some()
            || matched.field.remote_options_loader.is_some();
        return has_remote.then_some(if scoped {
            FormMatchRank::ScopedDeclared
        } else {
            FormMatchRank::UnscopedDeclared
        });
    }
    if local_path.contains(':') {
        return None;
    }
    let state = entry.form.form_state().current(ctx.fields());
    let entries = collect_schema_fields(schema, &state, ctx);
    if match_field_entry(&entries, local_path).is_some() {
        return Some(if scoped {
            FormMatchRank::ScopedDeclared
        } else {
            FormMatchRank::UnscopedDeclared
        });
    }
    if scoped {
        return Some(FormMatchRank::ScopedFallback);
    }
    if entry
        .form
        .form_state()
        .watched_fields()
        .iter()
        .any(|watched| watched == local_path)
    {
        return Some(FormMatchRank::UnscopedWatched);
    }
    Some(FormMatchRank::UnscopedFallback)
}

fn collect_schema_fields(schema: &Schema, state: &Value, ctx: &EventCtx<'_>) -> Vec<NestedField> {
    let errors = BTreeMap::new();
    let closure_ctx =
        ClosureCtx::for_render(&errors, state, ctx.viewer(), RenderOperation::Event, false)
            .with_language(ctx.locale(), ctx.catalog());
    let mut fields = FieldSet::default();
    fields.source(schema.clone().into_schema());
    fields.include_hidden_containers();
    let mut queue = fields.entries(&closure_ctx);
    let mut seen_templates = BTreeSet::new();
    let mut idx = 0;
    while idx < queue.len() {
        let name = queue[idx].name.clone();
        let scope = queue[idx].scope.clone();
        let template = queue[idx].field.template_nested.clone();
        idx += 1;
        if let Some(template_render) = template
            && seen_templates.insert(name)
        {
            let collector = Collector::default();
            let scoped = if scope.is_empty() {
                closure_ctx
            } else {
                closure_ctx.for_scope(&scope)
            };
            let scope_ctx = scoped.collecting_all_into(&collector);
            template_render(&scope_ctx);
            let nested = collector
                .into_inner()
                .unwrap_or_else(PoisonError::into_inner);
            queue.extend(nested);
        }
    }
    queue
}

fn match_field_entry<'a>(entries: &'a [NestedField], path: &str) -> Option<&'a NestedField> {
    if let Some(exact) = entries.iter().find(|entry| entry.name == path) {
        return Some(exact);
    }
    let normalized = normalize_field_path(path);
    (normalized != path)
        .then(|| entries.iter().find(|entry| entry.name == normalized))
        .flatten()
}

fn normalize_field_path(path: &str) -> String {
    path.split('.')
        .map(|segment| {
            if !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()) {
                "*"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}
