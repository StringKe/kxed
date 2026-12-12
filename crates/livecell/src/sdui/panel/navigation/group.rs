//! 导航分组：一段带标题的条目集合。没有标题的分组直接平铺条目，侧栏顶部因此能放几条不属于任何业务域的入口而不必造一个假标题。

use super::item::NavigationItem;
use crate::sdui::schema::{Closure, IntoClosure};
use crate::sdui::PreEscaped;

#[derive(Clone)]
pub struct NavigationGroup {
    pub(crate) key: String,
    pub(crate) label: Option<Closure<String>>,
    pub(crate) icon: Option<Closure<PreEscaped<String>>>,
    pub(crate) collapsible: bool,
    pub(crate) collapsed: bool,
    pub(crate) sort: i32,
    pub(crate) visible: Closure<bool>,
    pub(crate) items: Vec<NavigationItem>,
    pub(crate) groups: Vec<NavigationGroup>,
}

impl NavigationGroup {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            key: String::new(),
            label: Some(label.into_closure()),
            icon: None,
            collapsible: false,
            collapsed: false,
            sort: 0,
            visible: Closure::value(true),
            items: Vec::new(),
            groups: Vec::new(),
        }
    }

    /// 无标题分组：条目直接平铺，不出分组头。
    pub fn ungrouped() -> Self {
        Self {
            key: String::new(),
            label: None,
            icon: None,
            collapsible: false,
            collapsed: false,
            sort: 0,
            visible: Closure::value(true),
            items: Vec::new(),
            groups: Vec::new(),
        }
    }

    /// 分组的稳定标识，折叠状态与 morph 键都用它。默认取标题在声明中的位置，由 `Navigation` 在收集时补上。
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    /// 分组头变成折叠开关。折叠是浏览器本地状态，不回传服务端。
    pub fn collapsible(mut self) -> Self {
        self.collapsible = true;
        self
    }

    /// 默认折叠。分组内有激活条目时仍然展开，否则用户点开的那一页会藏在收起的分组里。
    pub fn collapsed(mut self) -> Self {
        self.collapsible = true;
        self.collapsed = true;
        self
    }

    pub fn sort(mut self, sort: i32) -> Self {
        self.sort = sort;
        self
    }

    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }

    pub fn hidden(self) -> Self {
        self.hidden_if(true)
    }

    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        let hidden = hidden.into_closure();
        self.visible = Closure::new(move |ctx| !hidden.get(ctx));
        self
    }

    pub fn item(mut self, item: NavigationItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = NavigationItem>) -> Self {
        self.items.extend(items);
        self
    }

    /// 在当前分组下嵌套子分组，支持多层菜单组折叠与独立展开态。
    pub fn group(mut self, group: NavigationGroup) -> Self {
        self.groups.push(group);
        self
    }

    pub fn groups(mut self, groups: impl IntoIterator<Item = NavigationGroup>) -> Self {
        self.groups.extend(groups);
        self
    }

    pub fn group_key(&self) -> &str {
        &self.key
    }

    pub fn declared_items(&self) -> &[NavigationItem] {
        &self.items
    }

    pub fn declared_groups(&self) -> &[NavigationGroup] {
        &self.groups
    }
}
