import { tagsInput, type TagsInputOptions } from '#shell/global-search'
import { picker, syncSelectPanelUi, type PickerOptions } from '#components/select'
import { cascaderPlugin } from '#components/cascader'
import { comboboxPlugin } from '#components/combobox'
import { customSliderNumberPlugin } from '#components/slider'
import { mentionsPlugin } from '#components/mentions'
import { pinMaskPlugin, syncCarriers } from '#components/input'
import { tagRemovePlugin } from '#components/tags-input'
import { transferPlugin } from '#components/transfer'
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
