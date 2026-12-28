// 由 crates/livecell/src/sdui/menu/contract.rs 生成，不要手改；改了那边之后运行 KXED_TEST_LIVECELL_CONTRACT=overwrite cargo test --locked -p kxed-livecell --all-features --lib menu::tests::contract。

export const MENU_CLASS = {
  root: 'kxed-menu',
  trigger: 'kxed-menu-trigger',
  panel: 'kxed-menu-panel',
  row: 'kxed-menu-row',
  item: 'kxed-menu-item',
  label: 'kxed-menu-label',
  shortcut: 'kxed-menu-shortcut',
  divider: 'kxed-menu-divider',
  group: 'kxed-menu-group',
  heading: 'kxed-menu-heading',
  form: 'kxed-menu-form',
  sub: 'kxed-menu-sub',
  subtrigger: 'kxed-menu-subtrigger',
  submenu: 'kxed-menu-submenu',
  chevron: 'kxed-menu-chevron',
} as const
export type MenuClass = (typeof MENU_CLASS)[keyof typeof MENU_CLASS]

export const MENU_PART = {
  rootAttribute: 'data-livecell-menu',
  triggerRef: 'kxedMenuTrigger',
  panelRef: 'kxedMenuPanel',
} as const
export type MenuPart = (typeof MENU_PART)[keyof typeof MENU_PART]

export const MENU_SIZE = {
  xs: 'xs',
  sm: 'sm',
  md: 'md',
  lg: 'lg',
  xl: 'xl',
} as const
export type MenuSize = (typeof MENU_SIZE)[keyof typeof MENU_SIZE]
