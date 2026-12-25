//! 用户菜单与租户切换器的开合接线。两者都声明 `role="menu"`，所以开合、Escape 归还焦点、Tab 收起与方向键漫游交给 SDUI Menu 同一份 `kxedMenu` 状态与 `data-livecell-menu` 扩展，读屏与键盘用户在同一页上只遇到一种菜单。

use crate::sdui::menu::{PANEL_REF, STATE, TRIGGER_REF};
use crate::sdui::overlay::{DROPDOWN_TRANSITION, state_key};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};

pub(crate) struct DropdownIds {
    pub trigger: String,
    pub panel: String,
}

impl DropdownIds {
    /// `prefix` 是组件 class，`key` 缺省时取触发器文字；同一页上的两个下拉要给出不同的 key。
    pub fn new(prefix: &str, key: &str) -> Self {
        let panel = format!("{prefix}-{}", state_key(key, "menu"));
        Self {
            trigger: format!("{panel}-trigger"),
            panel,
        }
    }

    /// 悬停说明的 key，说明 id 由它导出，触发按钮的 `aria-describedby` 指向同一个 id。
    pub fn tooltip_key(&self) -> String {
        format!("{}-tooltip", self.panel)
    }
}

pub(crate) fn root(attrs: AttrBag, sink: &mut RenderSink<'_>) -> AttrBag {
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_ui_extras(sink);
    attrs
        .data("livecell-menu", "")
        .attr("x-data", STATE)
        .attr("x-on:click.outside", "close()")
        .attr("x-on:click", "select($event)")
        .attr("x-on:keydown.escape", "escape($event)")
        .attr("x-on:keydown.tab", "tab($event)")
}

pub(crate) fn trigger(attrs: AttrBag, ids: &DropdownIds) -> AttrBag {
    attrs
        .attr("type", "button")
        .id(&ids.trigger)
        .aria("haspopup", "menu")
        .aria("controls", &ids.panel)
        .attr("x-ref", TRIGGER_REF)
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .attr("x-on:click", "toggle()")
        .attr("x-on:keydown.arrow-down.prevent", "openAt(false)")
        .attr("x-on:keydown.arrow-up.prevent", "openAt(true)")
}

pub(crate) fn panel(attrs: AttrBag, ids: &DropdownIds) -> AttrBag {
    let mut panel = attrs
        .id(&ids.panel)
        .role("menu")
        .aria("labelledby", &ids.trigger)
        .tabindex(-1)
        .attr("x-ref", PANEL_REF)
        .attr("x-show", "open")
        .attr("x-cloak", "");
    for (name, value) in DROPDOWN_TRANSITION {
        panel = panel.attr(name, value);
    }
    panel
}
