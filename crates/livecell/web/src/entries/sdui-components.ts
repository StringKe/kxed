import { filterFormPlugin, NARROW_FILTER_SHEET } from '#patterns/filter-bar'
import { formEffect } from '#patterns/resource-form'
import { toolbarWrap } from '#patterns/resource-list'
import type { KxedComponentRegistrar } from '#runtime/behavior/globals'
import { appSwitcher } from '#shell/app-switcher'
import { search, type SearchOptions } from '#shell/global-search'
import { navGroup, OPEN_SIDEBAR_DRAWER, sidebar } from '#shell/sidebar'
import { tabsBar } from '#shell/tabs-bar'
import { topnav } from '#shell/topnav'
import { checkboxBulk, type CheckboxBulkOptions } from '#components/checkbox-list'
import { codeEditor, type CodeEditorOptions } from '#components/code-editor'
import { colorPickerPlugin } from '#components/color-picker'
import { countdown } from '#components/countdown'
import { calendarKeysPlugin, dateRangePlugin, syncDateRanges, temporalPickerPlugin } from '#components/date-picker'
import { drawer, OPEN_DRAWER, type DrawerOptions } from '#components/drawer'
import { markdown } from '#components/markdown'
import { menu, submenu, type MenuOptions } from '#components/menu'
import { disclosure, type DisclosureOptions } from '#components/modal'
import { notification, type NotificationOptions } from '#components/notification'
import { customSelectPlugin, selectKeysPlugin } from '#components/select'
import { spoiler, type SpoilerOptions } from '#components/spoiler'
import { scrollShadow } from '#components/table'
import { tabGroups, type TabGroupsOptions } from '#components/tabs'
import { hover, type HoverOptions } from '#components/tooltip'
import { uploadStatus, type UploadStatusOptions } from '#components/upload'
import { withKxed } from './register'

// Alpine CSP 构建不能求值多语句、箭头函数与全局对象，SDUI 需要的交互逻辑在这里注册成 Alpine.data 组件，模板只写 `x-data="kxedXxx({...})"` 与方法调用。参数只在组件初始化时读一次。
function registerComponents(...[alpine, kxed, stack]: Parameters<KxedComponentRegistrar>) {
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

withKxed((api) => {
  for (const plugin of [colorPickerPlugin, temporalPickerPlugin, customSelectPlugin, dateRangePlugin, selectKeysPlugin, calendarKeysPlugin, filterFormPlugin]) api.use?.(plugin)
  api.syncDateRanges = syncDateRanges
  api.registerComponents?.(registerComponents, 'sdui-components')
})
