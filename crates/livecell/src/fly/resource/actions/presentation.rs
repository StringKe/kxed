use super::{ActionScope, ActionState, ResourceAction};
use crate::fly::resource::feedback::delete_confirm;
use crate::fly::resource::ACTION_DELETE;
use crate::sdui::{
    cell_text, Action, ClosureCtx, Color, Link, Menu, MenuItem, OverlayPlacement, Popconfirm,
    RenderSink, RouteSkeleton, SchemaComponent, Size, Table,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

/// 列表与回收站的行操作列贴在行尾，横向滚动时仍可见；列宽随按钮个数，不按固定值截断。
pub(crate) const ROW_ACTIONS_WIDTH: &str = "max-content";

/// 每行最多平铺的操作控件数，「More」触发按钮与删除各占一个。
const ROW_ACTION_LIMIT: usize = 3;

/// 删除之外已有这么多个操作时，删除收进「More」，平铺的只留常用操作。
const FOLD_DELETE_FROM: usize = 2;

/// 列表行的删除：按行裁决是否出现，确认用 Popconfirm。
pub(crate) struct RowDelete {
    label: String,
    recoverable: bool,
    allowed: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

impl RowDelete {
    pub fn new(
        label: String,
        recoverable: bool,
        allowed: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            label,
            recoverable,
            allowed: Arc::new(allowed),
        }
    }
}

/// 列表行的「查看」与「编辑」：按行给出带返回地址的页面地址，`None` 的行（没有对应权限）不出现。
pub(crate) struct RowLink {
    label: &'static str,
    skeleton: RouteSkeleton,
    /// 「查看」只陪着别的行操作出现：名称链接已经能进详情，只读列表不为它单开操作列。
    accompanies: bool,
    url: Arc<RowUrl>,
}

type RowUrl = dyn Fn(&str) -> Option<String> + Send + Sync;

impl RowLink {
    pub fn view(url: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            label: "fly-view",
            skeleton: RouteSkeleton::Detail,
            accompanies: true,
            url: Arc::new(url),
        }
    }

    pub fn view_standalone(url: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            label: "fly-view",
            skeleton: RouteSkeleton::Detail,
            accompanies: false,
            url: Arc::new(url),
        }
    }

    pub fn edit(url: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            label: "fly-edit",
            skeleton: RouteSkeleton::Form,
            accompanies: false,
            url: Arc::new(url),
        }
    }

    fn link(&self, id: &str) -> Option<Link> {
        let url = (self.url)(id)?;
        Some(
            Link::make(crate::fly::i18n::msg(self.label), url)
                .skeleton(self.skeleton)
                .ghost()
                .size(Size::Sm),
        )
    }
}

impl ActionState {
    /// 查看、编辑、Record 动作与删除合成一组行操作；Bulk 动作进表格选中后出现的 ActionBar。
    pub fn table(
        &self,
        mut table: Table,
        key_field: &'static str,
        links: fn() -> Vec<Link>,
        record_links: Vec<RowLink>,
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
        let leads = record_links.iter().any(|link| !link.accompanies);
        if record.is_empty() && links().is_empty() && !leads && delete.is_none() {
            return table;
        }
        table
            .row_action(RowActions {
                links,
                actions: record,
                record_links,
                delete,
                key_field,
            })
            .fixed_actions(ROW_ACTIONS_WIDTH)
    }
}

/// 一行的操作：查看、编辑、`row_links` 的链接与已授权的 Record 动作依次排列，超过上限时收进与页头同一套的「More」菜单；删除固定在末尾，其他操作已有两个以上时收进「More」，否则平铺。
/// 行内控件一律是 ghost 按钮，表格样式再压到 compact 高，与 SDUI 自带的行内控件一致。
struct RowActions {
    links: fn() -> Vec<Link>,
    actions: Vec<(ResourceAction, BTreeSet<Option<String>>)>,
    record_links: Vec<RowLink>,
    delete: Option<RowDelete>,
    key_field: &'static str,
}

impl SchemaComponent for RowActions {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let id = cell_text(ctx.get(self.key_field));
        if id.is_empty() {
            if !self.actions.is_empty() || !self.record_links.is_empty() || self.delete.is_some() {
                let available_fields: Vec<&str> = ctx
                    .get("")
                    .and_then(Value::as_object)
                    .map(|map| map.keys().map(String::as_str).collect())
                    .unwrap_or_default();
                tracing::warn!(
                    target: "kxed::livecell",
                    key_field = self.key_field,
                    ?available_fields,
                    "Fly row actions skipped because record is missing key_field; check ResourceContract::key_field()"
                );
            }
            return;
        }
        // 行上下文的求值根就是这行记录投影，交给行内 Record 动作的弹窗经 `ClosureCtx::record` 读取。
        let row;
        let ctx = match ctx.get("") {
            Some(record) => {
                row = ctx.with_record(record);
                &row
            }
            None => ctx,
        };
        // 先按 `is_rendered` 过滤再计数：不提前整树渲染弹窗，避免被收进「更多」的动作重复渲染两遍。
        let record_links = self
            .record_links
            .iter()
            .filter_map(|link| link.link(&id))
            .map(|link| RowControl::Link(Box::new(link)));
        let links = (self.links)()
            .into_iter()
            .map(|link| RowControl::Link(Box::new(link.ghost().size(Size::Sm))));
        let actions = self
            .actions
            .iter()
            .filter(|(_, allowed)| allowed.contains(&Some(id.clone())))
            .map(|(action, _)| {
                RowControl::Action(Box::new(row_control(
                    action.bound(Some(&id), vec![Value::String(id.clone())]),
                )))
            });
        let actions: Vec<RowControl> = record_links
            .chain(links)
            .chain(actions)
            .filter(|control| control.is_rendered(ctx))
            .collect();
        let delete = self
            .delete
            .as_ref()
            .filter(|delete| (delete.allowed)(id.as_str()));
        let fold_delete = delete.is_some() && actions.len() >= FOLD_DELETE_FROM;
        let reserved = usize::from(delete.is_some() && !fold_delete);
        let inline = if !fold_delete && actions.len() + reserved <= ROW_ACTION_LIMIT {
            actions.len()
        } else {
            ROW_ACTION_LIMIT - 1 - reserved
        };
        let mut folded = Vec::new();
        for (index, control) in actions.into_iter().enumerate() {
            if index < inline {
                control.render_inline(ctx, sink);
            } else {
                folded.push(control.into_menu_item());
            }
        }
        // 宽屏的删除贴在行内；窄屏的卡片把它收进「更多」，避免常驻删除入口误触。两份同一个动作，样式只显示其一，行里已有「更多」时并进同一个菜单。
        let mut narrow_menu = None;
        if let Some(delete) = delete.filter(|_| fold_delete) {
            folded.push(MenuItem::popconfirm(row_delete(delete, &id, ":menu")));
        } else if let Some(delete) = delete {
            let narrow = MenuItem::popconfirm(row_delete(delete, &id, ":menu").class(NARROW_ONLY));
            if folded.is_empty() {
                narrow_menu = Some(more(&id, "row-narrow").class(NARROW_ONLY).item(narrow));
            } else {
                folded.push(narrow);
            }
        }
        if !folded.is_empty() {
            more(&id, "row").items(folded).render_schema(ctx, sink);
        }
        if let Some(delete) = delete.filter(|_| !fold_delete) {
            row_delete(delete, &id, "")
                .class(WIDE_ONLY)
                .render_schema(ctx, sink);
        }
        if let Some(menu) = narrow_menu {
            menu.render_schema(ctx, sink);
        }
    }
}

/// 不设 size：触发按钮由表格行内样式压到 compact 档，菜单项与页头「更多」同为 md 档。
fn more(id: &str, prefix: &str) -> Menu {
    Menu::make(crate::fly::i18n::msg("fly-more"))
        .key(format!("{prefix}-{id}"))
        .color(Color::Default)
        .ghost()
}

/// 行内删除的触发按钮是中性色，常驻红色只留给确认气泡里的确认键；操作列在行尾，向行首展开才留在视口内。
fn row_delete(delete: &RowDelete, id: &str, suffix: &str) -> Popconfirm {
    delete_confirm(delete.label.clone(), delete.recoverable)
        .color(Color::Default)
        .ghost()
        .size(Size::Sm)
        .placement(OverlayPlacement::Start)
        .key(format!("{ACTION_DELETE}:{id}{suffix}"))
        .arguments([Value::String(id.to_string())])
}

/// 表格窄屏堆叠成卡片时只显示其中一份，规则在 `table-stack.css`。
const WIDE_ONLY: &str = "kxed-row-wide-only";
const NARROW_ONLY: &str = "kxed-row-narrow-only";

/// 行内平铺的动作保留应用给的色相，外观统一成 ghost。
fn row_control(action: Action) -> Action {
    action.ghost().size(Size::Sm)
}

/// 渲染时的选中集合只决定按钮是否出现，执行对象在应用时按表格当前选中解析。
struct BulkAction {
    action: ResourceAction,
    allowed: BTreeSet<Option<String>>,
}

impl SchemaComponent for BulkAction {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(ids) = ctx.get("selected").and_then(Value::as_array) else {
            return;
        };
        let granted = ids.iter().all(|id| {
            id.as_str()
                .is_some_and(|id| self.allowed.contains(&Some(id.to_string())))
        });
        if ids.is_empty() || !granted {
            return;
        }
        self.action.bound(None, Vec::new()).render_schema(ctx, sink);
    }
}

enum RowControl {
    Link(Box<Link>),
    Action(Box<Action>),
}

impl RowControl {
    fn is_rendered(&self, ctx: &ClosureCtx<'_>) -> bool {
        match self {
            Self::Link(link) => link.is_rendered(ctx),
            Self::Action(action) => action.is_rendered(ctx),
        }
    }

    fn render_inline(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        match self {
            Self::Link(link) => link.render_schema(ctx, sink),
            Self::Action(action) => action.render_schema(ctx, sink),
        }
    }

    fn into_menu_item(self) -> MenuItem {
        match self {
            Self::Link(link) => MenuItem::link(*link),
            Self::Action(action) => MenuItem::action(*action),
        }
    }
}

impl ResourceAction {
    pub(super) fn bound(&self, id: Option<&str>, arguments: Vec<Value>) -> Action {
        self.action.clone().key(self.key(id)).arguments(arguments)
    }
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod presentation_tests;
