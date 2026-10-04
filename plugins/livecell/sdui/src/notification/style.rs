//! 富通知的排版样式。runtime 层的 notification.css 只给外框、色条、data-level 默认色与关闭键，
//! 标题、正文、图标与动作区的排版随渲染结果一起下发，主题换掉槽位 class 即可整体替换。

use kxed_livecell::Style;

/// 色条规则用三段选择器压过 runtime 的 `[data-level]` 规则，两者特指度不同，
/// 因此不依赖样式表加载顺序：自定义语义色总是赢过 level 的默认色。
/// 带图标时按 Mantine 的做法收起色条，由实心圆图标承担语义色。
pub(super) const NOTIFICATION_STYLE: Style = crate::style!(file: "assets/notification.css");
