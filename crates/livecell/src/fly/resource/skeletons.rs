//! 一个 Resource 四个页面的跳转占位。`Panel::resource` 注册时按真实声明推一次，随 `ResourceRoutes` 带到各页的链接上；只读声明，不取数。

use super::actions::ActionScope;
use super::{ResourceAction, ResourceContract, ResourceRoutes};
use crate::sdui::RouteSkeleton;
use crate::sdui::schema::shape;
use crate::sdui::table::{FiltersLayout, MemoryRecords, TableState};
use serde_json::{Value, json};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PageSkeletons {
    pub list: RouteSkeleton,
    pub create: RouteSkeleton,
    pub view: RouteSkeleton,
    pub edit: RouteSkeleton,
}

/// 没经过 `Panel::resource` 的地址表（自己挂页面的宿主）用预设形状。
impl Default for PageSkeletons {
    fn default() -> Self {
        Self {
            list: RouteSkeleton::List,
            create: RouteSkeleton::Form,
            view: RouteSkeleton::Detail,
            edit: RouteSkeleton::Form,
        }
    }
}

impl PageSkeletons {
    /// 单条记录的编辑页或详情页。
    pub fn record(&self, edit: bool) -> RouteSkeleton {
        if edit { &self.edit } else { &self.view }.clone()
    }

    /// shortcut: `layout` 是注册资源那一刻的面板默认排布，`Panel::defaults` 写在 `resource` 之后时占位仍按 `Panel` 排布；需要不依赖顺序时改到生成导航时推导。
    pub fn of<R: ResourceContract>(
        resource: &R,
        routes: &ResourceRoutes,
        layout: FiltersLayout,
    ) -> Self {
        let blank = resource.blank_form();
        let form = |schema| shaped("form", shape::of(&schema, &blank), "");
        Self {
            list: list(resource, routes, layout),
            create: form(resource.form_for(crate::fly::resource::FormScope::Create)),
            view: view(resource),
            edit: form(resource.form_for(crate::fly::resource::FormScope::Edit)),
        }
    }
}

fn shaped(page: &str, body: String, suffix: &str) -> RouteSkeleton {
    RouteSkeleton::Shape(format!("{page}/{body}{suffix}").into())
}

fn list<R: ResourceContract>(
    resource: &R,
    routes: &ResourceRoutes,
    layout: FiltersLayout,
) -> RouteSkeleton {
    let state = TableState::new(routes.key(), Arc::new(MemoryRecords::new([])));
    let mut table = resource.table_for(&state).filters_layout_or(layout);
    let actions = resource.actions();
    // 勾选列与操作列由列表页按动作加上，不在 `table` 的声明里。
    if actions.iter().any(ResourceAction::is_bulk) {
        table = table.selectable();
    }
    let row_actions = resource.supports_delete()
        || !R::row_links().is_empty()
        || actions
            .iter()
            .any(|action| action.scope() == ActionScope::Record);
    table.list_skeleton(
        R::header_stat_count(),
        R::has_filter_tabs(),
        usize::from(row_actions),
        resource.supports_create(),
    )
}

/// 详情按空记录画。声明里直接取必填字段的 `detail` 会 panic，这时用通用详情形状，不拖垮面板启动。
fn view<R: ResourceContract>(resource: &R) -> RouteSkeleton {
    let record: Value = json!({});
    let body = catch_unwind(AssertUnwindSafe(|| shape::of(&R::detail(&record), &record)));
    let Ok(body) = body else {
        tracing::warn!(target: "kxed::livecell", resource = %R::label(), "detail() panicked on an empty record; links to this page show the generic detail placeholder");
        return RouteSkeleton::Detail;
    };
    let relations = if resource.embedded_relations().is_empty() {
        ""
    } else {
        "k"
    };
    shaped("detail", body, relations)
}
