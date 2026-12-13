import { tableGridPlugin } from '../extensions/table-grid'
import { tableRowHighlightPlugin } from '../extensions/table-row-highlight'
import { withKxed } from './register'

withKxed((api) => {
  api.use?.(tableGridPlugin)
  api.use?.(tableRowHighlightPlugin)
})
