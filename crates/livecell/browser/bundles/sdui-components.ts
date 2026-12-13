import { registerComponents } from '../components'
import { customColorTimePlugin } from '../extensions/custom-color-time'
import { customSelectPlugin } from '../extensions/custom-select'
import { dateRangePlugin, syncDateRanges } from '../extensions/date-range'
import { pickerKeysPlugin } from '../extensions/picker-keys'
import { withKxed } from './register'

withKxed((api) => {
  for (const plugin of [customColorTimePlugin, customSelectPlugin, dateRangePlugin, pickerKeysPlugin]) api.use?.(plugin)
  api.syncDateRanges = syncDateRanges
  api.registerComponents?.(registerComponents, 'sdui-components')
})
