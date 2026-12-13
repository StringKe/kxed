import { cascaderPlugin } from '../extensions/cascader'
import { comboboxPlugin } from '../extensions/combobox'
import { customColorTimePlugin } from '../extensions/custom-color-time'
import { customSelectPlugin } from '../extensions/custom-select'
import { customSliderNumberPlugin } from '../extensions/custom-slider-number'
import { dateRangePlugin } from '../extensions/date-range'
import { mentionsPlugin } from '../extensions/mentions'
import { pickerKeysPlugin } from '../extensions/picker-keys'
import { pinMaskPlugin } from '../extensions/pin-mask'
import { syncSelectPanelUi } from '../extensions/select-sync'
import { tagRemovePlugin } from '../extensions/tag-remove'
import { transferPlugin } from '../extensions/transfer'
import { withKxed } from './register'

withKxed((api) => {
  api.syncSelectPanelUi = syncSelectPanelUi
  for (const plugin of [cascaderPlugin, comboboxPlugin, customColorTimePlugin, customSelectPlugin, customSliderNumberPlugin, dateRangePlugin, mentionsPlugin, pickerKeysPlugin, pinMaskPlugin, tagRemovePlugin, transferPlugin]) {
    api.use?.(plugin)
  }
})
