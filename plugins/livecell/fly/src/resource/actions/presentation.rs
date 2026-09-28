use super::{ActionScope, ActionState, ResourceAction};
use crate::resource::feedback::delete_confirm;
use crate::resource::ACTION_DELETE;
use kxed_livecell_sdui::{
    cell_text, Action, ActionGroup, ClosureCtx, Color, Html, ResourcePage, SchemaComponent, Table,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

/// 每行最多平铺的操作控件数，「More」触发按钮与删除各占一个。
const ROW_ACTION_LIMIT: usize = 3;

/// 列表行的删除：按行裁决是否出现，确认用 Popconfirm。
pub(crate) struct RowDelete {
    label: String,
    allowed: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

impl RowDelete {
    pub fn new(label: String, allowed: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        Self {
            label,
            allowed: Arc::new(allowed),
        }
    }
}

impl ActionState {
    /// Record 动作与删除合成一组行操作；Bulk 动作进表格选中后出现的 ActionBar。
    pub fn table(
        &self,
        mut table: Table,
        key_field: &'static str,
        delete: Option<RowDelete>,
    ) -> Table {
        let mut record = Vec::new();
        for action in &self.actions {
            let Some(allowed) = self
                .allowed
                .get(&action.name)
                .filter(|keys| !keys.is_empty())
                .cloned()
            else {
                continue;
            };
            match action.scope {
                ActionScope::Record => record.push((action.clone(), allowed)),
                ActionScope::Bulk if self.bulk => {
                    table = table.selectable().bulk_action(BulkAction {
                        action: action.clone(),
                        allowed,
                    });
                }
                _ => {}
            }
        }
        if record.is_empty() && delete.is_none() {
            return table;
        }
        table.row_action(RowActions {
            actions: record,
            delete,
            key_field,
        })
    }

    pub fn page(&self, mut page: ResourcePage, record: Option<&str>) -> ResourcePage {
        for action in &self.actions {
            let id = match action.scope {
                ActionScope::Page => None,
                ActionScope::Record if record.is_some() => record.map(str::to_string),
                _ => continue,
            };
            if !self
                .allowed
                .get(&action.name)
                .is_some_and(|allowed| allowed.contains(&id))
            {
                continue;
            }
            let arguments = id.clone().map(Value::String).into_iter().collect();
            page = page.action(action.bound(id.as_deref(), arguments));
        }
        page
    }
}

/// 一行的操作：已授权的 Record 动作在前，超过上限时收进「More」菜单；删除固定在末尾平铺，
/// 与常用操作保持距离，也不进菜单，因为 Popconfirm 需要贴着自己的触发按钮。
struct RowActions {
    actions: Vec<(ResourceAction, BTreeSet<Option<String>>)>,
    delete: Option<RowDelete>,
    key_field: &'static str,
}

impl SchemaComponent for RowActions {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        let id = cell_text(ctx.get(self.key_field));
        if id.is_empty() {
            return Html::default();
        }
        let actions: Vec<Action> = self
            .actions
            .iter()
            .filter(|(_, allowed)| allowed.contains(&Some(id.clone())))
            .map(|(action, _)| action.bound(Some(&id), vec![Value::String(id.clone())]))
            .collect();
        let delete = self
            .delete
            .as_ref()
            .filter(|delete| (delete.allowed)(id.as_str()))
            .map(|delete| {
                delete_confirm(&delete.label)
                    .key(format!("{ACTION_DELETE}:{id}"))
                    .arguments([Value::String(id.clone())])
            });
        let reserved = usize::from(delete.is_some());
        let inline = if actions.len() + reserved <= ROW_ACTION_LIMIT {
            actions.len()
        } else {
            ROW_ACTION_LIMIT - 1 - reserved
        };
        let mut parts = Vec::new();
        if !actions.is_empty() {
            let group = ActionGroup::make(actions)
                .label("More")
                .color(Color::Gray)
                .outlined()
                .key(format!("row-{id}"))
                .overflow(inline);
            parts.push(group.render_schema(ctx));
        }
        if let Some(delete) = delete {
            parts.push(delete.render_schema(ctx));
        }
        Html::fragment(parts)
    }
}

/// 渲染时的选中集合只决定按钮是否出现，执行对象在应用时按表格当前选中解析。
struct BulkAction {
    action: ResourceAction,
    allowed: BTreeSet<Option<String>>,
}

impl SchemaComponent for BulkAction {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        let Some(ids) = ctx.get("selected").and_then(Value::as_array) else {
            return Html::default();
        };
        let granted = ids.iter().all(|id| {
            id.as_str()
                .is_some_and(|id| self.allowed.contains(&Some(id.to_string())))
        });
        if ids.is_empty() || !granted {
            return Html::default();
        }
        self.action.bound(None, Vec::new()).render_schema(ctx)
    }
}

impl ResourceAction {
    fn bound(&self, id: Option<&str>, arguments: Vec<Value>) -> Action {
        self.action.clone().key(self.key(id)).arguments(arguments)
    }
}
