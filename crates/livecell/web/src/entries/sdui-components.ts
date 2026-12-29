import { filterFormPlugin } from '#patterns/filter-bar'
import { formConfirm, formEffect } from '#patterns/resource-form'
import { toolbarWrap } from '#patterns/resource-list'
import type { KxedComponentRegistrar } from '#runtime/behavior/globals'
import { appSwitcher } from '#shell/app-switcher'
import { search, type SearchOptions } from '#shell/global-search'
import { themeSwitch } from '#shell/panel'
import { navGroup, sidebar } from '#shell/sidebar'
import { tabsBar } from '#shell/tabs-bar'
import { topnav } from '#shell/topnav'
import { checkboxBulk, optionFilter, type CheckboxBulkOptions } from '#components/checkbox-list'
import { codeEditor, type CodeEditorOptions } from '#components/code-editor'
import { fold } from '#components/collapse'
import { colorPickerPlugin } from '#components/color-picker'
import { countdown } from '#components/countdown'
import { calendarKeysPlugin, calendarTodayPlugin, dateRangePlugin, syncDateRanges, temporalPickerPlugin } from '#components/date-picker'
import { drawer, type DrawerOptions } from '#components/drawer'
import { alert } from '#components/feedback'
import { reveal } from '#components/input'
import { markdown } from '#components/markdown'
import { menu, submenu, type MenuOptions } from '#components/menu'
import { disclosure, type DisclosureOptions } from '#components/modal'
import { notification, type NotificationOptions } from '#components/notification'
import { collectionItem, type CollectionItemOptions } from '#components/repeater'
import { customSelectPlugin, selectKeysPlugin } from '#components/select'
import { spoiler, type SpoilerOptions } from '#components/spoiler'
import { scrollShadow } from '#components/table'
import { tabGroups, tabs, type TabGroupsOptions, type TabsOptions } from '#components/tabs'
import { hover, type HoverOptions } from '#components/tooltip'
import { uploadStatus, type UploadStatusOptions } from '#components/upload'
import { withKxed } from './register'

// Alpine CSP 构建不能求值多语句、箭头函数与全局对象，SDUI 需要的交互逻辑在这里注册成 Alpine.data 组件，模板只写 `x-data="kxedXxx({...})"` 与方法调用。参数只在组件初始化时读一次。
function registerComponents(...[alpine, kxed, stack]: Parameters<KxedComponentRegistrar>) {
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
  alpine.data('kxedFormConfirm', () => formConfirm(stack))
  alpine.data('kxedAlert', () => alert())
  alpine.data('kxedCollectionItem', (options: CollectionItemOptions) => collectionItem(options))
  alpine.data('kxedReveal', () => reveal())
  alpine.data('kxedTabs', (options: TabsOptions) => tabs(options))
  alpine.data('kxedThemeSwitch', () => themeSwitch(kxed))
  alpine.data('kxedOptionFilter', () => optionFilter())
  alpine.data('kxedFold', () => fold(kxed))
}

withKxed((api) => {
  for (const plugin of [colorPickerPlugin, temporalPickerPlugin, customSelectPlugin, dateRangePlugin, selectKeysPlugin, calendarKeysPlugin, calendarTodayPlugin, filterFormPlugin]) api.use?.(plugin)
  api.syncDateRanges = syncDateRanges
  api.registerComponents?.(registerComponents, 'sdui-components')
})
