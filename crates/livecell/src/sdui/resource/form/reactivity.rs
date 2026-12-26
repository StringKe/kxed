//! 字段自声明联动调度器：统一处理同步/异步字段回调、Repeater 模板路径匹配、序号乱序保护与 `depends_on` 级联刷新。

use super::change::scoped_path;
use super::reactivity_cascade::refresh_dependents;
use super::reactivity_options::{
    collect_schema_fields, handle_remote_options_event, match_field_entry, row_scope_of,
};
use super::{FormState, is_display_path};
use crate::sdui::schema::{
    FieldMutationOp, FieldMutations, FieldUpdateCtx, FieldUpdateInput, Schema, is_blank_value,
    resolve_sibling,
};
use crate::sdui::{ComponentEvent, EventCtx, FieldChange, LiveResult};
use std::collections::{BTreeMap, BTreeSet};

const MAX_CASCADE_DEPTH: usize = 8;

/// `FormState::handle_schema_event` 的处理结果。
#[derive(Clone, Debug, PartialEq)]
pub enum SchemaEventOutcome {
    /// 事件不属于本表单。
    Ignored,
    /// 事件已由本表单处理（如远程选项搜索或翻页）。
    Handled,
    /// 普通字段值更新事件（已执行全部自声明联动与依赖刷新）。
    Changed(FieldChange),
}

impl SchemaEventOutcome {
    pub const fn is_handled(&self) -> bool {
        !matches!(self, Self::Ignored)
    }

    pub const fn change(&self) -> Option<&FieldChange> {
        match self {
            Self::Changed(change) => Some(change),
            Self::Ignored | Self::Handled => None,
        }
    }
}

impl FormState {
    /// 当前表单全局单调递增的事件序号。
    pub const fn current_seq(&self) -> u64 {
        self.event_seq
    }

    /// 指定字段路径最后一次写入的序号；未写入过返回 0。
    pub fn field_seq(&self, field: &str) -> u64 {
        self.field_seq.get(field).copied().unwrap_or(0)
    }

    /// 供渲染期精准 `local_choices` 判断：是否存在通配 `watch_any` 监听器。
    #[cfg(feature = "fly")]
    pub(crate) fn has_wildcard_watcher(&self) -> bool {
        self.watchers.iter().any(|watcher| watcher.field.is_none())
    }

    /// 供渲染期精准 `local_choices` 登记：显式 `watch(field, ...)` 监听的具体字段路径。
    #[cfg(feature = "fly")]
    pub(crate) fn watched_fields(&self) -> Vec<String> {
        self.watchers
            .iter()
            .filter_map(|watcher| watcher.field.clone())
            .collect()
    }

    /// 真实 runtime 下与 `current()` 等价；脱离 runtime 的单元测试中叠加本地 `observed` 快照，保证联动读写一致。
    pub(super) fn effective_state(&self, fields: crate::store::FieldView<'_>) -> serde_json::Value {
        if fields.field_store().is_null() && !self.observed.is_empty() {
            super::merged_current(&self.initial, self.scope.as_deref(), fields, &self.observed)
        } else {
            self.current(fields)
        }
    }

    pub(super) fn bump_seq(&mut self) -> u64 {
        self.event_seq = self.event_seq.saturating_add(1);
        self.event_seq
    }

    pub(super) fn bump_field_seq(&mut self, field: &str) -> u64 {
        let seq = self.bump_seq();
        self.field_seq.insert(field.to_owned(), seq);
        seq
    }

    /// 统一认领表单事件：优先处理远程选项搜索/翻页，再执行字段同步/异步自声明联动与 `depends_on` 级联刷新。
    pub async fn handle_schema_event(
        &mut self,
        schema: &Schema,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<SchemaEventOutcome> {
        if handle_remote_options_event(self, schema, event, ctx).await? {
            return Ok(SchemaEventOutcome::Handled);
        }
        let Some(change) = self.handle_event(event, ctx) else {
            return Ok(SchemaEventOutcome::Ignored);
        };
        if !change.is_changed() {
            return Ok(SchemaEventOutcome::Changed(change));
        }
        let trigger = change.field().to_owned();
        let start_seq = self.bump_field_seq(&trigger);
        let row_scope = row_scope_of(&trigger);
        let initial_state = self.effective_state(ctx.fields());
        let entries = collect_schema_fields(schema, &initial_state, ctx);
        let mut changed_paths = BTreeSet::new();
        changed_paths.insert(trigger.clone());

        if let Some(entry) = match_field_entry(&entries, &trigger) {
            let sync_hooks = entry.field.reactivity.on_updated.clone();
            let async_hooks = entry.field.reactivity.on_updated_async.clone();

            if !sync_hooks.is_empty() {
                let mut pending = BTreeMap::new();
                let mut hook_error = None;
                {
                    let mut change_ctx = self.change_ctx(ctx, &mut pending);
                    let mut update_ctx =
                        FieldUpdateCtx::new(row_scope.as_deref(), &change, &mut change_ctx);
                    for hook in &sync_hooks {
                        if let Err(err) = hook(&mut update_ctx) {
                            hook_error = Some(err);
                            break;
                        }
                    }
                }
                self.settle_change(ctx, &pending);
                for path in pending.keys() {
                    if !is_display_path(path) {
                        self.field_seq.insert(path.clone(), start_seq);
                        changed_paths.insert(path.clone());
                    }
                }
                if let Some(err) = hook_error {
                    let msg = err.localized_message(&*ctx);
                    ctx.add_error(scoped_path(self.scope.as_deref(), &trigger), msg);
                }
            }

            if !async_hooks.is_empty() {
                let viewer = ctx.viewer().clone();
                for hook in &async_hooks {
                    let snapshot = self.effective_state(ctx.fields());
                    let input = FieldUpdateInput::new(
                        viewer.clone(),
                        trigger.clone(),
                        row_scope.clone(),
                        change.previous().cloned(),
                        change.value().clone(),
                        snapshot,
                    );
                    match hook(input).await {
                        Ok(mutations) => {
                            let written = self.apply_async_mutations_inner(
                                &trigger,
                                start_seq,
                                row_scope.as_deref(),
                                mutations,
                                ctx,
                            );
                            if let Some(paths) = written {
                                changed_paths.extend(paths);
                            }
                        }
                        Err(err) => {
                            let msg = err.localized_message(&*ctx);
                            ctx.add_error(scoped_path(self.scope.as_deref(), &trigger), msg);
                            break;
                        }
                    }
                }
            }
        }

        let mut wave = changed_paths;
        for _ in 0..MAX_CASCADE_DEPTH {
            if wave.is_empty() {
                break;
            }
            wave = refresh_dependents(self, &entries, &wave, ctx).await?;
        }

        Ok(SchemaEventOutcome::Changed(change))
    }

    /// 带序号保护地应用异步联动变更集：若触发字段已有更新序号，整批变更丢弃返回 `false`；
    /// 若某个目标字段在异步等待期间被用户改写（`field_seq[target] > start_seq`），跳过该目标以保护用户输入。
    pub fn apply_async_mutations(
        &mut self,
        trigger: &str,
        start_seq: u64,
        row_scope: Option<&str>,
        mutations: FieldMutations,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        self.apply_async_mutations_inner(trigger, start_seq, row_scope, mutations, ctx)
            .is_some()
    }

    fn apply_async_mutations_inner(
        &mut self,
        trigger: &str,
        start_seq: u64,
        row_scope: Option<&str>,
        mutations: FieldMutations,
        ctx: &mut EventCtx<'_>,
    ) -> Option<BTreeSet<String>> {
        if self.field_seq(trigger) > start_seq {
            return None;
        }
        if mutations.is_empty() {
            return Some(BTreeSet::new());
        }
        let target_seqs = self.field_seq.clone();
        let mut pending = BTreeMap::new();
        let mut notifications = Vec::new();
        {
            let mut change_ctx = self.change_ctx(ctx, &mut pending);
            for op in mutations.ops {
                match op {
                    FieldMutationOp::Set {
                        path,
                        value,
                        only_if_empty,
                    } => {
                        if path != trigger
                            && target_seqs.get(&path).copied().unwrap_or(0) > start_seq
                        {
                            continue;
                        }
                        if !only_if_empty || is_blank_value(change_ctx.get(&path).as_ref()) {
                            change_ctx.set(path, value);
                        }
                    }
                    FieldMutationOp::SetSibling {
                        name,
                        value,
                        only_if_empty,
                    } => {
                        let path = resolve_sibling(row_scope, &name);
                        if path != trigger
                            && target_seqs.get(&path).copied().unwrap_or(0) > start_seq
                        {
                            continue;
                        }
                        if !only_if_empty || is_blank_value(change_ctx.get(&path).as_ref()) {
                            change_ctx.set(path, value);
                        }
                    }
                    FieldMutationOp::SetSiblingHint { name, value } => {
                        let path = resolve_sibling(row_scope, &name);
                        change_ctx.set(path, value);
                    }
                    FieldMutationOp::Notify { level, message } => {
                        notifications.push((level, message));
                    }
                }
            }
        }
        self.settle_change(ctx, &pending);
        for (level, message) in notifications {
            ctx.notify(level, message);
        }
        let mut written = BTreeSet::new();
        for path in pending.keys() {
            if !is_display_path(path) {
                self.field_seq.insert(path.clone(), start_seq);
                written.insert(path.clone());
            }
        }
        Some(written)
    }
}
