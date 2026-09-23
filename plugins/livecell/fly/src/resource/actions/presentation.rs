use super::{ActionScope, ActionState, ResourceAction};
use kxed_livecell_sdui::{
    cell_text, Action, ClosureCtx, Html, ResourcePage, SchemaComponent, Table,
};
use serde_json::Value;
use std::collections::BTreeSet;

impl ActionState {
    pub fn table(&self, mut table: Table, key_field: &'static str) -> Table {
        for action in &self.actions {
            let Some(allowed) = self
                .allowed
                .get(&action.name)
                .filter(|keys| !keys.is_empty())
                .cloned()
            else {
                continue;
            };
            let action = action.clone();
            match action.scope {
                ActionScope::Record => {
                    table = table.row_action(BoundAction {
                        action,
                        allowed,
                        key_field,
                    });
                }
                ActionScope::Bulk if self.bulk => {
                    table = table.selectable().bulk_action(BoundAction {
                        action,
                        allowed,
                        key_field,
                    });
                }
                _ => {}
            }
        }
        table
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

struct BoundAction {
    action: ResourceAction,
    allowed: BTreeSet<Option<String>>,
    key_field: &'static str,
}

impl SchemaComponent for BoundAction {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        match self.action.scope {
            ActionScope::Record => {
                let id = cell_text(ctx.get(self.key_field));
                if !self.allowed.contains(&Some(id.clone())) {
                    return Html::default();
                }
                self.action
                    .bound(Some(&id), vec![Value::String(id.clone())])
                    .render_schema(ctx)
            }
            ActionScope::Bulk => {
                let Some(ids) = ctx.get("selected").and_then(Value::as_array) else {
                    return Html::default();
                };
                if ids.is_empty()
                    || !ids.iter().all(|id| {
                        id.as_str()
                            .is_some_and(|id| self.allowed.contains(&Some(id.to_string())))
                    })
                {
                    return Html::default();
                }
                self.action
                    .bound(None, vec![Value::Array(ids.clone())])
                    .render_schema(ctx)
            }
            ActionScope::Page => Html::default(),
        }
    }
}

impl ResourceAction {
    fn bound(&self, id: Option<&str>, arguments: Vec<Value>) -> Action {
        self.action.clone().key(self.key(id)).arguments(arguments)
    }
}
