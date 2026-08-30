import type { KxedPlugin } from '../protocol'

export const uploadPlugin: KxedPlugin = {
  name: 'kxed:upload',
  setup(kxed) {
    return kxed.directive('upload', ['change'], (element) => {
      if (!(element instanceof HTMLInputElement) || element.type !== 'file' || !element.files?.length) return
      const field = element.dataset.livewireUpload || ''
      void kxed.request.upload(field, element.files, { multiple: element.multiple }).catch(() => {})
    })
  },
}
