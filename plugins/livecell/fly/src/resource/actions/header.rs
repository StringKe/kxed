//! 页头操作按「主入口、回收站切换、已授权的页面与记录动作、删除」排成一组，风险操作总在最后。总数超过上限时
//! 主入口与切换保持平铺，其余动作补满名额，剩下的与删除收进「More」菜单；删除在菜单末尾用分隔线隔开。

use super::{ActionScope, ActionState};
use kxed_livecell_sdui::{
    Action, Color, Link, Menu, MenuItem, OverlayPlacement, Popconfirm, ResourcePage,
};
use serde_json::Value;

/// 页头最多平铺的操作控件数，溢出时「More」触发按钮占其中一个，与行操作上限一致。
pub(crate) const HEADER_ACTION_LIMIT: usize = 3;

/// 页面自己决定的页头操作：列表的新建、详情的编辑是主入口，详情与编辑页带删除；`toggle` 是列表与回收站之间的切换。
#[derive(Default)]
pub(crate) struct PageHeader {
    pub primary: Option<Link>,
    pub toggle: Option<Link>,
    pub delete: Option<Popconfirm>,
}

impl ActionState {
    pub fn page(
        &self,
        mut page: ResourcePage,
        record: Option<&str>,
        header: PageHeader,
    ) -> ResourcePage {
        let actions = self.page_actions(record);
        let primary = header.primary.map(Link::button);
        let toggle = header.toggle.map(Link::button);
        let count = actions.len()
            + usize::from(primary.is_some())
            + usize::from(toggle.is_some())
            + usize::from(header.delete.is_some());
        if count <= HEADER_ACTION_LIMIT {
            if let Some(primary) = primary {
                page = page.action(primary);
            }
            if let Some(toggle) = toggle {
                page = page.action(toggle);
            }
            page = page.actions(actions);
            if let Some(delete) = header.delete {
                page = page.action(delete);
            }
            return page;
        }
        let mut slots = HEADER_ACTION_LIMIT - 1;
        for link in [primary, toggle].into_iter().flatten() {
            page = page.action(link);
            slots -= 1;
        }
        let mut actions = actions.into_iter();
        page = page.actions(actions.by_ref().take(slots));
        let mut menu = Menu::make(crate::i18n::msg("fly-more"))
            .key("resource-page-header")
            .color(Color::Default)
            .outlined()
            .items(actions.map(MenuItem::action));
        if let Some(delete) = header.delete {
            // 页头贴着视口右缘，菜单向下展开，确认面板从菜单项左侧弹出才不会越出视口。
            let delete = delete.placement(OverlayPlacement::Start);
            menu = menu.divider().item(MenuItem::popconfirm(delete).danger());
        }
        page.action(menu)
    }

    fn page_actions(&self, record: Option<&str>) -> Vec<Action> {
        let mut bound = Vec::new();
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
            bound.push(action.bound(id.as_deref(), arguments));
        }
        bound
    }
}
