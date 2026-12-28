//! 菜单与前端约定的名字：类名、部件名与尺寸档位。`tests/contract.rs` 渲染菜单核对类名，并由它生成前端的 `contract.ts`；`cargo xtask code-shape` 再用生成的文件核对 `menu.css`。
//! 模板里的 class 照旧写字面量：`view!` 给取值是表达式的属性补 `data-kx-s` 并重排槽位号，换成常量会改变渲染输出。

use super::{PANEL_REF, TRIGGER_REF};
use crate::sdui::Size;

/// 前端常量的键是去掉 `kxed-menu-` 之后的部分，根元素的键是 `root`。
pub(super) const CLASSES: [&str; 15] = [
    "kxed-menu",
    "kxed-menu-trigger",
    "kxed-menu-panel",
    "kxed-menu-row",
    "kxed-menu-item",
    "kxed-menu-label",
    "kxed-menu-shortcut",
    "kxed-menu-divider",
    "kxed-menu-group",
    "kxed-menu-heading",
    "kxed-menu-form",
    "kxed-menu-sub",
    "kxed-menu-subtrigger",
    "kxed-menu-submenu",
    "kxed-menu-chevron",
];

/// 根元素靠属性名认，触发按钮与面板靠 `x-ref` 的取值认。
pub(super) const PARTS: [(&str, &str); 3] = [
    ("rootAttribute", "data-livecell-menu"),
    ("triggerRef", TRIGGER_REF),
    ("panelRef", PANEL_REF),
];

/// 菜单样式认的档位；其余档位当默认档显示。
pub(super) const SIZES: [Size; 5] = [Size::Xs, Size::Sm, Size::Md, Size::Lg, Size::Xl];
