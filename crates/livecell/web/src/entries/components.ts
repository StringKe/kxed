import { NARROW_FILTER_SHEET } from '#patterns/filter-bar'
import type { KxedComponentRegistrar } from '#runtime/behavior/globals'
import { appSwitcher } from '#shell/app-switcher'
import { codeEditor, type CodeEditorOptions } from '#components/code-editor'
import { disclosure, type DisclosureOptions } from '#components/modal'
import { drawer, OPEN_DRAWER, type DrawerOptions } from '#components/drawer'
import { checkboxBulk, markdown, search, type CheckboxBulkOptions, type SearchOptions } from '#shell/global-search'
import { uploadStatus, type UploadStatusOptions } from '#components/upload'
import { formEffect } from '#patterns/resource-form'
import { navGroup, OPEN_SIDEBAR_DRAWER, scrollShadow, sidebar, spoiler, type SpoilerOptions } from '#components/table'
import { menu, submenu, type MenuOptions } from '#components/menu'
import { tabGroups, type TabGroupsOptions } from '#components/tabs'
import { tabsBar } from '#shell/tabs-bar'
import { toolbarWrap } from '#patterns/resource-list'
import { topnav } from '#shell/topnav'
import { countdown, hover, notification, type HoverOptions, type NotificationOptions } from '#components/tooltip'

// Alpine CSP 构建不能求值多语句、箭头函数与全局对象，SDUI 需要的交互逻辑在这里注册成 Alpine.data 组件，模板只写 `x-data="kxedXxx({...})"` 与方法调用。参数只在组件初始化时读一次。
export const registerComponents: KxedComponentRegistrar = (alpine, kxed, stack) => {
  stack.lockScrollOn(OPEN_DRAWER)
  stack.lockScrollOn(OPEN_SIDEBAR_DRAWER)
  stack.lockScrollOn(NARROW_FILTER_SHEET, { narrow: true })
  alpine.data('kxedDisclosure', (options?: DisclosureOptions) => disclosure(stack, options))
  alpine.data('kxedMenu', (options?: MenuOptions) => menu(options))
  alpine.data('kxedAppSwitcher', () => appSwitcher())
  alpine.data('kxedSubmenu', () => submenu())
  alpine.data('kxedDrawer', (options: DrawerOptions) => drawer(kxed, stack, options))
  alpine.data('kxedHover', (options?: HoverOptions) => hover(options))
  alpine.data('kxedNotification', (options: NotificationOptions) => notification(options))
  alpine.data('kxedCountdown', () => countdown(kxed))
  alpine.data('kxedScrollShadow', () => scrollShadow())
  alpine.data('kxedSpoiler', (options?: SpoilerOptions) => spoiler(options))
  alpine.data('kxedSidebar', () => sidebar(stack))
  alpine.data('kxedNavGroup', () => navGroup())
  alpine.data('kxedTabGroups', (options: TabGroupsOptions) => tabGroups(options))
  alpine.data('kxedTabsBar', () => tabsBar(kxed))
  alpine.data('kxedTopnav', () => topnav(kxed))
  alpine.data('kxedToolbarWrap', () => toolbarWrap(kxed))
  alpine.data('kxedSearch', (options?: SearchOptions) => search(options))
  alpine.data('kxedUploadStatus', (options: UploadStatusOptions) => uploadStatus(options))
  alpine.data('kxedMarkdown', () => markdown())
  alpine.data('kxedCheckboxBulk', (options: CheckboxBulkOptions) => checkboxBulk(options))
  alpine.data('kxedCodeEditor', (options: CodeEditorOptions) => codeEditor(options))
  alpine.data('kxedFormEffect', () => formEffect(kxed))
}
