use super::{ActionScope, ActionState, ResourceAction};
use crate::resource::feedback::delete_confirm;
use crate::resource::ACTION_DELETE;
use kxed_livecell_sdui::{
    cell_text, Action, ClosureCtx, Color, Html, Link, Menu, MenuItem, OverlayPlacement,
    SchemaComponent, Size, Table,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

/// 列表与回收站的行操作列贴在行尾，横向滚动时仍可见；列宽随按钮个数，不按固定值截断。
pub(crate) const ROW_ACTIONS_WIDTH: &str = "max-content";

/// 每行最多平铺的操作控件数，「More」触发按钮与删除各占一个。
const ROW_ACTION_LIMIT: usize = 3;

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

impl ActionState {
    /// Record 动作与删除合成一组行操作；Bulk 动作进表格选中后出现的 ActionBar。
    pub fn table(
        &self,
        mut table: Table,
        key_field: &'static str,
        links: fn() -> Vec<Link>,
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
        if record.is_empty() && links().is_empty() && delete.is_none() {
            return table;
        }
        table
            .row_action(RowActions {
                links,
                actions: record,
                delete,
                key_field,
            })
            .fixed_actions(ROW_ACTIONS_WIDTH)
    }
}

/// 一行的操作：`row_links` 的链接与已授权的 Record 动作依次排列，超过上限时收进与页头同一套的「More」菜单；删除固定在末尾平铺，
/// 与常用操作保持距离。行内控件一律是 ghost（Mantine subtle）按钮，表格样式再压到 compact 高，与 SDUI 自带的行内控件一致。
struct RowActions {
    links: fn() -> Vec<Link>,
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
        // 先渲染再计数：被 `visible` 或 `authorize` 隐藏的链接与动作不占平铺名额。
        let links = (self.links)().into_iter().map(|link| {
            let link = link.ghost().size(Size::Sm);
            (link.render_schema(ctx), MenuItem::link(link))
        });
        let actions = self
            .actions
            .iter()
            .filter(|(_, allowed)| allowed.contains(&Some(id.clone())))
            .map(|(action, _)| {
                let action = row_control(action.bound(Some(&id), vec![Value::String(id.clone())]));
                (action.render_schema(ctx), MenuItem::action(action))
            });
        let actions: Vec<(Html, MenuItem)> = links
            .chain(actions)
            .filter(|(html, _)| !html.__rendered().is_empty())
            .collect();
        let delete = self
            .delete
            .as_ref()
            .filter(|delete| (delete.allowed)(id.as_str()))
            // 操作列在表格行尾，居中向上展开会越出视口右沿，向行首展开才留在视口内。
            .map(|delete| {
                delete_confirm(delete.label.clone(), delete.recoverable)
                    .ghost()
                    .size(Size::Sm)
                    .placement(OverlayPlacement::Start)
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
        let mut folded = Vec::new();
        for (index, (html, item)) in actions.into_iter().enumerate() {
            if index < inline {
                parts.push(html);
            } else {
                folded.push(item);
            }
        }
        if !folded.is_empty() {
            // 不设 size：触发按钮由表格行内样式压到 compact 档，菜单项与页头「更多」同为 md 档。
            let menu = Menu::make(crate::i18n::msg("fly-more"))
                .key(format!("row-{id}"))
                .color(Color::Default)
                .ghost()
                .items(folded);
            parts.push(menu.render_schema(ctx));
        }
        if let Some(delete) = delete {
            parts.push(delete.render_schema(ctx));
        }
        Html::fragment(parts)
    }
}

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
    pub(super) fn bound(&self, id: Option<&str>, arguments: Vec<Value>) -> Action {
        self.action.clone().key(self.key(id)).arguments(arguments)
    }
}
