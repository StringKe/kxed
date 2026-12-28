import { actionBarPlugin } from '../extensions/action-bar'
import { affordancesPlugin } from '../extensions/affordances'
import { anchorPlugin } from '../extensions/anchor'
import { backdropGuardPlugin } from '../extensions/backdrop-guard'
import { calendarTodayPlugin } from '../extensions/calendar-today'
import { collapsePlugin } from '../extensions/collapse'
import { copyPlugin, performCopy } from '../extensions/copy'
import { detailsFloatingPlugin } from '../extensions/details-floating'
import { localizeTimes, localTimePlugin } from '../extensions/local-time'
import { menuPlugin } from '../extensions/menu'
import { reorderPlugin } from '../extensions/reorder'
import { tableFocusPlugin } from '../extensions/table-focus'
import { tabsPlugin } from '../extensions/tabs'
import { tooltipPlugin } from '../extensions/tooltip'
import { treePlugin } from '../extensions/tree'
import { withKxed } from './register'

withKxed((api) => {
  api.copy = performCopy
  for (const plugin of [actionBarPlugin, affordancesPlugin, tableFocusPlugin, anchorPlugin, backdropGuardPlugin, collapsePlugin, copyPlugin, detailsFloatingPlugin, localTimePlugin, calendarTodayPlugin, menuPlugin, reorderPlugin, tabsPlugin, tooltipPlugin, treePlugin]) {
    api.use?.(plugin)
  }
})

// 账户页等静态文档不加载核心 runtime，插件不会执行；defer 脚本全部跑完后仍没有 runtime 时，只做一次时间换算。
if (typeof window !== 'undefined' && document.readyState !== 'complete') {
  document.addEventListener(
    'DOMContentLoaded',
    () => {
      if (!window.Kxed?.use) localizeTimes(document)
    },
    { once: true },
  )
}
