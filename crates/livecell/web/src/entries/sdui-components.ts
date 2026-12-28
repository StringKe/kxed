import { registerComponents } from './components'
import { customColorTimePlugin } from '#components/color-picker'
import { customSelectPlugin, pickerKeysPlugin } from '#components/select'
import { dateRangePlugin, syncDateRanges } from '#components/date-picker'
import { filterFormPlugin } from '#patterns/filter-bar'
import { withKxed } from './register'

withKxed((api) => {
  for (const plugin of [customColorTimePlugin, customSelectPlugin, dateRangePlugin, pickerKeysPlugin, filterFormPlugin]) api.use?.(plugin)
  api.syncDateRanges = syncDateRanges
  api.registerComponents?.(registerComponents, 'sdui-components')
})
