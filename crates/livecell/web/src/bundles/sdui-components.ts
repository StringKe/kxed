import { registerComponents } from '../components'
import { customColorTimePlugin } from '../extensions/custom-color-time'
import { customSelectPlugin } from '../extensions/custom-select'
import { dateRangePlugin, syncDateRanges } from '../extensions/date-range'
import { filterFormPlugin } from '../extensions/filter-form'
import { pickerKeysPlugin } from '../extensions/picker-keys'
import { withKxed } from './register'

withKxed((api) => {
  for (const plugin of [customColorTimePlugin, customSelectPlugin, dateRangePlugin, pickerKeysPlugin, filterFormPlugin]) api.use?.(plugin)
  api.syncDateRanges = syncDateRanges
  api.registerComponents?.(registerComponents, 'sdui-components')
})
