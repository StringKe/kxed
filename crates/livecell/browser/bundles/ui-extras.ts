import { affordancesPlugin } from '../extensions/affordances'
import { anchorPlugin } from '../extensions/anchor'
import { backdropGuardPlugin } from '../extensions/backdrop-guard'
import { copyPlugin, performCopy } from '../extensions/copy'
import { detailsFloatingPlugin } from '../extensions/details-floating'
import { localTimePlugin } from '../extensions/local-time'
import { menuPlugin } from '../extensions/menu'
import { reorderPlugin } from '../extensions/reorder'
import { tabsPlugin } from '../extensions/tabs'
import { tooltipPlugin } from '../extensions/tooltip'
import { treePlugin } from '../extensions/tree'
import { withKxed } from './register'

withKxed((api) => {
  api.copy = performCopy
  for (const plugin of [affordancesPlugin, anchorPlugin, backdropGuardPlugin, copyPlugin, detailsFloatingPlugin, localTimePlugin, menuPlugin, reorderPlugin, tabsPlugin, tooltipPlugin, treePlugin]) {
    api.use?.(plugin)
  }
})
