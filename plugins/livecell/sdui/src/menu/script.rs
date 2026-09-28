//! Menu 的 Alpine 表达式。开合状态归 Alpine：根菜单是 `open`，子菜单是 `sub`；
//! 同层菜单项之间的方向键漫游与首字母跳转在 browser `menu` 扩展里。

pub(super) const TRIGGER_REF: &str = "kxedMenuTrigger";
pub(super) const PANEL_REF: &str = "kxedMenuPanel";

/// 本层菜单里可聚焦的菜单项。分组与子菜单的项靠 `closest('[role=menu]')` 判定归属。
fn focus_edge(menu: &str, last: bool) -> String {
    let pick = if last {
        "items[items.length-1]"
    } else {
        "items[0]"
    };
    format!("$nextTick(() => {{ const menu={menu}; const items=[...menu.querySelectorAll('[role=menuitem]')].filter((item) => item.closest('[role=menu]') === menu && !item.disabled && item.getAttribute('aria-disabled') !== 'true'); ({pick} || menu).focus() }})")
}

pub(super) fn toggle() -> String {
    format!(
        "open=!open; if (open) {}",
        focus_edge("$refs.kxedMenuPanel", false)
    )
}

pub(super) fn open_at(last: bool) -> String {
    format!("open=true; {}", focus_edge("$refs.kxedMenuPanel", last))
}

/// 按键起点属于本菜单（触发按钮、根面板或子菜单）时才处理。菜单项里的确认弹窗也在锚点 DOM 内，
/// 不做这层判定时弹窗里的 Escape 或 Tab 会连菜单一起收起，弹窗随之被 `x-show` 藏掉。
const OWNS: &str = "(() => { const layer=$event.target.closest('[role=dialog],[role=alertdialog],[role=menu],[data-livecell-menu]'); return layer === $el || (layer?.getAttribute('role') === 'menu' && layer.closest('[data-livecell-menu]') === $el) })()";

pub(super) fn escape() -> String {
    format!("if (open && {OWNS}) {{ $event.stopPropagation(); open=false; $refs.{TRIGGER_REF}?.focus() }}")
}

/// Tab 按浏览器默认顺序离开菜单，菜单同时收起。
pub(super) fn tab() -> String {
    format!("if (open && {OWNS}) open=false")
}

/// 选中菜单项后收起并把焦点还给触发按钮。子菜单触发项只展开子菜单；带确认弹窗的 action
/// 保持菜单打开，否则弹窗会随面板一起被隐藏。
pub(super) fn close_on_select() -> String {
    format!("const item=$event.target.closest('[role=menuitem]'); if (open && item && $refs.{PANEL_REF}.contains(item) && !item.hasAttribute('aria-haspopup') && !item.parentElement.querySelector(':scope > .kxed-modal')) {{ open=false; $refs.{TRIGGER_REF}?.focus() }}")
}

pub(super) fn submenu_open() -> String {
    format!("sub=true; {}", focus_edge("$el.nextElementSibling", false))
}

/// 根菜单收起时子菜单一并复位，下次打开不会带着上次展开的子菜单。
pub(super) const SUBMENU_RESET: &str = "$watch('open', (value) => { if (!value) sub=false })";

const SUBMENU_OWNS: &str =
    "$event.target.closest('[role=dialog],[role=alertdialog],[role=menu]') === $el";

pub(super) fn submenu_escape() -> String {
    format!("if (sub && {SUBMENU_OWNS}) {{ $event.stopPropagation(); sub=false; $el.previousElementSibling.focus() }}")
}

pub(super) fn submenu_back() -> String {
    format!("if ({SUBMENU_OWNS}) {{ $event.preventDefault(); sub=false; $el.previousElementSibling.focus() }}")
}
