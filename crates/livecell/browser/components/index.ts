import type { KxedBrowser } from '../extensions/hooks'
import type { AlpineRuntime } from '../globals'
import { appSwitcher } from './app-switcher'
import { codeEditor, type CodeEditorOptions } from './code-editor'
import { disclosure, type DisclosureOptions } from './disclosure'
import { drawer, type DrawerOptions } from './drawer'
import { checkboxBulk, markdown, richtext, search, tagsInput, uploadStatus, type CheckboxBulkOptions, type SearchOptions, type TagsInputOptions, type UploadStatusOptions } from './fields'
import { navGroup, scrollShadow, sidebar, spoiler, type SpoilerOptions } from './layout'
import { menu, submenu, type MenuOptions } from './menu'
import { picker, type PickerOptions } from './picker'
import { tabsBar } from './tabs-bar'
import { topnav } from './topnav'
import { countdown, hover, notification, type HoverOptions, type NotificationOptions } from './timers'

// Alpine CSP 构建不能求值多语句、箭头函数与全局对象，SDUI 需要的交互逻辑在这里注册成 Alpine.data 组件，模板只写 `x-data="kxedXxx({...})"` 与方法调用。参数只在组件初始化时读一次。
export function registerComponents(alpine: AlpineRuntime, kxed: KxedBrowser) {
  alpine.data('kxedDisclosure', (options?: DisclosureOptions) => disclosure(options))
  alpine.data('kxedPicker', (options?: PickerOptions) => picker(options, kxed))
  alpine.data('kxedMenu', (options?: MenuOptions) => menu(options))
  alpine.data('kxedAppSwitcher', () => appSwitcher())
  alpine.data('kxedSubmenu', () => submenu())
  alpine.data('kxedDrawer', (options: DrawerOptions) => drawer(kxed, options))
  alpine.data('kxedHover', (options?: HoverOptions) => hover(options))
  alpine.data('kxedNotification', (options: NotificationOptions) => notification(options))
  alpine.data('kxedCountdown', () => countdown(kxed))
  alpine.data('kxedScrollShadow', () => scrollShadow())
  alpine.data('kxedSpoiler', (options?: SpoilerOptions) => spoiler(options))
  alpine.data('kxedSidebar', () => sidebar())
  alpine.data('kxedNavGroup', () => navGroup())
  alpine.data('kxedTabsBar', () => tabsBar(kxed))
  alpine.data('kxedTopnav', () => topnav(kxed))
  alpine.data('kxedSearch', (options?: SearchOptions) => search(options))
  alpine.data('kxedUploadStatus', (options: UploadStatusOptions) => uploadStatus(options))
  alpine.data('kxedTagsInput', (options: TagsInputOptions) => tagsInput(options))
  alpine.data('kxedMarkdown', () => markdown())
  alpine.data('kxedRichtext', () => richtext())
  alpine.data('kxedCheckboxBulk', (options: CheckboxBulkOptions) => checkboxBulk(options))
  alpine.data('kxedCodeEditor', (options: CodeEditorOptions) => codeEditor(options))
}
