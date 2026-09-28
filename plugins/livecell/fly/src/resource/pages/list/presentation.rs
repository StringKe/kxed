use super::{ListPage, RecordTarget};
use crate::resource::{ResourceContract, ResourceOperation, ResourcePage, ACTION_DELETE};
use kxed_livecell_sdui::actions::{Action, DeleteAction, Link};
use kxed_livecell_sdui::{cell_text, ClosureCtx, Color, Table, TableQuery};
use serde_json::Value;

/// 树形 Resource 的父字段是服务端声明，随默认查询交给数据源，不经过 URL。
pub(super) fn tree_defaults<R: ResourceContract>(defaults: TableQuery) -> TableQuery {
    match R::tree_parent() {
        Some(parent) => defaults.with_tree(parent),
        None => defaults,
    }
}

impl<R: ResourceContract> ListPage<R> {
    pub(super) fn table(&self) -> Table {
        let mut table = R::table(&self.table);
        if !matches!(self.record_target, RecordTarget::None) {
            let routes = self.routes.clone();
            let field = R::key_field();
            let target = self.record_target;
            let access = self.row_access.clone();
            table = table.record_url(move |ctx: &ClosureCtx<'_>| {
                let key = cell_text(ctx.get(field));
                let operation = if target == RecordTarget::View {
                    ResourceOperation::View
                } else {
                    ResourceOperation::Update
                };
                if !access
                    .get(&key)
                    .is_some_and(|access| access.allows(operation))
                {
                    return String::new();
                }
                match (key.is_empty(), target) {
                    (true, _) => String::new(),
                    (false, RecordTarget::View) => routes.view(&key),
                    (false, _) => routes.edit(&key),
                }
            });
        }
        if self.row_delete {
            let access = self.row_access.clone();
            let action = delete_action(R::key_field()).visible(move |ctx: &ClosureCtx<'_>| {
                access
                    .get(&cell_text(ctx.get(R::key_field())))
                    .is_some_and(|access| access.allows(ResourceOperation::Delete))
            });
            table = table.row_action(action);
        }
        self.actions.table(table, R::key_field())
    }

    pub(super) fn chrome(&self) -> ResourcePage {
        let mut page = self.page.clone();
        if self.error.is_some() {
            return page;
        }
        if self.create_link && self.access.allows(ResourceOperation::Create) {
            page = page.action(
                Link::make(format!("New {}", R::label()), self.routes.create())
                    .color(Color::Primary),
            );
        }
        self.actions.page(page, None)
    }
}

fn delete_action(field: &'static str) -> Action {
    DeleteAction::named(ACTION_DELETE)
        .key(move |ctx: &ClosureCtx<'_>| format!("{ACTION_DELETE}:{}", cell_text(ctx.get(field))))
        .arguments_with(move |ctx: &ClosureCtx<'_>| vec![Value::from(cell_text(ctx.get(field)))])
}
