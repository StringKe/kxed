import { actionBarPlugin } from '#patterns/action-bar'
import { affordancesPlugin } from '#runtime/behavior/affordances'
import { anchorPlugin } from '#components/anchor'
import { backdropGuardPlugin } from '#components/modal'
import { calendarTodayPlugin } from '#components/date-picker'
import { collapsePlugin } from '#components/collapse'
import { copyPlugin, performCopy } from '#components/copy'
import { detailsFloatingPlugin, tableFocusPlugin } from '#components/table'
import { localizeTimes, localTimePlugin } from '#components/time-display'
import { menuPlugin } from '#components/menu'
import { patAbilitiesPlugin } from '#shell/account'
import { reorderPlugin } from '#components/reorder'
import { tabsPlugin } from '#components/tabs'
import { timezoneClockPlugin } from '#shell/timezone-switch'
import { tooltipPlugin } from '#components/tooltip'
import { treePlugin } from '#components/tree'
import { wizardPlugin } from '#components/wizard'
import { withKxed } from './register'

withKxed((api) => {
  api.copy = performCopy
  for (const plugin of [
    actionBarPlugin,
    affordancesPlugin,
    patAbilitiesPlugin,
    tableFocusPlugin,
    anchorPlugin,
    backdropGuardPlugin,
    collapsePlugin,
    copyPlugin,
    detailsFloatingPlugin,
    localTimePlugin,
    timezoneClockPlugin,
    calendarTodayPlugin,
    menuPlugin,
    reorderPlugin,
    tabsPlugin,
    tooltipPlugin,
    treePlugin,
    wizardPlugin,
  ]) {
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
