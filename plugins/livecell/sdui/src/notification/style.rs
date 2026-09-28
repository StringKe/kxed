//! 富通知的排版样式。runtime 层的 notification.css 只给外框、色条、data-level 默认色与关闭键，
//! 标题、正文、图标与动作区的排版随渲染结果一起下发，主题换掉槽位 class 即可整体替换。

use kxed_livecell::Style;

/// 色条规则用三段选择器压过 runtime 的 `[data-level]` 规则，两者特指度不同，
/// 因此不依赖样式表加载顺序：自定义语义色总是赢过 level 的默认色。
/// 带图标时按 Mantine 的做法收起色条，由实心圆图标承担语义色。
pub(super) const NOTIFICATION_STYLE: Style = crate::style!(inline: r#"
.kxed-notifications.kxed-notification-stack { gap: 0; }
.kxed-notification-region { display: grid; gap: var(--kxed-space-3); }
.kxed-notification-region + .kxed-notification-region:not(:empty) { margin-top: var(--kxed-space-3); }
.kxed-notifications .kxed-notification.kxed-notification-themed {
  --kxed-notification-accent: var(--kxed-role-bg, var(--kxed-primary));
}
.kxed-notifications .kxed-notification.kxed-notification-themed:has(.kxed-notification-icon) {
  padding-inline-start: var(--kxed-space-3);
}
.kxed-notification-themed:has(.kxed-notification-icon)::before { display: none; }
.kxed-notification-main {
  display: flex;
  min-width: 0;
  align-items: flex-start;
  gap: var(--kxed-space-3);
}
.kxed-notification-icon {
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  width: 1.75rem;
  height: 1.75rem;
  border-radius: 50%;
  background: var(--kxed-notification-accent);
  color: var(--kxed-white);
}
.kxed-notification-icon > svg { width: 1rem; height: 1rem; }
.kxed-notification-content { display: grid; min-width: 0; gap: 0.125rem; padding-block: var(--kxed-space-1); }
.kxed-notification-title {
  margin: 0;
  color: var(--kxed-bright);
  font-weight: var(--kxed-font-weight-medium);
  overflow-wrap: anywhere;
}
.kxed-notification-body {
  margin: 0;
  color: var(--kxed-text);
  overflow-wrap: anywhere;
}
.kxed-notification-title + .kxed-notification-body { color: var(--kxed-muted); }
.kxed-notification-actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--kxed-space-2);
  margin-top: var(--kxed-space-2);
}
.kxed-notification-close { align-self: start; }
"#);
