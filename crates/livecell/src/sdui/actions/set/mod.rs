//! 绑定 procedure 的一组 action：渲染前按本页记录做一次权限投影，没有权限的行不出按钮；事件到达时服务端重算 visible、disabled 与放行结果，行 key 必须在本页快照内，再构造 input 调用 procedure。

mod handle;
#[cfg(test)]
mod tests;
mod trigger;

use crate::sdui::list::ListState;
use crate::sdui::schema::{Closure, ClosureCtx, Schema};
use crate::sdui::table::{Record, TableState};
use crate::sdui::{LiveError, LiveResult, ProcedureUsage, Procedures};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};
pub use trigger::ActionTrigger;

/// `ActionSet` 统一读取记录列表与当前选中的抽象，`TableState` 与 `ListState` 共用。
pub trait ActionRecords {
    fn records(&self) -> &[Record];
    fn selection(&self, field_store: &Value) -> Vec<String>;
}

impl ActionRecords for TableState {
    fn records(&self) -> &[Record] {
        self.records()
    }

    fn selection(&self, field_store: &Value) -> Vec<String> {
        self.selection(field_store)
    }
}

impl ActionRecords for ListState {
    fn records(&self) -> &[Record] {
        self.records()
    }

    fn selection(&self, field_store: &Value) -> Vec<String> {
        self.selection(field_store)
    }
}

/// action 出现的位置，决定 input 的来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionPlacement {
    /// 每行末尾：input 是 `{<key_field>: 行 key}`。
    Row,
    /// 批量操作条：input 是 `{ids: [..]}`，取选中集合与本页 key 的交集。
    Bulk,
    /// 页面或表头：input 取 `.input(..)`，缺省空对象。
    Page,
}

/// [`ActionSet::handle`] 的结局。`Done` 之后组件重新 `load` 表格并再 `collect` 一次；`Reload` 是记录已不存在，同样要重新加载；`Failed` 的错误已写进字段、modal 或通知。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionOutcome {
    Ignored,
    Done,
    Failed,
    Reload,
}

#[derive(Clone)]
struct Entry {
    name: String,
    placement: ActionPlacement,
    procedure: &'static str,
    action: ActionTrigger,
}

/// 按 action 名记下的放行结果：行动作是放行的行 key，其余是整体是否放行。
#[derive(Default)]
struct Admitted {
    rows: HashMap<String, HashSet<String>>,
    whole: HashMap<String, bool>,
}

#[derive(Clone)]
pub struct ActionSet {
    key_field: String,
    entries: Vec<Entry>,
    misconfigured: Vec<String>,
    admitted: Arc<RwLock<Admitted>>,
    snapshot: BTreeMap<String, Value>,
}

impl Default for ActionSet {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionSet {
    pub fn new() -> Self {
        Self {
            key_field: "id".to_owned(),
            entries: Vec::new(),
            misconfigured: Vec::new(),
            admitted: Arc::default(),
            snapshot: BTreeMap::new(),
        }
    }

    /// 记录里作为行 key 的字段，缺省 `id`，与 procedure 的 `Found` 绑定键一致。
    pub fn key_field(mut self, field: impl Into<String>) -> Self {
        self.key_field = field.into();
        self
    }

    /// 行末按钮或行内 `Popconfirm`：确认后按行 key 调用 procedure。
    pub fn row(self, action: impl Into<ActionTrigger>) -> Self {
        self.with(ActionPlacement::Row, action)
    }

    pub fn bulk(self, action: impl Into<ActionTrigger>) -> Self {
        self.with(ActionPlacement::Bulk, action)
    }

    pub fn page(self, action: impl Into<ActionTrigger>) -> Self {
        self.with(ActionPlacement::Page, action)
    }

    /// 没有 `.run` 的 action 记为配置错误，[`Self::collect`] 返回内部错误；`.run` 与 `.arguments` 混写在构造 action 时就失败。
    pub fn with(mut self, placement: ActionPlacement, action: impl Into<ActionTrigger>) -> Self {
        let action = action.into();
        let name = action.name();
        match action.call() {
            Some(call) => {
                let procedure = call.procedure;
                if crate::sdui::is_recording_procedure_uses() {
                    if let Some(form) = action.modal_form() {
                        for (name, usage) in form.get(&ClosureCtx::empty()).procedure_uses() {
                            crate::sdui::record_procedure_use(name, usage);
                        }
                    }
                }
                self.entries.push(Entry {
                    name,
                    placement,
                    procedure,
                    action,
                });
            }
            None => self
                .misconfigured
                .push(format!("action `{name}` has no .run(procedure)")),
        }
        self
    }

    /// 各 action 的 `.run` mutation 加 modal 表单字段的 `remote` query。页面里构造时已自动登记，只在 mount 之后才构造的 ActionSet 才需要在 `LiveComponent::procedure_uses` 里返回它。
    pub fn procedure_uses(&self) -> Vec<(&'static str, ProcedureUsage)> {
        let mut uses = Vec::new();
        for entry in &self.entries {
            uses.push((entry.procedure, ProcedureUsage::Action));
            if let Some(form) = entry.action.modal_form() {
                uses.extend(form.get(&ClosureCtx::empty()).procedure_uses());
            }
        }
        uses
    }

    /// 交给 `Table::row_actions`：每个按钮只在本页快照里放行的行上渲染，modal key 拼成 `name:行key`。
    pub fn row_actions(&self) -> Schema {
        self.schema(ActionPlacement::Row)
    }

    pub fn bulk_actions(&self) -> Schema {
        self.schema(ActionPlacement::Bulk)
    }

    pub fn page_actions(&self) -> Schema {
        self.schema(ActionPlacement::Page)
    }

    fn schema(&self, placement: ActionPlacement) -> Schema {
        let entries = self
            .entries
            .iter()
            .filter(|entry| entry.placement == placement);
        Schema::new().components(entries.map(|entry| self.gated(entry)))
    }

    fn gated(&self, entry: &Entry) -> ActionTrigger {
        let mut action = entry.action.clone();
        let visible = action.chrome().visible.clone();
        let (admitted, name, key_field) = (
            self.admitted.clone(),
            entry.name.clone(),
            self.key_field.clone(),
        );
        if entry.placement != ActionPlacement::Row {
            action.set_visible(Closure::new(move |ctx| {
                visible.get(ctx) && read(&admitted).whole.get(&name).copied().unwrap_or(false)
            }));
            return action;
        }
        let field = key_field.clone();
        action.set_visible(Closure::new(move |ctx| {
            let Some(key) = ctx.get(&key_field).and_then(key_text) else {
                return false;
            };
            visible.get(ctx)
                && read(&admitted)
                    .rows
                    .get(&name)
                    .is_some_and(|rows| rows.contains(&key))
        }));
        let name = entry.name.clone();
        let key = field.clone();
        action.row_bound(
            move |ctx: &ClosureCtx| {
                format!(
                    "{name}:{}",
                    ctx.get(&key).and_then(key_text).unwrap_or_default()
                )
            },
            move |ctx: &ClosureCtx| vec![ctx.get(&field).cloned().unwrap_or(Value::Null)],
        )
    }

    /// 每次 `table.load()` 或 `list.load()` 之后调用：记下本页快照，并对每个 action 做一次权限投影，行动作一页只判一次。
    pub async fn collect(
        &mut self,
        state: &impl ActionRecords,
        procedures: Procedures<'_>,
    ) -> LiveResult {
        if let Some(problem) = self.misconfigured.first() {
            return Err(LiveError::internal(problem.clone()));
        }
        self.snapshot = state
            .records()
            .iter()
            .filter_map(|record| {
                Some((
                    key_text(&record.value()[&self.key_field])?,
                    record.value().clone(),
                ))
            })
            .collect();
        let keys: Vec<Value> = self
            .snapshot
            .values()
            .map(|value| value[&self.key_field].clone())
            .collect();
        let mut admitted = Admitted::default();
        for entry in &self.entries {
            if entry.placement != ActionPlacement::Row {
                admitted
                    .whole
                    .insert(entry.name.clone(), procedures.admit(entry.procedure).await?);
                continue;
            }
            let decided = procedures.admit_many(entry.procedure, keys.clone()).await?;
            let rows = keys
                .iter()
                .zip(decided)
                .filter(|(_, allowed)| *allowed)
                .filter_map(|(key, _)| key_text(key))
                .collect();
            admitted.rows.insert(entry.name.clone(), rows);
        }
        *self
            .admitted
            .write()
            .unwrap_or_else(PoisonError::into_inner) = admitted;
        Ok(())
    }
}

fn read(admitted: &RwLock<Admitted>) -> std::sync::RwLockReadGuard<'_, Admitted> {
    admitted.read().unwrap_or_else(PoisonError::into_inner)
}

/// 行 key 在 wire 上是字符串，记录里可能是数字。
pub(crate) fn key_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
