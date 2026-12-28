import { picker, syncSelectPanelUi, type PickerOptions } from '#components/select'
import { cascaderPlugin } from '#components/cascader'
import { comboboxPlugin } from '#components/combobox'
import { mentionsPlugin } from '#components/mentions'
import { numberInputPlugin } from '#components/number-input'
import { pinMaskPlugin, syncCarriers } from '#components/input'
import { sliderPlugin } from '#components/slider'
import { tagRemovePlugin, tagsInput, type TagsInputOptions } from '#components/tags-input'
import { transferPlugin } from '#components/transfer'
import { withKxed } from './register'

withKxed((api) => {
  api.syncSelectPanelUi = syncSelectPanelUi
  for (const plugin of [cascaderPlugin, comboboxPlugin, sliderPlugin, numberInputPlugin, mentionsPlugin, pinMaskPlugin, tagRemovePlugin, transferPlugin]) {
    api.use?.(plugin)
  }
  api.syncCarriers = syncCarriers
  api.registerComponents?.((alpine, kxed) => {
    alpine.data('kxedPicker', (options?: PickerOptions) => picker(options, kxed))
    alpine.data('kxedTagsInput', (options: TagsInputOptions) => tagsInput(options))
  }, 'form-widgets')
})
