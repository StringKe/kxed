import { tableGridPlugin, tableRowHighlightPlugin } from '#components/table'
import { withKxed } from './register'

withKxed((api) => {
  api.use?.(tableGridPlugin)
  api.use?.(tableRowHighlightPlugin)
})
