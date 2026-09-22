//! 富通知的排版样式。runtime 层的 notification.css 只给外框、data-level 边色与关闭键，
//! 标题、正文、图标与动作区的排版随渲染结果一起下发，主题换掉槽位 class 即可整体替换。

use kxed_livecell::Style;

/// 边色规则用三段选择器压过 runtime 的 `[data-level]` 规则，两者特指度不同，
/// 因此不依赖样式表加载顺序：自定义语义色总是赢过 level 的默认边色。
pub(super) const NOTIFICATION_STYLE: Style = crate::style!(inline: r#"
.kxed-notifications.kxed-notification-stack { gap: 0; }
.kxed-notification-region { display: grid; gap: 0.75rem; }
.kxed-notification-region + .kxed-notification-region:not(:empty) { margin-top: 0.75rem; }
.kxed-notifications .kxed-notification.kxed-notification-themed {
  border-left-color: var(--kxed-role, var(--kxed-primary, #4f46e5));
}
.kxed-notification-main {
  display: flex;
  min-width: 0;
  align-items: flex-start;
  gap: 0.6rem;
}
.kxed-notification-icon {
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  width: 1.25rem;
  height: 1.25rem;
  color: var(--kxed-role, currentcolor);
}
.kxed-notification-content { display: grid; min-width: 0; gap: 0.3rem; }
.kxed-notification-title {
  margin: 0;
  font-weight: 600;
  line-height: 1.35;
  overflow-wrap: anywhere;
}
.kxed-notification-body {
  margin: 0;
  color: var(--kxed-muted, #6b7280);
  font-size: 0.9em;
  line-height: 1.45;
  overflow-wrap: anywhere;
}
.kxed-notification-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 0.4rem;
  margin-top: 0.15rem;
}
.kxed-notification-close { align-self: start; }
"#);
