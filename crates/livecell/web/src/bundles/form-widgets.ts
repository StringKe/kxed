import { tagsInput, type TagsInputOptions } from '../components/fields'
import { picker, type PickerOptions } from '../components/picker'
import { cascaderPlugin } from '../extensions/cascader'
import { comboboxPlugin } from '../extensions/combobox'
import { customSliderNumberPlugin } from '../extensions/custom-slider-number'
import { mentionsPlugin } from '../extensions/mentions'
import { pinMaskPlugin, syncCarriers } from '../extensions/pin-mask'
import { syncSelectPanelUi } from '../extensions/select-sync'
import { tagRemovePlugin } from '../extensions/tag-remove'
import { transferPlugin } from '../extensions/transfer'
import { withKxed } from './register'

withKxed((api) => {
  api.syncSelectPanelUi = syncSelectPanelUi
  for (const plugin of [cascaderPlugin, comboboxPlugin, customSliderNumberPlugin, mentionsPlugin, pinMaskPlugin, tagRemovePlugin, transferPlugin]) {
    api.use?.(plugin)
  }
  api.syncCarriers = syncCarriers
  api.registerComponents?.((alpine, kxed) => {
    alpine.data('kxedPicker', (options?: PickerOptions) => picker(options, kxed))
    alpine.data('kxedTagsInput', (options: TagsInputOptions) => tagsInput(options))
  }, 'form-widgets')
})
